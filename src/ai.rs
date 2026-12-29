use crate::core::{zeroize_string, AppCore, LastRequest, UiEvent, ZeroizeArcString};
use crate::settings::{get_api_key_for_provider, provider_display_name, Settings};
use serde::Serialize;
use serde_json::Value;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

static MODELS_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
static STREAM_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
const EMPTY_RESPONSE_ERR: &str = "Model returned an empty answer. It may not accept images, or it spent its whole budget on reasoning. Try another model or a lower Reasoning Effort.";
pub(crate) const MAX_SSE_LINE_BYTES: usize = 1024 * 1024;
const SSE_BUF_SHRINK_CAP: usize = 16 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;
pub(crate) const MAX_MODELS_BODY_BYTES: usize = 2 * 1024 * 1024;
const LINE_OVERFLOW_ERR: &str = "Stream line exceeded 1 MiB safety limit";
const RENDER_MIN: Duration = Duration::from_millis(40);
const RENDER_MAX: Duration = Duration::from_millis(250);

fn build_pooled_client(connect_secs: u64, read_secs: u64) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(connect_secs))
        .read_timeout(Duration::from_secs(read_secs))
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_nodelay(true)
        .build()
        .map_err(|e| format!("HTTP client init failed: {e}"))
}

fn models_http_client() -> Result<&'static reqwest::Client, String> {
    MODELS_CLIENT
        .get_or_init(|| build_pooled_client(8, 12))
        .as_ref()
        .map_err(Clone::clone)
}

fn stream_http_client() -> Result<&'static reqwest::Client, String> {
    STREAM_CLIENT
        .get_or_init(|| build_pooled_client(15, 180))
        .as_ref()
        .map_err(Clone::clone)
}

#[derive(Debug, PartialEq, Eq)]
pub enum SseEvent {
    Chunk(String),
    Reasoning(usize),
    Done,
    Error(String),
}

#[derive(Default)]
pub struct SseByteParser {
    buf: Vec<u8>,
    raw_fallback: Vec<u8>,
    saw_sse: bool,
    fallback_overflowed: bool,
    overflowed: bool,
}

fn strip_cr(raw: &[u8]) -> &[u8] {
    raw.strip_suffix(b"\r").unwrap_or(raw)
}

fn handle_sse_line_parts(
    raw: &[u8],
    saw_sse: &mut bool,
    raw_fallback: &mut Vec<u8>,
    fallback_overflowed: &mut bool,
    events: &mut Vec<SseEvent>,
) {
    if raw.is_empty() || raw.starts_with(b":") {
        return;
    }
    if let Some(after_data) = raw.strip_prefix(b"data:") {
        *saw_sse = true;
        if raw_fallback.capacity() > 0 {
            raw_fallback.clear();
            raw_fallback.shrink_to_fit();
        }
        if let Some(ev) = parse_sse_data(after_data) {
            events.push(ev);
        }
    } else if !*saw_sse && !*fallback_overflowed {
        let needed = raw_fallback.len().saturating_add(raw.len()).saturating_add(1);
        if needed > MAX_SSE_LINE_BYTES {
            *fallback_overflowed = true;
            raw_fallback.clear();
            raw_fallback.shrink_to_fit();
        } else {
            if !raw_fallback.is_empty() {
                raw_fallback.push(b'\n');
            }
            raw_fallback.extend_from_slice(raw);
        }
    }
}

impl SseByteParser {
    fn fail_overflow(&mut self, events: &mut Vec<SseEvent>) {
        self.buf.clear();
        self.buf.shrink_to_fit();
        self.raw_fallback.clear();
        self.raw_fallback.shrink_to_fit();
        self.overflowed = true;
        events.push(SseEvent::Error(LINE_OVERFLOW_ERR.into()));
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        if self.overflowed {
            return Vec::new();
        }
        let mut events = Vec::new();
        let mut pos = 0;
        while let Some(rel) = bytes[pos..].iter().position(|&b| b == b'\n') {
            let seg = &bytes[pos..pos + rel];
            if self.buf.len().saturating_add(seg.len()) > MAX_SSE_LINE_BYTES {
                self.fail_overflow(&mut events);
                return events;
            }
            if self.buf.is_empty() {
                handle_sse_line_parts(
                    strip_cr(seg),
                    &mut self.saw_sse,
                    &mut self.raw_fallback,
                    &mut self.fallback_overflowed,
                    &mut events,
                );
            } else {
                self.buf.extend_from_slice(seg);
                handle_sse_line_parts(
                    strip_cr(&self.buf),
                    &mut self.saw_sse,
                    &mut self.raw_fallback,
                    &mut self.fallback_overflowed,
                    &mut events,
                );
                self.buf.clear();
                if self.buf.capacity() > SSE_BUF_SHRINK_CAP {
                    self.buf.shrink_to_fit();
                }
            }
            pos += rel + 1;
        }
        let rem = &bytes[pos..];
        if !rem.is_empty() {
            if self.buf.len().saturating_add(rem.len()) > MAX_SSE_LINE_BYTES {
                self.fail_overflow(&mut events);
                return events;
            }
            self.buf.extend_from_slice(rem);
        }
        events
    }

    pub fn finish(&mut self) -> Vec<SseEvent> {
        if self.overflowed {
            return Vec::new();
        }
        let mut events = Vec::new();
        if !self.buf.is_empty() {
            let line = std::mem::take(&mut self.buf);
            handle_sse_line_parts(
                strip_cr(&line),
                &mut self.saw_sse,
                &mut self.raw_fallback,
                &mut self.fallback_overflowed,
                &mut events,
            );
        }
        if !self.saw_sse && events.is_empty() && !self.raw_fallback.is_empty() {
            let raw = std::mem::take(&mut self.raw_fallback);
            if let Some(ev) = parse_non_sse_json_body(&raw) {
                events.push(ev);
            }
        }
        events
    }
}

fn delta_str<'a>(d: &'a Value, k: &str) -> Option<&'a str> {
    d.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty())
}

fn parse_json_event(val: &Value, allow_top_level_error: bool) -> Option<SseEvent> {
    if let Some(err) = val.get("error").filter(|e| !e.is_null()) {
        let err_msg = err
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| val.get("message").and_then(Value::as_str))
            .or_else(|| err.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Some(SseEvent::Error(err_msg));
    }
    if let Some(choice) = val.get("choices").and_then(|c| c.get(0)) {
        if let Some(delta) = choice.get("delta") {
            if let Some(content) = delta_str(delta, "content") {
                return Some(SseEvent::Chunk(content.to_string()));
            }
            if let Some(r) = delta_str(delta, "reasoning_content")
                .or_else(|| delta_str(delta, "reasoning"))
            {
                return Some(SseEvent::Reasoning(r.chars().count()));
            }
        }
        if let Some(msg) = choice.get("message") {
            if let Some(content) = delta_str(msg, "content") {
                return Some(SseEvent::Chunk(content.to_string()));
            }
            if let Some(r) =
                delta_str(msg, "reasoning_content").or_else(|| delta_str(msg, "reasoning"))
            {
                return Some(SseEvent::Reasoning(r.chars().count()));
            }
        }
        if let Some(text) = delta_str(choice, "text") {
            return Some(SseEvent::Chunk(text.to_string()));
        }
    }
    if allow_top_level_error && val.get("choices").is_none() {
        if let Some(msg) = val
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| val.get("detail").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(SseEvent::Error(msg.to_string()));
        }
    }
    None
}

fn parse_sse_data(raw_after_colon: &[u8]) -> Option<SseEvent> {
    let data = String::from_utf8_lossy(raw_after_colon);
    let data = data.trim();
    if data.is_empty() {
        return None;
    }
    if data == "[DONE]" {
        return Some(SseEvent::Done);
    }
    let val: Value = serde_json::from_str(data).ok()?;
    parse_json_event(&val, false)
}

#[cfg(test)]
fn parse_sse_line(raw: &[u8]) -> Option<SseEvent> {
    if raw.is_empty() || raw.starts_with(b":") {
        return None;
    }
    parse_sse_data(raw.strip_prefix(b"data:")?)
}

fn parse_non_sse_json_body(raw: &[u8]) -> Option<SseEvent> {
    let text = String::from_utf8_lossy(raw);
    let trimmed = text.trim_start_matches('\u{FEFF}').trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    parse_json_event(&val, true)
}

pub fn cancel_active_stream(core: &AppCore, clear_ui: bool) {
    core.stream_gen.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = core.active_stream.lock() {
        if let Some(handle) = guard.take() {
            handle.abort();
        }
    }
    if clear_ui {
        core.clear_capture_ram();
        core.post_event(UiEvent::StreamCleared);
    }
}

pub fn prepare_stream_endpoint(settings: &Settings) -> Result<String, String> {
    let provider_name = provider_display_name(&settings.provider);
    let trimmed_url = settings.base_url.trim().trim_end_matches('/');
    if trimmed_url.is_empty() {
        return Err(format!(
            "Base URL is missing for {provider_name}. Open Settings to configure it."
        ));
    }
    let valid_url = crate::validate_external_url(trimmed_url)
        .map_err(|e| format!("Invalid Base URL for {provider_name}: {e}. Open Settings to fix it."))?;
    if settings.model.trim().is_empty() {
        return Err(format!(
            "Model is missing for {provider_name}. Open Settings to configure it."
        ));
    }
    Ok(format!("{valid_url}/chat/completions"))
}

fn last_request_user_input(req: &LastRequest) -> (Option<u64>, UserInput<'_>) {
    match req {
        LastRequest::Image { capture_id, base64 } => {
            (Some(*capture_id), UserInput::Image(base64.as_str()))
        }
        LastRequest::Text(text) => (None, UserInput::Text(text.as_str())),
        LastRequest::FollowUp {
            capture_id,
            base64,
            prev_answer,
            prompt,
        } => (
            *capture_id,
            UserInput::FollowUp {
                base64_jpeg: base64.as_ref().map(ZeroizeArcString::as_str),
                prev_answer: prev_answer.as_ref().map(ZeroizeArcString::as_str),
                prompt: prompt.as_str(),
            },
        ),
    }
}

pub fn start_stateless_stream(core: Arc<AppCore>, base64_jpeg: Arc<String>) {
    let capture_id = core.next_capture_id();
    core.set_last_request(LastRequest::Image {
        capture_id,
        base64: ZeroizeArcString::new(Arc::clone(&base64_jpeg)),
    });
    start_stream(
        core,
        UserInput::Image(&base64_jpeg),
        "Capture",
        Some(capture_id),
    );
    drop(base64_jpeg);
}

pub fn start_text_stream(core: Arc<AppCore>, text: String) {
    let text = ZeroizeArcString::new(Arc::new(text));
    // Replace any prior screenshot/request so Retry replays this clipboard text.
    core.set_last_request(LastRequest::Text(text.clone()));
    start_stream(core, UserInput::Text(text.as_str()), "Clipboard", None);
    drop(text);
}

pub fn start_retry_stream(core: Arc<AppCore>) {
    let Some(req) = core.clone_last_request() else {
        return;
    };
    let (capture_id, input) = last_request_user_input(&req);
    start_stream(core, input, "Retry", capture_id);
    drop(req);
}

pub fn start_followup_stream(
    core: Arc<AppCore>,
    capture: Option<(u64, Arc<String>)>,
    mut prev_answer: Option<String>,
    mut prompt: String,
) {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        if let Some(ref mut prev) = prev_answer {
            zeroize_string(prev);
        }
        zeroize_string(&mut prompt);
        drop(capture);
        return;
    }
    let trimmed_prompt = if trimmed.len() == prompt.len() {
        std::mem::take(&mut prompt)
    } else {
        let s = trimmed.to_string();
        zeroize_string(&mut prompt);
        s
    };
    let (capture_id, base64) = match capture {
        Some((id, arc)) => (Some(id), Some(ZeroizeArcString::new(arc))),
        None => (None, None),
    };
    let prev = prev_answer.map(|s| ZeroizeArcString::new(Arc::new(s)));
    let req = LastRequest::FollowUp {
        capture_id,
        base64,
        prev_answer: prev,
        prompt: ZeroizeArcString::new(Arc::new(trimmed_prompt)),
    };
    core.set_last_request(req.clone());
    let (cid, input) = last_request_user_input(&req);
    start_stream(core, input, "Follow-up", cid);
    drop(req);
}

fn start_stream(
    core: Arc<AppCore>,
    input: UserInput<'_>,
    label: &'static str,
    capture_id: Option<u64>,
) {
    let my_gen = core.stream_gen.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut guard) = core.active_stream.lock() {
        if let Some(prev) = guard.take() {
            prev.abort();
        }
    }

    let settings: Settings = core
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();

    core.post_event(UiEvent::ShowIfHidden);
    core.post_event(UiEvent::StreamStarted {
        model: settings.model.trim().to_string(),
        label,
        capture_id,
    });

    let endpoint_url = match prepare_stream_endpoint(&settings) {
        Ok(url) => url,
        Err(err) => {
            core.post_event(UiEvent::Error(err));
            return;
        }
    };

    let api_key = match get_api_key_for_provider(&settings.provider) {
        Ok(k) if !k.trim().is_empty() => crate::core::ZeroizeString::new(k),
        Ok(_) => {
            let toggle_mode = core
                .active_hotkeys
                .lock()
                .map(|h| h.toggle_mode.clone())
                .unwrap_or_else(|_| settings.hotkeys.toggle_mode.clone());
            core.post_event(UiEvent::Error(format!(
                "API key missing for {}. Press {} and open Settings to save your API key.",
                provider_display_name(&settings.provider),
                toggle_mode
            )));
            return;
        }
        Err(err) => {
            core.post_event(UiEvent::Error(err));
            return;
        }
    };

    let body_bytes = match serialize_chat_request_bytes(&settings, input) {
        Ok(bytes) => bytes,
        Err(err) => {
            core.post_event(UiEvent::Error(err));
            return;
        }
    };

    let core_task = Arc::clone(&core);
    let handle = core
        .runtime
        .spawn(async move {
            let res = stream_request(
                &core_task,
                my_gen,
                &endpoint_url,
                api_key,
                body_bytes,
            )
            .await;
            let is_current = core_task.stream_gen.load(Ordering::SeqCst) == my_gen;
            if is_current {
                if let Ok(mut guard) = core_task.active_stream.lock() {
                    *guard = None;
                }
                if let Err(err) = res {
                    core_task.post_event(UiEvent::Error(err));
                } else {
                    core_task.post_event(UiEvent::StreamFinished);
                }
            }
        })
        .abort_handle();

    if let Ok(mut guard) = core.active_stream.lock() {
        if core.stream_gen.load(Ordering::SeqCst) == my_gen {
            *guard = Some(handle);
        } else {
            handle.abort();
        }
    }
}

pub enum UserInput<'a> {
    Image(&'a str),
    Text(&'a str),
    FollowUp {
        base64_jpeg: Option<&'a str>,
        prev_answer: Option<&'a str>,
        prompt: &'a str,
    },
}

pub fn image_mime_for_base64(base64_image: &str) -> &'static str {
    if base64_image.starts_with("iVBORw0KGgo") {
        "image/png"
    } else {
        "image/jpeg"
    }
}

struct DataUri<'a>(&'a str);

impl Serialize for DataUri<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mime = image_mime_for_base64(self.0);
        serializer.collect_str(&format_args!("data:{mime};base64,{}", self.0))
    }
}

#[derive(Serialize)]
struct ImageUrlRef<'a> {
    url: DataUri<'a>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum UserContentPart<'a> {
    Text { text: &'a str },
    ImageUrl { image_url: ImageUrlRef<'a> },
}

#[derive(Serialize)]
#[serde(untagged)]
enum ChatMessage<'a> {
    Plain {
        role: &'a str,
        content: &'a str,
    },
    User {
        role: &'a str,
        content: [UserContentPart<'a>; 2],
    },
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    stream: bool,
    messages: Vec<ChatMessage<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
}

#[derive(Default)]
struct CountingWriter(usize);

impl std::io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.checked_add(buf.len()).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "chat request size overflow",
            )
        })?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn serialize_chat_request_bytes(
    settings: &Settings,
    input: UserInput<'_>,
) -> Result<crate::core::ZeroizeBytes, String> {
    let effort = crate::settings::normalize_reasoning_effort(&settings.reasoning_effort);
    let system_prompt = settings.active_system_prompt();
    let mut messages = Vec::with_capacity(4);
    messages.push(ChatMessage::Plain {
        role: "system",
        content: system_prompt,
    });
    match input {
        UserInput::Image(base64_jpeg) => {
            messages.push(ChatMessage::User {
                role: "user",
                content: [
                    UserContentPart::Text {
                        text: "Analyze this screenshot.",
                    },
                    UserContentPart::ImageUrl {
                        image_url: ImageUrlRef {
                            url: DataUri(base64_jpeg),
                        },
                    },
                ],
            });
        }
        UserInput::Text(text) => {
            messages.push(ChatMessage::Plain {
                role: "user",
                content: text,
            });
        }
        UserInput::FollowUp {
            base64_jpeg,
            prev_answer,
            prompt,
        } => {
            let prev = prev_answer.map(str::trim).filter(|s| !s.is_empty());
            match (base64_jpeg, prev) {
                (Some(b64), Some(ans)) => {
                    messages.push(ChatMessage::User {
                        role: "user",
                        content: [
                            UserContentPart::Text {
                                text: "Analyze this screenshot.",
                            },
                            UserContentPart::ImageUrl {
                                image_url: ImageUrlRef { url: DataUri(b64) },
                            },
                        ],
                    });
                    messages.push(ChatMessage::Plain {
                        role: "assistant",
                        content: ans,
                    });
                    messages.push(ChatMessage::Plain {
                        role: "user",
                        content: prompt,
                    });
                }
                (Some(b64), None) => {
                    messages.push(ChatMessage::User {
                        role: "user",
                        content: [
                            UserContentPart::Text { text: prompt },
                            UserContentPart::ImageUrl {
                                image_url: ImageUrlRef { url: DataUri(b64) },
                            },
                        ],
                    });
                }
                (None, Some(ans)) => {
                    messages.push(ChatMessage::Plain {
                        role: "user",
                        content: "Analyze the provided content.",
                    });
                    messages.push(ChatMessage::Plain {
                        role: "assistant",
                        content: ans,
                    });
                    messages.push(ChatMessage::Plain {
                        role: "user",
                        content: prompt,
                    });
                }
                (None, None) => {
                    messages.push(ChatMessage::Plain {
                        role: "user",
                        content: prompt,
                    });
                }
            }
        }
    }
    let req = ChatRequest {
        model: settings.model.trim(),
        stream: true,
        messages,
        reasoning_effort: (effort != crate::settings::DEFAULT_REASONING_EFFORT)
            .then_some(effort.as_str()),
    };
    let mut counter = CountingWriter::default();
    serde_json::to_writer(&mut counter, &req)
        .map_err(|e| format!("failed to measure chat request: {e}"))?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(counter.0)
        .map_err(|e| format!("failed to allocate chat request buffer: {e}"))?;
    let mut buf = crate::core::ZeroizeBytes::new(raw);
    serde_json::to_writer(&mut buf.0, &req)
        .map_err(|e| format!("failed to serialize chat request: {e}"))?;
    debug_assert_eq!(buf.0.len(), counter.0);
    Ok(buf)
}

#[cfg(test)]
pub fn build_chat_payload(settings: &Settings, base64_jpeg: &str) -> Value {
    let bytes = serialize_chat_request_bytes(settings, UserInput::Image(base64_jpeg))
        .expect("serialize request");
    serde_json::from_slice(&bytes).expect("valid request JSON")
}

pub fn format_http_error(
    status: u16,
    retry_after: Option<&str>,
    maintenance_header: Option<&str>,
    body: &str,
) -> String {
    let trimmed = body.trim();
    let parsed: Option<Value> = serde_json::from_str(trimmed).ok();
    let is_maintenance = maintenance_header
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false)
        || parsed
            .as_ref()
            .and_then(|v| v.get("error"))
            .and_then(|e| e.as_str())
            == Some("maintenance_mode");

    let msg = parsed
        .as_ref()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.get("message"))
                .and_then(|m| m.as_str())
                .or_else(|| v.get("message").and_then(|m| m.as_str()))
                .or_else(|| v.get("error").and_then(|e| e.as_str()))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| trimmed.chars().take(600).collect());

    let retry = retry_after
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|r| format!(" (Retry-After: {r}s)"))
        .unwrap_or_default();

    if is_maintenance {
        format!(
            "HTTP {status} (CoArena API maintenance): {msg}. CoArena's /api/v1 gateway is still gated at CloudFront even if the website loads{retry}. Try again later or switch Base URL/provider in Settings."
        )
    } else {
        format!("HTTP {status}: {msg}{retry}")
    }
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelsInfo {
    pub models: Vec<String>,
    pub model_efforts: std::collections::HashMap<String, Vec<String>>,
    pub model_vision: std::collections::HashMap<String, bool>,
}

pub fn format_reqwest_error(err: &reqwest::Error) -> String {
    use std::error::Error as _;
    let mut msg = format!("request failed: {err}");
    let mut cur = err.source();
    while let Some(src) = cur {
        msg.push_str(&format!(" — {src}"));
        cur = src.source();
    }
    msg
}

fn push_unique_str(out: &mut Vec<String>, val: String) {
    if !out.contains(&val) {
        out.push(val);
    }
}

fn collect_efforts_from_value(v: &Value, out: &mut Vec<String>) {
    let arr = v.as_array().or_else(|| {
        ["enum", "values", "options"]
            .iter()
            .find_map(|k| v.get(*k).and_then(|sub| sub.as_array()))
    });
    let Some(items) = arr else {
        return;
    };
    for item in items {
        if let Some(raw) = item.as_str() {
            let norm = crate::settings::normalize_reasoning_effort(raw);
            if norm != crate::settings::DEFAULT_REASONING_EFFORT {
                push_unique_str(out, norm);
            }
        }
    }
}

pub fn parse_models_response(val: &Value) -> ProviderModelsInfo {
    let mut info = ProviderModelsInfo::default();
    let Some(items) = val
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| val.get("models").and_then(Value::as_array))
        .or_else(|| val.as_array())
    else {
        return info;
    };

    const EFFORT_KEYS: &[&str] = &[
        "supported_reasoning_efforts",
        "reasoning_efforts",
        "reasoning_effort_levels",
        "supported_efforts",
        "efforts",
        "thinking_efforts",
        "effort_levels",
        "reasoning_effort",
    ];

    for item in items {
        let Some(id) = item
            .as_str()
            .or_else(|| item.get("id").and_then(Value::as_str))
            .or_else(|| item.get("name").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let id_str = id.to_string();
        push_unique_str(&mut info.models, id_str.clone());

        if item.is_string() {
            continue;
        }

        if let Some(vision) = item
            .get("capabilities")
            .and_then(|c| c.get("vision"))
            .and_then(Value::as_bool)
            .or_else(|| item.get("vision").and_then(Value::as_bool))
        {
            info.model_vision.insert(id_str.clone(), vision);
        }

        let mut efforts = Vec::new();
        let containers = [
            Some(item),
            item.get("capabilities"),
            item.get("reasoning"),
            item.get("parameters"),
            item.get("metadata"),
        ];
        for container in containers.into_iter().flatten() {
            for key in EFFORT_KEYS {
                if let Some(field) = container.get(*key) {
                    collect_efforts_from_value(field, &mut efforts);
                }
            }
        }

        if !efforts.is_empty() {
            info.model_efforts.insert(id_str, efforts);
        }
    }

    info
}

fn format_body_limit_error(limit_bytes: usize) -> String {
    if limit_bytes.is_multiple_of(1024 * 1024) {
        format!("response exceeded {} MiB limit", limit_bytes / (1024 * 1024))
    } else if limit_bytes.is_multiple_of(1024) {
        format!("response exceeded {} KiB limit", limit_bytes / 1024)
    } else {
        format!("response exceeded {limit_bytes} byte limit")
    }
}

fn check_body_limit(content_length: Option<u64>, max_bytes: usize) -> Result<(), String> {
    if content_length.is_some_and(|len| len > max_bytes as u64) {
        return Err(format_body_limit_error(max_bytes));
    }
    Ok(())
}

struct BoundedBodyBuf {
    buf: Vec<u8>,
    max_bytes: usize,
    truncate_on_limit: bool,
}

impl BoundedBodyBuf {
    fn new(max_bytes: usize, truncate_on_limit: bool) -> Self {
        Self {
            buf: Vec::new(),
            max_bytes,
            truncate_on_limit,
        }
    }

    fn push(&mut self, chunk: &[u8]) -> Result<bool, String> {
        let remaining = self.max_bytes.saturating_sub(self.buf.len());
        if self.truncate_on_limit {
            if remaining == 0 {
                return Ok(true);
            }
            let take = chunk.len().min(remaining);
            self.buf.extend_from_slice(&chunk[..take]);
            return Ok(self.buf.len() >= self.max_bytes);
        }
        if chunk.len() > remaining {
            return Err(format_body_limit_error(self.max_bytes));
        }
        self.buf.extend_from_slice(chunk);
        Ok(false)
    }

    fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

async fn read_bounded_body(
    mut resp: reqwest::Response,
    max_bytes: usize,
    truncate_on_limit: bool,
) -> Result<Vec<u8>, String> {
    if !truncate_on_limit {
        check_body_limit(resp.content_length(), max_bytes)?;
    }
    let mut acc = BoundedBodyBuf::new(max_bytes, truncate_on_limit);
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if acc.push(&chunk)? {
                    break;
                }
            }
            Ok(None) => break,
            Err(e) => {
                if truncate_on_limit {
                    break;
                }
                return Err(e.to_string());
            }
        }
    }
    Ok(acc.into_bytes())
}

async fn read_bounded_error_body(resp: reqwest::Response) -> String {
    let bytes = read_bounded_body(resp, MAX_ERROR_BODY_BYTES, true)
        .await
        .unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn read_http_error(resp: reqwest::Response) -> String {
    let status = resp.status();
    let retry_after = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let maintenance_header = resp
        .headers()
        .get("x-coarena-maintenance")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body = read_bounded_error_body(resp).await;
    format_http_error(
        status.as_u16(),
        retry_after.as_deref(),
        maintenance_header.as_deref(),
        &body,
    )
}

pub async fn fetch_provider_models(
    base_url: &str,
    api_key: &str,
) -> Result<ProviderModelsInfo, String> {
    let client = models_http_client()?;

    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let mut req = client.get(&url);
    if !api_key.trim().is_empty() {
        req = req.bearer_auth(api_key.trim());
    }

    let resp = req
        .send()
        .await
        .map_err(|e| format_reqwest_error(&e))?;

    if !resp.status().is_success() {
        return Err(read_http_error(resp).await);
    }

    let bytes = read_bounded_body(resp, MAX_MODELS_BODY_BYTES, false)
        .await
        .map_err(|e| format!("failed to read /models response: {e}"))?;
    let val: Value = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid JSON from /models: {e}"))?;
    Ok(parse_models_response(&val))
}

pub fn format_models_sync_hint(
    model_count: usize,
    model: &str,
    from_api: bool,
    quiet: bool,
    error: Option<&str>,
) -> String {
    if let Some(err) = error {
        if quiet {
            return String::new();
        }
        let collapsed = err.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            return "Could not reach /models — using built-in effort options".into();
        }
        let short = if collapsed.chars().count() > 76 {
            let prefix: String = collapsed.chars().take(75).collect();
            format!("{prefix}…")
        } else {
            collapsed
        };
        format!("Sync failed: {short}")
    } else if model_count == 0 {
        if quiet {
            String::new()
        } else {
            "No models returned by /models".into()
        }
    } else if from_api {
        format!(
            "Synced {model_count} models · API efforts for {}",
            model.trim()
        )
    } else {
        format!("Synced {model_count} models · Built-in effort options")
    }
}

fn emit_stream_doc(core: &AppCore, full_md: &str, doc: crate::markdown::MarkdownDoc) {
    core.post_event(UiEvent::StreamDoc {
        full_md: full_md.to_string(),
        doc: Arc::new(doc),
    });
}

/// Partial answer stays visible with an inline notice; empty answers stay a hard error.
fn finish_interrupted(
    core: &AppCore,
    full_md: &str,
    err: String,
    hl_cache: &mut crate::markdown::HighlightCache,
) -> Result<(), String> {
    if full_md.trim().is_empty() {
        return Err(err);
    }
    let doc = crate::markdown::parse_markdown_with_cache(
        &interrupted_markdown(full_md, &err),
        hl_cache,
    );
    emit_stream_doc(core, full_md, doc); // Copy All keeps the clean answer
    Ok(())
}

fn interrupted_markdown(full_md: &str, err: &str) -> String {
    let close = match crate::markdown::open_code_fence_close_line(full_md) {
        Some(line) if full_md.ends_with('\n') => line,
        Some(line) => format!("\n{line}"),
        None => String::new(),
    };
    format!("{full_md}{close}\n\n---\n\n> **Stream interrupted:** {err}")
}

fn zeroizing_body_bytes<B>(bytes: crate::core::ZeroizeBytes<B>) -> bytes::Bytes
where
    B: AsRef<[u8]> + AsMut<[u8]> + Send + 'static,
{
    bytes::Bytes::from_owner(bytes)
}

fn zeroizing_body<B>(bytes: crate::core::ZeroizeBytes<B>) -> reqwest::Body
where
    B: AsRef<[u8]> + AsMut<[u8]> + Send + 'static,
{
    reqwest::Body::from(zeroizing_body_bytes(bytes))
}

async fn stream_request(
    core: &AppCore,
    my_gen: u64,
    endpoint_url: &str,
    api_key: crate::core::ZeroizeString,
    body_bytes: crate::core::ZeroizeBytes,
) -> Result<(), String> {
    let client = stream_http_client()?;

    let req = client
        .post(endpoint_url)
        .bearer_auth(api_key.as_str())
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(zeroizing_body(body_bytes));
    drop(api_key);

    let mut resp = req
        .send()
        .await
        .map_err(|e| format_reqwest_error(&e))?;

    if !resp.status().is_success() {
        return Err(read_http_error(resp).await);
    }

    let mut parser = SseByteParser::default();
    let mut hl_cache = crate::markdown::HighlightCache::default();
    let mut full_md = crate::core::ZeroizeString::default();
    let mut last_render: Option<Instant> = None;
    let mut render_every = RENDER_MIN;
    let mut last_rendered_len: usize = 0;
    let mut reasoning_chars = 0usize;
    let mut last_reasoning_emit: Option<Instant> = None;

    loop {
        let chunk_res = resp.chunk().await;
        if core.stream_gen.load(Ordering::SeqCst) != my_gen {
            return Ok(());
        }
        let bytes = match chunk_res {
            Ok(Some(b)) => b,
            Ok(None) => break,
            Err(e) => {
                return finish_interrupted(
                    core,
                    full_md.as_str(),
                    format!("stream read failed: {e}"),
                    &mut hl_cache,
                );
            }
        };
        let mut got_chunk = false;
        let mut got_reasoning = false;
        for ev in parser.push(&bytes) {
            if core.stream_gen.load(Ordering::SeqCst) != my_gen {
                return Ok(());
            }
            match ev {
                SseEvent::Chunk(text) => {
                    full_md.0.push_str(&text);
                    got_chunk = true;
                }
                SseEvent::Reasoning(n) => {
                    reasoning_chars += n;
                    got_reasoning = true;
                }
                SseEvent::Done => {
                    if full_md.as_str().trim().is_empty() {
                        return Err(EMPTY_RESPONSE_ERR.into());
                    }
                    if !full_md.as_str().is_empty()
                        && full_md.as_str().len() != last_rendered_len
                        && core.stream_gen.load(Ordering::SeqCst) == my_gen
                    {
                        let doc = crate::markdown::parse_markdown_with_cache(
                            full_md.as_str(),
                            &mut hl_cache,
                        );
                        emit_stream_doc(core, full_md.as_str(), doc);
                    }
                    return Ok(());
                }
                SseEvent::Error(msg) => {
                    return finish_interrupted(core, full_md.as_str(), msg, &mut hl_cache);
                }
            }
        }
        if got_reasoning
            && full_md.as_str().is_empty()
            && last_reasoning_emit.is_none_or(|t| t.elapsed() >= RENDER_MAX)
            && core.stream_gen.load(Ordering::SeqCst) == my_gen
        {
            core.post_event(UiEvent::StreamReasoning(reasoning_chars));
            last_reasoning_emit = Some(Instant::now());
        }
        if got_chunk
            && last_render.is_none_or(|t| t.elapsed() >= render_every)
            && core.stream_gen.load(Ordering::SeqCst) == my_gen
        {
            // back off so full re-render stays <= ~25% of wall time
            let started = Instant::now();
            let doc =
                crate::markdown::parse_markdown_with_cache(full_md.as_str(), &mut hl_cache);
            render_every = (started.elapsed() * 4).clamp(RENDER_MIN, RENDER_MAX);
            emit_stream_doc(core, full_md.as_str(), doc);
            last_rendered_len = full_md.as_str().len();
            last_render = Some(Instant::now());
        }
    }

    for ev in parser.finish() {
        if core.stream_gen.load(Ordering::SeqCst) != my_gen {
            return Ok(());
        }
        match ev {
            SseEvent::Chunk(text) => {
                full_md.0.push_str(&text);
            }
            SseEvent::Reasoning(_) => {}
            SseEvent::Done => break,
            SseEvent::Error(msg) => {
                return finish_interrupted(core, full_md.as_str(), msg, &mut hl_cache);
            }
        }
    }

    if full_md.as_str().trim().is_empty() {
        return Err(EMPTY_RESPONSE_ERR.into());
    }

    if !full_md.as_str().is_empty()
        && full_md.as_str().len() != last_rendered_len
        && core.stream_gen.load(Ordering::SeqCst) == my_gen
    {
        let doc = crate::markdown::parse_markdown_with_cache(full_md.as_str(), &mut hl_cache);
        emit_stream_doc(core, full_md.as_str(), doc);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sse_parser_handles_split_utf8_and_partial_lines() {
        let mut parser = SseByteParser::default();
        let line1 = b": keep-alive\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"\xF0\x9F\x9A\x80\xD0\x9F\xD1\x80\xD0\xB8\xE4\xBD\xA0\"}}]}\r\n";
        let line2 = b"data: [DONE]\n";

        // Split directly inside the 4-byte emoji and 3-byte CJK character.
        let mut events = Vec::new();
        events.extend(parser.push(&line1[..48]));
        events.extend(parser.push(&line1[48..60]));
        events.extend(parser.push(&line1[60..]));
        events.extend(parser.push(&line2[..6]));
        events.extend(parser.push(&line2[6..]));
        events.extend(parser.finish());

        assert_eq!(
            events,
            vec![SseEvent::Chunk("🚀При你".into()), SseEvent::Done]
        );
    }

    #[test]
    fn sse_parser_surfaces_inline_error() {
        let mut parser = SseByteParser::default();
        let events = parser.push(b"data: {\"error\":{\"message\":\"quota exceeded\"}}\n");
        assert_eq!(events, vec![SseEvent::Error("quota exceeded".into())]);
    }

    #[test]
    fn payload_includes_reasoning_effort_only_when_explicit() {
        let def = Settings::default();
        let p_def = build_chat_payload(&def, "abc");
        assert_eq!(p_def["model"], "deepseek-v4.1-flash-1214");
        assert!(p_def.get("reasoning_effort").is_none());

        for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max"] {
            let s = Settings {
                reasoning_effort: effort.into(),
                ..Settings::default()
            };
            let p = build_chat_payload(&s, "abc");
            assert_eq!(p["reasoning_effort"], effort);
        }

        let invalid = Settings {
            reasoning_effort: "invalid".into(),
            ..Settings::default()
        };
        let p_inv = build_chat_payload(&invalid, "abc");
        assert!(p_inv.get("reasoning_effort").is_none());
    }

    #[test]
    fn parses_models_and_efforts_from_gateway_payload() {
        let sample = json!({
            "data": [
                {
                    "id": "deepseek-v4.1-flash-1214-uncensored",
                    "capabilities": {
                        "reasoning_efforts": ["none", "low", "medium", "high", "xhigh", "unknown"]
                    }
                },
                {
                    "id": "model-top",
                    "supported_efforts": ["low", "high", "max"]
                },
                {
                    "id": "model-enum",
                    "parameters": {
                        "reasoning_effort": { "enum": ["minimal", "high"] }
                    }
                }
            ]
        });

        let parsed = parse_models_response(&sample);
        assert_eq!(
            parsed.models,
            vec![
                "deepseek-v4.1-flash-1214-uncensored",
                "model-top",
                "model-enum"
            ]
        );
        assert_eq!(
            parsed.model_efforts.get("deepseek-v4.1-flash-1214-uncensored"),
            Some(&vec![
                "none".to_string(),
                "low".to_string(),
                "medium".to_string(),
                "high".to_string(),
                "xhigh".to_string()
            ])
        );
        assert_eq!(
            parsed.model_efforts.get("model-top"),
            Some(&vec!["low".into(), "high".into(), "max".into()])
        );
        assert_eq!(
            parsed.model_efforts.get("model-enum"),
            Some(&vec!["minimal".into(), "high".into()])
        );
    }

    #[test]
    fn formats_maintenance_and_openai_http_errors() {
        let maint = format_http_error(
            503,
            Some("300"),
            Some("active"),
            r#"{"error":"maintenance_mode","message":"CoArena is in maintenance mode. Please try again later."}"#,
        );
        assert!(maint.contains("HTTP 503 (CoArena API maintenance)"));
        assert!(maint.contains("Retry-After: 300s"));

        let openai = format_http_error(
            429,
            None,
            None,
            r#"{"error":{"message":"rate limit"}}"#,
        );
        assert_eq!(openai, "HTTP 429: rate limit");

        let plain = format_http_error(502, None, None, "  bad gateway  ");
        assert_eq!(plain, "HTTP 502: bad gateway");
    }

    #[test]
    fn formats_models_sync_hints_for_all_states() {
        assert_eq!(format_models_sync_hint(3, "m", false, true, Some("HTTP 401")), "");
        assert_eq!(
            format_models_sync_hint(0, "m", false, false, Some("   ")),
            "Could not reach /models — using built-in effort options"
        );
        let long_err = format!("HTTP 502: {}", "x".repeat(90));
        let formatted = format_models_sync_hint(0, "m", false, false, Some(&long_err));
        assert!(formatted.starts_with("Sync failed: HTTP 502: "));
        assert!(formatted.ends_with('…'));
        assert_eq!(formatted.strip_prefix("Sync failed: ").unwrap().chars().count(), 76);

        assert_eq!(format_models_sync_hint(0, "m", false, true, None), "");
        assert_eq!(
            format_models_sync_hint(0, "m", false, false, None),
            "No models returned by /models"
        );
        assert_eq!(
            format_models_sync_hint(5, " deepseek-v4.1 ", true, true, None),
            "Synced 5 models · API efforts for deepseek-v4.1"
        );
        assert_eq!(
            format_models_sync_hint(5, "m", false, false, None),
            "Synced 5 models · Built-in effort options"
        );
        assert_eq!(
            format_models_sync_hint(5, "m", false, true, None),
            "Synced 5 models · Built-in effort options"
        );
    }

    #[test]
    fn parses_models_array_name_and_string_entries() {
        let wrapped_models = json!({
            "models": [
                {
                    "id": "gpt-6-1-sol",
                    "capabilities": {
                        "efforts": ["low", "medium", "high", "xhigh"]
                    }
                },
                {
                    "name": "  named-model  "
                }
            ]
        });
        let parsed = parse_models_response(&wrapped_models);
        assert_eq!(parsed.models, vec!["gpt-6-1-sol", "named-model"]);
        assert_eq!(
            parsed.model_efforts.get("gpt-6-1-sol"),
            Some(&vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()])
        );

        let string_arr = json!(["alpha", "  ", "beta", "alpha"]);
        let parsed_str = parse_models_response(&string_arr);
        assert_eq!(parsed_str.models, vec!["alpha", "beta"]);
        assert!(parsed_str.model_efforts.is_empty());
    }

    #[test]
    fn parses_model_vision_capabilities_only_when_explicit_bool() {
        let sample = json!({
            "data": [
                {
                    "id": "coarena-vision",
                    "capabilities": { "vision": true, "reasoning_efforts": ["low", "high"] }
                },
                {
                    "id": "coarena-text-only",
                    "capabilities": { "vision": false }
                },
                {
                    "id": "top-level-vision",
                    "vision": true
                },
                {
                    "id": "top-level-text",
                    "vision": false
                },
                {
                    "id": "omitted-vision"
                },
                {
                    "id": "null-vision",
                    "capabilities": { "vision": null }
                }
            ]
        });
        let parsed = parse_models_response(&sample);
        assert_eq!(parsed.model_vision.get("coarena-vision"), Some(&true));
        assert_eq!(parsed.model_vision.get("coarena-text-only"), Some(&false));
        assert_eq!(parsed.model_vision.get("top-level-vision"), Some(&true));
        assert_eq!(parsed.model_vision.get("top-level-text"), Some(&false));
        assert_eq!(parsed.model_vision.get("omitted-vision"), None);
        assert_eq!(parsed.model_vision.get("null-vision"), None);
        assert_eq!(parsed.model_vision.len(), 4);
    }

    #[test]
    fn sse_parser_handles_multi_line_packet_and_residual_flush() {
        let mut parser = SseByteParser::default();
        let packet = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"B\"}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"C\"}}]}"
        );
        let first = parser.push(packet.as_bytes());
        assert_eq!(
            first,
            vec![SseEvent::Chunk("A".into()), SseEvent::Chunk("B".into())]
        );
        let tail = parser.finish();
        assert_eq!(tail, vec![SseEvent::Chunk("C".into())]);
    }

    #[test]
    fn interrupted_markdown_closes_open_fence_and_appends_notice() {
        let fenced = interrupted_markdown("a\n```rust\nlet x", "boom");
        assert!(fenced.ends_with("\n```\n\n---\n\n> **Stream interrupted:** boom"));

        let plain = interrupted_markdown("plain", "boom");
        assert_eq!(plain, "plain\n\n---\n\n> **Stream interrupted:** boom");
    }

    #[test]
    fn interrupted_markdown_tracks_tilde_and_mismatched_fences() {
        let notice = "\n\n---\n\n> **Stream interrupted:** boom";

        let unclosed_tilde = interrupted_markdown("a\n~~~py\nx = 1", "boom");
        assert!(unclosed_tilde.ends_with(&format!("\n~~~{notice}")));

        let unclosed_four = interrupted_markdown("~~~~md\n~~~\ntext", "boom");
        assert!(unclosed_four.ends_with(&format!("\n~~~~{notice}")));

        let matched = "~~~py\nx = 1\n~~~";
        assert_eq!(interrupted_markdown(matched, "boom"), format!("{matched}{notice}"));

        let matched_longer = "~~~py\nx = 1\n~~~~";
        assert_eq!(
            interrupted_markdown(matched_longer, "boom"),
            format!("{matched_longer}{notice}")
        );

        let nested_open = "~~~md\n```rust\nlet x = 1;";
        assert!(interrupted_markdown(nested_open, "boom").ends_with(&format!("\n~~~{notice}")));

        let nested_closed = "~~~md\n```\ncode\n~~~";
        assert_eq!(
            interrupted_markdown(nested_closed, "boom"),
            format!("{nested_closed}{notice}")
        );
    }

    #[test]
    fn interrupted_markdown_closes_nested_fences_without_swallowing_notice() {
        for (md, expected_close) in [
            ("> ```rust\n> let x = 1;", "\n> ```"),
            ("> ```rust\n> let x = 1;\n", "> ```"),
            ("- ```python\n  x = 1", "\n  ```"),
            ("> - ```rust\n>   let x = 1;", "\n>   ```"),
        ] {
            let out = interrupted_markdown(md, "boom");
            assert_eq!(
                out,
                format!("{md}{expected_close}\n\n---\n\n> **Stream interrupted:** boom"),
                "unexpected close line for {md:?}"
            );
            let doc = crate::markdown::parse_markdown(&out);
            assert!(
                doc.blocks
                    .iter()
                    .any(|b| matches!(b, crate::markdown::Block::ThematicBreak)),
                "expected ThematicBreak in parsed output for {md:?}, got {out:?} -> {doc:?}"
            );
            let Some(crate::markdown::Block::BlockQuote { blocks }) = doc.blocks.last() else {
                panic!("expected trailing BlockQuote notice for {md:?}, got {out:?} -> {doc:?}");
            };
            let text: String = blocks
                .iter()
                .filter_map(|b| match b {
                    crate::markdown::Block::Paragraph { runs } => {
                        Some(runs.iter().map(|r| r.text.as_str()).collect::<String>())
                    }
                    _ => None,
                })
                .collect();
            assert!(
                text.contains("Stream interrupted:") && text.contains("boom"),
                "expected notice text for {md:?}, got {text:?}"
            );
        }
    }

    #[test]
    fn sse_parser_surfaces_reasoning_deltas() {
        assert_eq!(
            parse_sse_line(br#"data: {"choices":[{"delta":{"reasoning_content":"h\u00e9llo"}}]}"#),
            Some(SseEvent::Reasoning(5))
        );
        assert_eq!(
            parse_sse_line(br#"data: {"choices":[{"delta":{"content":null,"reasoning":"ab"}}]}"#),
            Some(SseEvent::Reasoning(2))
        );
        assert_eq!(
            parse_sse_line(
                br#"data: {"choices":[{"delta":{"content":"x","reasoning_content":"ignored"}}]}"#
            ),
            Some(SseEvent::Chunk("x".into()))
        );
        assert_eq!(
            parse_sse_line(br#"data: {"choices":[{"delta":{"content":""}}]}"#),
            None
        );
    }

    #[test]
    fn prepare_stream_endpoint_validates_base_url_and_model() {
        for bad_url in [
            "",
            "   ",
            "///",
            "ftp://example.com/v1",
            "javascript:alert(1)",
            "https://",
            "https://bad host/v1",
        ] {
            let s = Settings {
                provider: "custom".into(),
                base_url: bad_url.into(),
                model: "local-vlm".into(),
                ..Default::default()
            };
            assert!(
                prepare_stream_endpoint(&s).is_err(),
                "expected bad URL '{bad_url}' to fail"
            );
        }

        for bad_model in ["", "   ", "\t\n"] {
            let s = Settings {
                provider: "custom".into(),
                base_url: "https://my.local/v1".into(),
                model: bad_model.into(),
                ..Default::default()
            };
            let err = prepare_stream_endpoint(&s).unwrap_err();
            assert!(err.contains("Model"), "unexpected error: {err}");
        }

        let https = Settings {
            provider: "custom".into(),
            base_url: " https://my.local/v1/// ".into(),
            model: " local-vlm ".into(),
            ..Default::default()
        };
        assert_eq!(
            prepare_stream_endpoint(&https).unwrap(),
            "https://my.local/v1/chat/completions"
        );
        assert_eq!(build_chat_payload(&https, "abc")["model"], "local-vlm");

        let http = Settings {
            provider: "custom".into(),
            base_url: "http://localhost:11434/v1/".into(),
            model: "llava".into(),
            ..Default::default()
        };
        assert_eq!(
            prepare_stream_endpoint(&http).unwrap(),
            "http://localhost:11434/v1/chat/completions"
        );
    }

    #[test]
    fn sse_parser_caps_unbounded_line_without_newlines() {
        let mut parser = SseByteParser::default();
        let big = vec![b'a'; MAX_SSE_LINE_BYTES + 1];
        let events = parser.push(&big);
        assert_eq!(events, vec![SseEvent::Error(LINE_OVERFLOW_ERR.into())]);
        assert!(parser.buf.is_empty());
        assert!(parser.raw_fallback.is_empty());
        assert!(parser.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n").is_empty());
        assert!(parser.finish().is_empty());

        // Large single chunk composed of short newline-delimited SSE lines must succeed.
        let mut ok_parser = SseByteParser::default();
        let line = b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"}}]}\n";
        let repeats = (MAX_SSE_LINE_BYTES / line.len()) + 5;
        let mut batch = Vec::with_capacity(repeats * line.len());
        for _ in 0..repeats {
            batch.extend_from_slice(line);
        }
        let ok_events = ok_parser.push(&batch);
        assert_eq!(ok_events.len(), repeats);
        assert_eq!(ok_events[0], SseEvent::Chunk("a".into()));
        assert!(ok_parser.finish().is_empty());
    }

    #[test]
    fn sse_parser_parses_non_sse_json_errors_and_completions_on_eof() {
        // Single-line JSON error without trailing newline.
        let mut p = SseByteParser::default();
        assert!(p.push(br#"{"error":{"message":"bad key"}}"#).is_empty());
        assert_eq!(p.finish(), vec![SseEvent::Error("bad key".into())]);

        // Pretty-printed multi-line JSON error with newlines.
        let mut p = SseByteParser::default();
        assert!(p
            .push(b"{\n  \"error\": {\n    \"message\": \"rate limited\"\n  }\n}\n")
            .is_empty());
        assert_eq!(p.finish(), vec![SseEvent::Error("rate limited".into())]);

        // Error string with top-level message fallback.
        let mut p = SseByteParser::default();
        p.push(br#"{"error":"maintenance_mode","message":"System busy"}"#);
        assert_eq!(p.finish(), vec![SseEvent::Error("System busy".into())]);

        // Top-level detail error without "error" key.
        let mut p = SseByteParser::default();
        p.push(br#"{"detail":"Not authenticated"}"#);
        assert_eq!(p.finish(), vec![SseEvent::Error("Not authenticated".into())]);

        // UTF-8 BOM prefixed JSON error.
        let mut p = SseByteParser::default();
        p.push("\u{FEFF}{\"error\":\"boom\"}".as_bytes());
        assert_eq!(p.finish(), vec![SseEvent::Error("boom".into())]);

        // SSE keep-alive comment followed by raw JSON error still parses on EOF.
        let mut p = SseByteParser::default();
        assert!(p
            .push(b": keep-alive\n{\"error\":{\"message\":\"upstream down\"}}\n")
            .is_empty());
        assert_eq!(p.finish(), vec![SseEvent::Error("upstream down".into())]);

        // Single-line and multi-line non-SSE completion payloads.
        let mut p = SseByteParser::default();
        p.push(br#"{"choices":[{"message":{"content":"hello world"}}]}"#);
        assert_eq!(p.finish(), vec![SseEvent::Chunk("hello world".into())]);

        let mut p = SseByteParser::default();
        p.push(b"{\n  \"choices\": [{\n    \"message\": { \"content\": \"ok\" }\n  }]\n}\n");
        assert_eq!(p.finish(), vec![SseEvent::Chunk("ok".into())]);

        // Non-JSON HTML body yields nothing on EOF.
        let mut p = SseByteParser::default();
        p.push(b"<html><body>502 Bad Gateway</body></html>");
        assert!(p.finish().is_empty());

        // Normal SSE stream ignores event: lines and never emits duplicate EOF fallback.
        let mut p = SseByteParser::default();
        let evs = p.push(b"event: message\ndata: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n");
        assert_eq!(evs, vec![SseEvent::Chunk("hi".into())]);
        assert!(p.finish().is_empty());

        // Oversized multi-line non-SSE body drops fallback cleanly without OOM or overflow error.
        let mut p = SseByteParser::default();
        let chunk_line = vec![b'x'; 4096];
        for _ in 0..((MAX_SSE_LINE_BYTES / 4096) + 4) {
            assert!(p.push(&chunk_line).is_empty());
            assert!(p.push(b"\n").is_empty());
        }
        assert!(p.raw_fallback.is_empty());
        assert!(p.fallback_overflowed);
        assert!(p.finish().is_empty());
    }

    #[test]
    fn sse_parser_shrinks_buf_after_large_split_line() {
        let mut p = SseByteParser::default();
        let pad = "a".repeat(64 * 1024);
        let first = format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{pad}");
        let second = "\"}}]}\n";
        assert!(p.push(first.as_bytes()).is_empty());
        assert!(p.buf.capacity() > SSE_BUF_SHRINK_CAP);
        let evs = p.push(second.as_bytes());
        assert_eq!(evs, vec![SseEvent::Chunk(pad)]);
        assert!(
            p.buf.capacity() <= SSE_BUF_SHRINK_CAP,
            "expected shrunk buf capacity <= {SSE_BUF_SHRINK_CAP}, got {}",
            p.buf.capacity()
        );
        assert_eq!(p.raw_fallback.capacity(), 0);
    }

    #[test]
    fn serialize_chat_request_bytes_emits_data_uri_and_effort() {
        let s = Settings {
            model: " m-vision ".into(),
            reasoning_effort: "high".into(),
            system_prompt: "sys".into(),
            ..Settings::default()
        };
        let bytes = serialize_chat_request_bytes(&s, UserInput::Image("YWJj")).unwrap();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(val["model"], "m-vision");
        assert_eq!(val["stream"], true);
        assert_eq!(val["reasoning_effort"], "high");
        assert_eq!(val["messages"][0]["role"], "system");
        assert_eq!(val["messages"][0]["content"], "sys");
        assert_eq!(
            val["messages"][1]["content"][1]["image_url"]["url"],
            "data:image/jpeg;base64,YWJj"
        );
    }

    #[test]
    fn serialize_chat_request_bytes_never_reallocates_on_escaped_or_long_payloads() {
        let model = "m".repeat(512);
        let sys = "\"\\\n\t\x01".repeat(200);
        let s = Settings {
            model: model.clone(),
            reasoning_effort: "high".into(),
            system_prompt: sys.clone(),
            ..Settings::default()
        };
        let escaped_text = "\"\\\n\t\x00".repeat(300);
        let escaped_prev = "prev\"\\\n\t\x02".repeat(120);
        let escaped_prompt = "why\"\\\n\t\x03".repeat(120);
        let b64 = "A".repeat(4096);

        let text_buf = serialize_chat_request_bytes(&s, UserInput::Text(&escaped_text)).unwrap();
        assert_eq!(
            text_buf.0.capacity(),
            text_buf.0.len(),
            "Text payload reallocated: len={}, cap={}",
            text_buf.0.len(),
            text_buf.0.capacity()
        );
        let text_val: Value = serde_json::from_slice(&text_buf).unwrap();
        assert_eq!(text_val["model"], model);
        assert_eq!(text_val["reasoning_effort"], "high");
        assert_eq!(text_val["messages"][0]["content"], sys);
        assert_eq!(text_val["messages"][1]["content"], escaped_text);

        let fu_buf = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: Some(&b64),
                prev_answer: Some(&escaped_prev),
                prompt: &escaped_prompt,
            },
        )
        .unwrap();
        assert_eq!(
            fu_buf.0.capacity(),
            fu_buf.0.len(),
            "FollowUp payload reallocated: len={}, cap={}",
            fu_buf.0.len(),
            fu_buf.0.capacity()
        );
        let fu_val: Value = serde_json::from_slice(&fu_buf).unwrap();
        assert_eq!(fu_val["model"], model);
        assert_eq!(fu_val["reasoning_effort"], "high");
        assert_eq!(fu_val["messages"][0]["content"], sys);
        assert_eq!(
            fu_val["messages"][1]["content"][1]["image_url"]["url"],
            format!("data:image/jpeg;base64,{b64}")
        );
        assert_eq!(fu_val["messages"][2]["content"], escaped_prev);
        assert_eq!(fu_val["messages"][3]["content"], escaped_prompt);

        let img_buf = serialize_chat_request_bytes(&s, UserInput::Image(&b64)).unwrap();
        assert_eq!(
            img_buf.0.capacity(),
            img_buf.0.len(),
            "Image payload reallocated: len={}, cap={}",
            img_buf.0.len(),
            img_buf.0.capacity()
        );
        let img_val: Value = serde_json::from_slice(&img_buf).unwrap();
        assert_eq!(img_val["model"], model);
        assert_eq!(img_val["reasoning_effort"], "high");
        assert_eq!(img_val["messages"][0]["content"], sys);
        assert_eq!(
            img_val["messages"][1]["content"][1]["image_url"]["url"],
            format!("data:image/jpeg;base64,{b64}")
        );
    }

    #[test]
    fn text_payload_is_text_only_and_uses_active_preset() {
        let s = Settings {
            system_prompt: "sys".into(),
            active_preset: Some(0),
            ..Settings::default()
        };
        let bytes = serialize_chat_request_bytes(&s, UserInput::Text("hello")).unwrap();
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(!raw.contains("image_url"));
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(val["stream"], true);
        assert_eq!(val["messages"][0]["role"], "system");
        assert_eq!(val["messages"][0]["content"], crate::settings::DEFAULT_PRESETS[0].1);
        assert_eq!(val["messages"][1]["role"], "user");
        assert_eq!(val["messages"][1]["content"], "hello");
    }

    #[test]
    fn followup_payload_with_capture_and_prev_answer_preserves_image_and_roles() {
        let s = Settings {
            model: " m-vision ".into(),
            reasoning_effort: "high".into(),
            system_prompt: "sys".into(),
            ..Settings::default()
        };
        let bytes = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: Some("YWJj"),
                prev_answer: Some("Step 1"),
                prompt: "Explain step 1",
            },
        )
        .unwrap();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(val["model"], "m-vision");
        assert_eq!(val["stream"], true);
        assert_eq!(val["reasoning_effort"], "high");
        let msgs = val["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[0]["content"], "sys");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["content"][0]["text"], "Analyze this screenshot.");
        assert_eq!(
            msgs[1]["content"][1]["image_url"]["url"],
            "data:image/jpeg;base64,YWJj"
        );
        assert_eq!(msgs[2]["role"], "assistant");
        assert_eq!(msgs[2]["content"], "Step 1");
        assert_eq!(msgs[3]["role"], "user");
        assert_eq!(msgs[3]["content"], "Explain step 1");
    }

    #[test]
    fn followup_payload_with_capture_without_prev_answer_sends_prompt_with_image() {
        let s = Settings {
            system_prompt: "sys".into(),
            ..Settings::default()
        };
        let bytes = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: Some("YWJj"),
                prev_answer: None,
                prompt: "Only final value",
            },
        )
        .unwrap();
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        let msgs = val["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[1]["content"][0]["text"], "Only final value");
        assert_eq!(
            msgs[1]["content"][1]["image_url"]["url"],
            "data:image/jpeg;base64,YWJj"
        );
    }

    #[test]
    fn followup_payload_text_only_with_prev_answer_omits_image_url() {
        let s = Settings {
            system_prompt: "sys".into(),
            ..Settings::default()
        };
        let bytes = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: None,
                prev_answer: Some("Prev"),
                prompt: "Shorter",
            },
        )
        .unwrap();
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(!raw.contains("image_url"));
        let val: Value = serde_json::from_slice(&bytes).unwrap();
        let msgs = val["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 4);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[1]["role"], "user");
        assert_eq!(msgs[2]["role"], "assistant");
        assert_eq!(msgs[2]["content"], "Prev");
        assert_eq!(msgs[3]["role"], "user");
        assert_eq!(msgs[3]["content"], "Shorter");
    }

    #[test]
    fn followup_payload_blank_prev_answer_and_prompt_only_fall_back() {
        let s = Settings {
            system_prompt: "sys".into(),
            ..Settings::default()
        };
        let bytes_img = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: Some("YWJj"),
                prev_answer: Some("   "),
                prompt: "Clarify",
            },
        )
        .unwrap();
        let val_img: Value = serde_json::from_slice(&bytes_img).unwrap();
        let msgs_img = val_img["messages"].as_array().unwrap();
        assert_eq!(msgs_img.len(), 2);
        assert_eq!(msgs_img[1]["content"][0]["text"], "Clarify");

        let bytes_plain = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: None,
                prev_answer: Some(" \t "),
                prompt: "Hello",
            },
        )
        .unwrap();
        let val_plain: Value = serde_json::from_slice(&bytes_plain).unwrap();
        let msgs_plain = val_plain["messages"].as_array().unwrap();
        assert_eq!(msgs_plain.len(), 2);
        assert_eq!(msgs_plain[1]["role"], "user");
        assert_eq!(msgs_plain[1]["content"], "Hello");
    }

    #[test]
    fn retry_replays_all_three_last_request_variants_and_zeroizes_on_replace_and_clear() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let s = Settings {
            base_url: String::new(),
            ..Settings::default()
        };
        let core = AppCore::new(rt.handle().clone(), s.clone(), false);

        // 1. Image -> Retry
        let cap = Arc::new("img64".to_string());
        let cap_weak = Arc::downgrade(&cap);
        start_stateless_stream(Arc::clone(&core), Arc::clone(&cap));
        drop(cap);
        let evs = core.drain_events();
        let cap_id = evs
            .iter()
            .find_map(|ev| match ev {
                UiEvent::StreamStarted { label: "Capture", capture_id, .. } => *capture_id,
                _ => None,
            })
            .expect("Capture StreamStarted with capture_id");
        start_retry_stream(Arc::clone(&core));
        let retry_evs = core.drain_events();
        assert!(retry_evs.iter().any(|ev| matches!(
            ev,
            UiEvent::StreamStarted { label: "Retry", capture_id, .. } if *capture_id == Some(cap_id)
        )));
        let stored_img = core.clone_last_request().unwrap();
        let (cid, inp) = last_request_user_input(&stored_img);
        assert_eq!(cid, Some(cap_id));
        let img_bytes = serialize_chat_request_bytes(&s, inp).unwrap();
        let img_json = std::str::from_utf8(&img_bytes).unwrap();
        assert!(img_json.contains("data:image/jpeg;base64,img64"));
        drop(stored_img);

        // 2. Text replaces & zeroizes prior Image -> Retry replays Text without image_url
        start_text_stream(Arc::clone(&core), "clipboard-text".into());
        assert!(cap_weak.upgrade().is_none());
        let _ = core.drain_events();
        start_retry_stream(Arc::clone(&core));
        let retry_txt_evs = core.drain_events();
        assert!(retry_txt_evs.iter().any(|ev| matches!(
            ev,
            UiEvent::StreamStarted { label: "Retry", capture_id: None, .. }
        )));
        let stored_txt = core.clone_last_request().unwrap();
        let (cid, inp) = last_request_user_input(&stored_txt);
        assert_eq!(cid, None);
        let txt_bytes = serialize_chat_request_bytes(&s, inp).unwrap();
        let txt_json = std::str::from_utf8(&txt_bytes).unwrap();
        assert!(txt_json.contains("clipboard-text"));
        assert!(!txt_json.contains("image_url"));
        drop(stored_txt);

        // 3a. Follow-up with capture -> Retry replays FollowUp with image + prev + prompt
        let cap2 = Arc::new("img64-b".to_string());
        let cap2_weak = Arc::downgrade(&cap2);
        start_followup_stream(
            Arc::clone(&core),
            Some((7, Arc::clone(&cap2))),
            Some("prev-ans".into()),
            "next-q".into(),
        );
        drop(cap2);
        let _ = core.drain_events();
        start_retry_stream(Arc::clone(&core));
        let retry_fu_img_evs = core.drain_events();
        assert!(retry_fu_img_evs.iter().any(|ev| matches!(
            ev,
            UiEvent::StreamStarted { label: "Retry", capture_id: Some(7), .. }
        )));
        let stored_fu_img = core.clone_last_request().unwrap();
        let (cid, inp) = last_request_user_input(&stored_fu_img);
        assert_eq!(cid, Some(7));
        let fu_img_bytes = serialize_chat_request_bytes(&s, inp).unwrap();
        let fu_img_json = std::str::from_utf8(&fu_img_bytes).unwrap();
        assert!(fu_img_json.contains("data:image/jpeg;base64,img64-b"));
        assert!(fu_img_json.contains("prev-ans"));
        assert!(fu_img_json.contains("next-q"));
        drop(stored_fu_img);

        // 3b. Text-only Follow-up replaces & zeroizes prior capture -> Retry omits image_url
        start_followup_stream(
            Arc::clone(&core),
            None,
            Some("text-prev".into()),
            "text-q".into(),
        );
        assert!(cap2_weak.upgrade().is_none());
        let _ = core.drain_events();
        start_retry_stream(Arc::clone(&core));
        let retry_fu_txt_evs = core.drain_events();
        assert!(retry_fu_txt_evs.iter().any(|ev| matches!(
            ev,
            UiEvent::StreamStarted { label: "Retry", capture_id: None, .. }
        )));
        let stored_fu_txt = core.clone_last_request().unwrap();
        let (cid, inp) = last_request_user_input(&stored_fu_txt);
        assert_eq!(cid, None);
        let fu_txt_bytes = serialize_chat_request_bytes(&s, inp).unwrap();
        let fu_txt_json = std::str::from_utf8(&fu_txt_bytes).unwrap();
        assert!(!fu_txt_json.contains("image_url"));
        assert!(fu_txt_json.contains("text-prev"));
        assert!(fu_txt_json.contains("text-q"));
        drop(stored_fu_txt);

        // Clear zeroizes & makes Retry a no-op
        core.clear_capture_ram();
        assert!(!core.has_last_request());
        start_retry_stream(Arc::clone(&core));
        assert!(core.drain_events().is_empty());
    }

    #[test]
    fn image_mime_for_base64_detects_png_and_defaults_to_jpeg() {
        let png_img = image::RgbImage::from_pixel(32, 32, image::Rgb([10, 20, 30]));
        let png_b64 = crate::capture::encode_snip_rgb_to_base64(png_img).unwrap();
        let jpeg_img = image::RgbImage::from_pixel(32, 32, image::Rgb([10, 20, 30]));
        let jpeg_b64 = crate::capture::encode_rgb_to_jpeg_base64(jpeg_img).unwrap();

        assert_eq!(image_mime_for_base64(&png_b64), "image/png");
        assert_eq!(image_mime_for_base64(&jpeg_b64), "image/jpeg");
        assert_eq!(image_mime_for_base64("YWJj"), "image/jpeg");
        assert_eq!(image_mime_for_base64(""), "image/jpeg");
    }

    #[test]
    fn serialize_chat_request_bytes_emits_png_data_uri_for_image_and_followup() {
        let s = Settings {
            system_prompt: "sys".into(),
            ..Settings::default()
        };
        let png_img = image::RgbImage::from_pixel(16, 16, image::Rgb([255, 255, 255]));
        let png_b64 = crate::capture::encode_snip_rgb_to_base64(png_img).unwrap();
        let expected_uri = format!("data:image/png;base64,{png_b64}");

        let img_bytes = serialize_chat_request_bytes(&s, UserInput::Image(&png_b64)).unwrap();
        let img_val: Value = serde_json::from_slice(&img_bytes).unwrap();
        assert_eq!(
            img_val["messages"][1]["content"][1]["image_url"]["url"],
            expected_uri
        );

        let fu_prev_bytes = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: Some(&png_b64),
                prev_answer: Some("prev"),
                prompt: "more",
            },
        )
        .unwrap();
        let fu_prev_val: Value = serde_json::from_slice(&fu_prev_bytes).unwrap();
        assert_eq!(
            fu_prev_val["messages"][1]["content"][1]["image_url"]["url"],
            expected_uri
        );

        let fu_no_prev_bytes = serialize_chat_request_bytes(
            &s,
            UserInput::FollowUp {
                base64_jpeg: Some(&png_b64),
                prev_answer: None,
                prompt: "more",
            },
        )
        .unwrap();
        let fu_no_prev_val: Value = serde_json::from_slice(&fu_no_prev_bytes).unwrap();
        assert_eq!(
            fu_no_prev_val["messages"][1]["content"][1]["image_url"]["url"],
            expected_uri
        );
    }

    #[test]
    fn bounded_body_buf_enforces_strict_models_limit() {
        let mut exact = BoundedBodyBuf::new(MAX_MODELS_BODY_BYTES, false);
        let half = vec![b'a'; MAX_MODELS_BODY_BYTES / 2];
        assert_eq!(exact.push(&half), Ok(false));
        assert_eq!(exact.push(&half), Ok(false));
        assert_eq!(exact.into_bytes().len(), MAX_MODELS_BODY_BYTES);

        let mut single_over = BoundedBodyBuf::new(MAX_MODELS_BODY_BYTES, false);
        let too_big = vec![b'b'; MAX_MODELS_BODY_BYTES + 1];
        let err = single_over.push(&too_big).unwrap_err();
        assert!(err.contains("response exceeded"), "got: {err}");
        assert!(err.contains("2 MiB"), "got: {err}");

        let mut multi_over = BoundedBodyBuf::new(MAX_MODELS_BODY_BYTES, false);
        let chunk = vec![b'c'; MAX_MODELS_BODY_BYTES];
        assert_eq!(multi_over.push(&chunk), Ok(false));
        let err2 = multi_over.push(b"x").unwrap_err();
        assert!(err2.contains("response exceeded"), "got: {err2}");
        assert!(err2.contains("2 MiB"), "got: {err2}");
    }

    #[test]
    fn check_body_limit_accepts_exact_and_rejects_excess() {
        assert_eq!(check_body_limit(None, MAX_MODELS_BODY_BYTES), Ok(()));
        assert_eq!(
            check_body_limit(Some(MAX_MODELS_BODY_BYTES as u64), MAX_MODELS_BODY_BYTES),
            Ok(())
        );
        let err = check_body_limit(
            Some(MAX_MODELS_BODY_BYTES as u64 + 1),
            MAX_MODELS_BODY_BYTES,
        )
        .unwrap_err();
        assert!(err.contains("response exceeded"), "got: {err}");
        assert!(err.contains("2 MiB"), "got: {err}");
    }

    #[test]
    fn bounded_body_buf_truncates_error_body_at_64_kib() {
        let mut acc = BoundedBodyBuf::new(MAX_ERROR_BODY_BYTES, true);
        let big = vec![b'e'; MAX_ERROR_BODY_BYTES + 1024];
        assert_eq!(acc.push(&big), Ok(true));
        let bytes = acc.into_bytes();
        assert_eq!(bytes.len(), MAX_ERROR_BODY_BYTES);
    }

    struct TrackedBytes {
        buf: Vec<u8>,
        dropped: Arc<std::sync::atomic::AtomicBool>,
        zeroed_on_drop: Arc<std::sync::atomic::AtomicBool>,
    }

    impl TrackedBytes {
        fn new(data: &[u8]) -> (Self, Arc<std::sync::atomic::AtomicBool>, Arc<std::sync::atomic::AtomicBool>) {
            let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let zeroed_on_drop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            (
                Self {
                    buf: data.to_vec(),
                    dropped: Arc::clone(&dropped),
                    zeroed_on_drop: Arc::clone(&zeroed_on_drop),
                },
                dropped,
                zeroed_on_drop,
            )
        }
    }

    impl AsRef<[u8]> for TrackedBytes {
        fn as_ref(&self) -> &[u8] {
            &self.buf
        }
    }

    impl AsMut<[u8]> for TrackedBytes {
        fn as_mut(&mut self) -> &mut [u8] {
            &mut self.buf
        }
    }

    impl Drop for TrackedBytes {
        fn drop(&mut self) {
            self.zeroed_on_drop
                .store(self.buf.iter().all(|&b| b == 0), Ordering::SeqCst);
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn zeroizing_body_zeroizes_on_drop_and_early_abort() {
        let payload = b"data:image/png;base64,secret-screenshot-data";
        let (tracked, dropped, zeroed) = TrackedBytes::new(payload);
        let body = zeroizing_body(crate::core::ZeroizeBytes::new(tracked));
        assert_eq!(body.as_bytes(), Some(&payload[..]));
        assert!(!dropped.load(Ordering::SeqCst));
        drop(body);
        assert!(dropped.load(Ordering::SeqCst));
        assert!(zeroed.load(Ordering::SeqCst));

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (tracked2, dropped2, zeroed2) = TrackedBytes::new(payload);
        rt.block_on(async move {
            let client = reqwest::Client::new();
            let handle = tokio::spawn(async move {
                let _req = client
                    .post("https://example.invalid")
                    .body(zeroizing_body(crate::core::ZeroizeBytes::new(tracked2)));
                std::future::pending::<()>().await;
            });
            tokio::task::yield_now().await;
            handle.abort();
            let _ = handle.await;
        });
        assert!(dropped2.load(Ordering::SeqCst));
        assert!(zeroed2.load(Ordering::SeqCst));
    }

    #[test]
    fn zeroizing_body_zeroizes_after_bytes_consumption() {
        let payload = b"data:image/jpeg;base64,another-secret-frame";
        let (tracked, dropped, zeroed) = TrackedBytes::new(payload);
        let mut bytes = zeroizing_body_bytes(crate::core::ZeroizeBytes::new(tracked));
        let chunk = bytes.split_off(0);
        assert_eq!(chunk.as_ref(), &payload[..]);
        assert!(!dropped.load(Ordering::SeqCst));
        drop(bytes);
        assert!(!dropped.load(Ordering::SeqCst));
        drop(chunk);
        assert!(dropped.load(Ordering::SeqCst));
        assert!(zeroed.load(Ordering::SeqCst));
    }
}
