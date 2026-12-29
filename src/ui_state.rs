use crate::markdown::MarkdownDoc;
use crate::settings::{self, EffortOption, HotkeyConfig, PromptPreset, Settings};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    Empty,
    Loading,
    Output,
    Error,
    Settings,
}

#[derive(Debug, Clone)]
pub struct UiState {
    pub show_settings: bool,
    pub streaming: bool,
    pub has_retry: bool,
    pub current_capture_id: Option<u64>,
    pub retry_capture_id: Option<u64>,
    pub reasoning_chars: usize,
    pub error: Option<String>,
    pub last_markdown: String,
    pub doc: Option<Arc<MarkdownDoc>>,
    pub key_read_failed_provider: Option<String>,
    pub interactive: bool,
    pub has_api_key: bool,
    pub loading_started_at: Option<Instant>,
    pub spinner_phase: f32,
    pub copy_all_feedback: Option<(bool, Instant)>,
    pub error_copy_feedback: Option<(bool, Instant)>,
    pub code_copy_feedback: HashMap<usize, (bool, Instant)>,
    pub header_models_open: bool,
    pub header_models_scroll: usize,
    pub header_models_syncing: bool,
    pub followup: TextFieldState,
    pub followup_focused: bool,
    pub history_len: usize,
    pub history_index: Option<usize>,
    pub history_meta: Option<(String, String)>,
    pub streaming_model: String,
    pub streaming_label: String,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            show_settings: false,
            streaming: false,
            has_retry: false,
            current_capture_id: None,
            retry_capture_id: None,
            reasoning_chars: 0,
            error: None,
            last_markdown: String::new(),
            doc: None,
            key_read_failed_provider: None,
            interactive: false,
            has_api_key: false,
            loading_started_at: None,
            spinner_phase: 0.0,
            copy_all_feedback: None,
            error_copy_feedback: None,
            code_copy_feedback: HashMap::new(),
            header_models_open: false,
            header_models_scroll: 0,
            header_models_syncing: false,
            followup: TextFieldState::new("", false, false),
            followup_focused: false,
            history_len: 0,
            history_index: None,
            history_meta: None,
            streaming_model: String::new(),
            streaming_label: String::new(),
        }
    }
}

impl UiState {
    pub fn has_output(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| !d.blocks.is_empty())
    }

    pub fn view(&self) -> ViewKind {
        if self.show_settings {
            ViewKind::Settings
        } else if self.error.is_some() {
            ViewKind::Error
        } else if self.has_output() {
            ViewKind::Output
        } else if self.streaming {
            ViewKind::Loading
        } else {
            ViewKind::Empty
        }
    }

    pub fn show_copy_all(&self) -> bool {
        !self.show_settings && self.has_output()
    }

    pub fn show_clear(&self) -> bool {
        !self.show_settings && !self.streaming && (self.has_output() || self.error.is_some())
    }

    pub fn show_stop(&self) -> bool {
        self.streaming
    }

    fn is_viewing_older_history(&self) -> bool {
        self.history_len > 0 && self.history_index.is_some_and(|i| i + 1 < self.history_len)
    }

    pub fn show_retry(&self) -> bool {
        !self.streaming
            && self.has_retry
            && self.view() == ViewKind::Output
            && !self.is_viewing_older_history()
            && self.current_capture_id == self.retry_capture_id
    }

    pub fn show_error_retry(&self) -> bool {
        !self.streaming && self.has_retry && self.view() == ViewKind::Error
    }

    pub fn show_followup(&self) -> bool {
        self.interactive
            && !self.show_settings
            && !self.streaming
            && (self.current_capture_id.is_some() || self.has_output() || self.history_len > 0)
    }

    pub fn show_history_nav(&self) -> bool {
        !self.show_settings && !self.streaming && self.history_len > 1
    }

    pub fn can_history_prev(&self) -> bool {
        self.show_history_nav() && self.history_index.is_some_and(|i| i > 0)
    }

    pub fn can_history_next(&self) -> bool {
        self.show_history_nav()
            && self.history_index.is_some_and(|i| i + 1 < self.history_len)
    }

    pub fn history_position_label(&self) -> Option<String> {
        self.show_history_nav()
            .then(|| {
                self.history_index
                    .map(|i| format!("{}/{}", i + 1, self.history_len))
            })
            .flatten()
    }

    pub fn loading_status(&self) -> Option<String> {
        if !self.streaming || self.has_output() {
            return None;
        }
        let elapsed = self
            .loading_started_at
            .map(|t| format!("{}s", t.elapsed().as_secs()));
        let thinking = (self.reasoning_chars > 0)
            .then(|| format!("Thinking… {} chars", format_thousands(self.reasoning_chars)));
        match (thinking, elapsed) {
            (Some(th), Some(el)) => Some(format!("{th} · {el}")),
            (Some(th), None) => Some(th),
            (None, Some(el)) => Some(el),
            (None, None) => None,
        }
    }

    pub fn has_feedback_active(&self) -> bool {
        self.copy_all_feedback.is_some()
            || self.error_copy_feedback.is_some()
            || !self.code_copy_feedback.is_empty()
    }

    pub fn loading_title(&self) -> &'static str {
        match self.streaming_label.as_str() {
            "Clipboard" => "Analyzing clipboard…",
            "Follow-up" => "Answering follow-up…",
            "Retry" => "Retrying request…",
            _ => "Analyzing screenshot…",
        }
    }

    pub fn loading_status_line(&self) -> String {
        if self.reasoning_chars > 0 {
            self.loading_status().unwrap_or_default()
        } else if let Some(t) = self.loading_started_at {
            format!("Waiting for response · {}s", t.elapsed().as_secs())
        } else {
            "Connecting…".into()
        }
    }

    pub fn error_title(&self) -> &'static str {
        let Some(msg) = self.error.as_deref() else {
            return "Request failed";
        };
        if is_hotkey_error(msg) {
            return "Shortcut conflict";
        }
        let lower = msg.to_ascii_lowercase();
        if lower.contains("api key") {
            "API key required"
        } else if lower.contains("clipboard") {
            "Clipboard unavailable"
        } else {
            "Request failed"
        }
    }

    pub fn clear(&mut self) {
        self.streaming = false;
        self.has_retry = false;
        self.current_capture_id = None;
        self.retry_capture_id = None;
        self.reasoning_chars = 0;
        self.error = None;
        self.copy_all_feedback = None;
        self.error_copy_feedback = None;
        crate::core::zeroize_string(&mut self.last_markdown);
        self.doc = None;
        self.loading_started_at = None;
        self.code_copy_feedback.clear();
        crate::core::zeroize_string(&mut self.followup.text);
        self.followup.caret = 0;
        self.followup.sel_anchor = None;
        self.followup_focused = false;
        self.history_len = 0;
        self.history_index = None;
        self.history_meta = None;
        crate::core::zeroize_string(&mut self.streaming_model);
        crate::core::zeroize_string(&mut self.streaming_label);
    }
}

pub fn format_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn clean_insert_text(raw: &str, multiline: bool) -> Option<crate::core::ZeroizeString> {
    if multiline {
        if !raw.contains('\r') {
            return None;
        }
        let mut out = String::with_capacity(raw.len());
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            } else {
                out.push(ch);
            }
        }
        Some(crate::core::ZeroizeString::new(out))
    } else {
        if !raw.contains(['\r', '\n']) {
            return None;
        }
        let mut out = String::with_capacity(raw.len());
        for ch in raw.chars() {
            if ch != '\r' && ch != '\n' {
                out.push(ch);
            }
        }
        Some(crate::core::ZeroizeString::new(out))
    }
}

pub fn format_opacity_pct(opacity: f64) -> String {
    format!("{}%", (settings::clamp_opacity(opacity) * 100.0).round() as i64)
}

pub fn format_font_scale_pct(scale: f64) -> String {
    format!(
        "{}%",
        (settings::clamp_font_scale(scale) * 100.0).round() as i64
    )
}

pub const MAX_DROPDOWN_VISIBLE: usize = 8;

pub fn filter_model_pool<'a>(
    pool: &'a [String],
    current: &str,
    filter_active: bool,
) -> Vec<(usize, &'a str, bool)> {
    let cur = current.trim();
    let exact = !cur.is_empty() && pool.iter().any(|m| m == cur);
    if !filter_active || cur.is_empty() || exact {
        return pool
            .iter()
            .enumerate()
            .map(|(i, m)| (i, m.as_str(), m == cur))
            .collect();
    }
    let q = cur.to_ascii_lowercase();
    pool.iter()
        .enumerate()
        .filter(|(_, m)| m.to_ascii_lowercase().contains(&q))
        .map(|(i, m)| (i, m.as_str(), false))
        .collect()
}

pub fn format_model_option_label<'a>(
    model: &'a str,
    model_vision: &HashMap<String, bool>,
) -> std::borrow::Cow<'a, str> {
    if model_vision.get(model) == Some(&false) {
        std::borrow::Cow::Owned(format!("{model} (text only)"))
    } else {
        std::borrow::Cow::Borrowed(model)
    }
}

pub fn format_model_chip(model: &str, effort: &str) -> String {
    let m = model.trim();
    if m.is_empty() {
        return String::new();
    }
    let e = effort.trim();
    if !e.is_empty() && e != settings::DEFAULT_REASONING_EFFORT {
        format!("{m} · {e}")
    } else {
        m.to_string()
    }
}

pub fn is_hotkey_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("shortcut") || lower.contains("register")
}

// --- Scroll state ---

#[derive(Debug, Clone)]
pub struct ScrollState {
    pub offset_y: f32,
    pub content_h: f32,
    pub viewport_h: f32,
    pub pinned: bool,
    pub thumb_dragging: Option<(f32, f32)>,
}

impl Default for ScrollState {
    fn default() -> Self {
        Self {
            offset_y: 0.0,
            content_h: 0.0,
            viewport_h: 0.0,
            pinned: true,
            thumb_dragging: None,
        }
    }
}

impl ScrollState {
    pub fn max_offset(&self) -> f32 {
        (self.content_h - self.viewport_h).max(0.0)
    }

    pub fn clamp(&mut self) {
        self.offset_y = self.offset_y.clamp(0.0, self.max_offset());
    }

    pub fn scroll_by(&mut self, delta: f32) {
        self.offset_y = (self.offset_y + delta).clamp(0.0, self.max_offset());
        self.pinned = (self.max_offset() - self.offset_y) <= 40.0;
    }

    pub fn jump_to_bottom(&mut self) {
        self.offset_y = self.max_offset();
        self.pinned = true;
    }

    pub fn sync_after_layout(&mut self, auto_follow: bool) {
        let max = self.max_offset();
        if auto_follow && self.pinned {
            self.offset_y = max;
        } else {
            self.offset_y = self.offset_y.clamp(0.0, max);
            self.pinned = (max - self.offset_y) <= 40.0;
        }
    }

    pub fn reset(&mut self) {
        self.offset_y = 0.0;
        self.pinned = true;
        self.thumb_dragging = None;
    }
}

// --- Text field editing (UTF-8 safe, UTF-16 aware for DirectWrite) ---

#[derive(Debug, Clone, Default)]
pub struct TextFieldState {
    pub text: String,
    pub caret: usize,
    pub sel_anchor: Option<usize>,
    pub multiline: bool,
    pub masked: bool,
}

impl TextFieldState {
    pub fn new(text: impl Into<String>, multiline: bool, masked: bool) -> Self {
        let text = text.into();
        let caret = text.len();
        Self {
            text,
            caret,
            sel_anchor: None,
            multiline,
            masked,
        }
    }

    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.caret = self.text.len();
        self.sel_anchor = None;
    }

    pub fn display_text(&self) -> std::borrow::Cow<'_, str> {
        if self.masked {
            std::borrow::Cow::Owned("•".repeat(self.text.chars().count()))
        } else {
            std::borrow::Cow::Borrowed(&self.text)
        }
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let a = self.sel_anchor?;
        if a == self.caret {
            None
        } else {
            Some((a.min(self.caret), a.max(self.caret)))
        }
    }

    pub fn selected_text(&self) -> &str {
        match self.selection_range() {
            Some((s, e)) => &self.text[s..e],
            None => "",
        }
    }

    pub fn select_all(&mut self) {
        self.sel_anchor = Some(0);
        self.caret = self.text.len();
    }

    pub fn delete_selection(&mut self) -> bool {
        if let Some((s, e)) = self.selection_range() {
            self.text.replace_range(s..e, "");
            self.caret = s;
            self.sel_anchor = None;
            true
        } else {
            false
        }
    }

    pub fn insert_str(&mut self, raw: &str) {
        let owned = clean_insert_text(raw, self.multiline);
        let cleaned = owned
            .as_ref()
            .map_or(raw, crate::core::ZeroizeString::as_str);
        if cleaned.is_empty() && self.selection_range().is_none() {
            return;
        }
        self.delete_selection();
        self.text.insert_str(self.caret, cleaned);
        self.caret += cleaned.len();
    }

    pub fn backspace(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret == 0 {
            return false;
        }
        let prev = prev_char_boundary(&self.text, self.caret);
        self.text.replace_range(prev..self.caret, "");
        self.caret = prev;
        true
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.delete_selection() {
            return true;
        }
        if self.caret >= self.text.len() {
            return false;
        }
        let next = next_char_boundary(&self.text, self.caret);
        self.text.replace_range(self.caret..next, "");
        true
    }

    pub fn move_left(&mut self, extend: bool, word: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.caret);
        } else if !extend {
            if let Some((s, _)) = self.selection_range() {
                self.caret = s;
                self.sel_anchor = None;
                return;
            }
            self.sel_anchor = None;
        }
        self.caret = if word {
            prev_word_boundary(&self.text, self.caret)
        } else {
            prev_char_boundary(&self.text, self.caret)
        };
    }

    pub fn move_right(&mut self, extend: bool, word: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.caret);
        } else if !extend {
            if let Some((_, e)) = self.selection_range() {
                self.caret = e;
                self.sel_anchor = None;
                return;
            }
            self.sel_anchor = None;
        }
        self.caret = if word {
            next_word_boundary(&self.text, self.caret)
        } else {
            next_char_boundary(&self.text, self.caret)
        };
    }

    pub fn move_home(&mut self, extend: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.caret);
        } else if !extend {
            self.sel_anchor = None;
        }
        self.caret = if self.multiline {
            self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1)
        } else {
            0
        };
    }

    pub fn move_end(&mut self, extend: bool) {
        if extend && self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.caret);
        } else if !extend {
            self.sel_anchor = None;
        }
        self.caret = if self.multiline {
            self.text[self.caret..]
                .find('\n')
                .map_or(self.text.len(), |i| self.caret + i)
        } else {
            self.text.len()
        };
    }

    pub fn set_caret(&mut self, byte_pos: usize, extend: bool) {
        let clamped = clamp_char_boundary(&self.text, byte_pos);
        if extend {
            if self.sel_anchor.is_none() {
                self.sel_anchor = Some(self.caret);
            }
        } else {
            self.sel_anchor = None;
        }
        self.caret = clamped;
    }

    pub fn display_utf16_offset(&self, byte_pos: usize) -> u32 {
        let clamped = clamp_char_boundary(&self.text, byte_pos);
        if self.masked {
            self.text[..clamped].chars().count() as u32
        } else {
            self.text[..clamped].encode_utf16().count() as u32
        }
    }

    pub fn byte_offset_from_display_utf16(&self, u16_pos: u32) -> usize {
        if self.masked {
            return self
                .text
                .char_indices()
                .nth(u16_pos as usize)
                .map_or(self.text.len(), |(i, _)| i);
        }
        let mut units = 0u32;
        for (i, ch) in self.text.char_indices() {
            if units >= u16_pos {
                return i;
            }
            units += ch.len_utf16() as u32;
        }
        self.text.len()
    }
}

fn clamp_char_boundary(s: &str, mut pos: usize) -> usize {
    pos = pos.min(s.len());
    while pos > 0 && !s.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

fn prev_char_boundary(s: &str, pos: usize) -> usize {
    if pos == 0 {
        return 0;
    }
    let mut p = pos.min(s.len()) - 1;
    while p > 0 && !s.is_char_boundary(p) {
        p -= 1;
    }
    p
}

fn next_char_boundary(s: &str, pos: usize) -> usize {
    if pos >= s.len() {
        return s.len();
    }
    let mut p = pos + 1;
    while p < s.len() && !s.is_char_boundary(p) {
        p += 1;
    }
    p
}

fn prev_word_boundary(s: &str, pos: usize) -> usize {
    let mut p = pos;
    while p > 0 {
        let prev = prev_char_boundary(s, p);
        if !s[prev..p].chars().next().is_some_and(char::is_whitespace) {
            break;
        }
        p = prev;
    }
    while p > 0 {
        let prev = prev_char_boundary(s, p);
        if s[prev..p].chars().next().is_some_and(char::is_whitespace) {
            break;
        }
        p = prev;
    }
    p
}

fn next_word_boundary(s: &str, pos: usize) -> usize {
    let mut p = pos;
    while p < s.len() {
        let next = next_char_boundary(s, p);
        if s[p..next].chars().next().is_some_and(char::is_whitespace) {
            break;
        }
        p = next;
    }
    while p < s.len() {
        let next = next_char_boundary(s, p);
        if !s[p..next].chars().next().is_some_and(char::is_whitespace) {
            break;
        }
        p = next;
    }
    p
}

// --- Settings form & hit-testing types ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    Provider,
    ApiKey,
    BaseUrl,
    Model,
    Effort,
    Preset,
    SystemPrompt,
    OpacitySlider,
    FontScaleSlider,
    HotkeysToggle,
    Hotkey(usize),
    CancelBtn,
    SaveBtn,
    FollowUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropdownKind {
    Provider,
    Effort,
    SyncedModels,
    Preset,
}

#[derive(Debug, Clone)]
pub struct SettingsFormState {
    pub provider: String,
    pub api_key: TextFieldState,
    pub api_key_dirty: bool,
    pub key_read_error: Option<String>,
    pub base_url: TextFieldState,
    pub model: TextFieldState,
    pub synced_models: Vec<String>,
    pub synced_efforts: HashMap<String, Vec<String>>,
    pub synced_vision: HashMap<String, bool>,
    pub draft_profiles: HashMap<String, settings::ProviderProfile>,
    pub draft_custom_url: String,
    pub model_dirty: bool,
    pub model_filter_active: bool,
    pub sync_pending_on_blur: bool,
    pub synced_pool_valid: bool,
    pub dropdown_scroll: usize,
    pub dropdown_highlight: usize,
    pub effort_options: Vec<EffortOption>,
    pub selected_effort: String,
    pub effort_hint: String,
    pub syncing_models: bool,
    pub presets: Vec<PromptPreset>,
    pub active_preset: Option<usize>,
    pub base_prompt: String,
    pub system_prompt: TextFieldState,
    pub opacity: f64,
    pub font_scale: f64,
    pub hotkeys_open: bool,
    pub hotkeys: HotkeyConfig,
    pub status_error: Option<String>,
    pub focused: Option<FocusTarget>,
    pub open_dropdown: Option<DropdownKind>,
}

impl SettingsFormState {
    pub fn from_settings(
        s: &Settings,
        active_hotkeys: &HotkeyConfig,
        api_key: String,
        key_read_error: Option<String>,
    ) -> Self {
        let provider = settings::normalize_provider(&s.provider);
        let mut draft_profiles = s.provider_profiles.clone();
        settings::record_provider_profile(
            &mut draft_profiles,
            &provider,
            &s.model,
            &s.reasoning_effort,
        );
        let draft_custom_url = if provider == "custom" {
            s.base_url.clone()
        } else {
            String::new()
        };
        let resolved = settings::resolve_effort_options(
            &provider,
            &s.model,
            &s.reasoning_effort,
            &HashMap::new(),
        );
        Self {
            provider,
            api_key: TextFieldState::new(api_key, false, true),
            api_key_dirty: false,
            key_read_error,
            base_url: TextFieldState::new(s.base_url.clone(), false, false),
            model: TextFieldState::new(s.model.clone(), false, false),
            synced_models: Vec::new(),
            synced_efforts: HashMap::new(),
            synced_vision: HashMap::new(),
            draft_profiles,
            draft_custom_url,
            model_dirty: false,
            model_filter_active: false,
            sync_pending_on_blur: false,
            synced_pool_valid: false,
            dropdown_scroll: 0,
            dropdown_highlight: 0,
            effort_options: resolved.options,
            selected_effort: resolved.selected,
            effort_hint: String::new(),
            syncing_models: false,
            presets: (0..s.preset_count())
                .filter_map(|i| s.preset_at(i))
                .map(|(name, prompt)| PromptPreset {
                    name: name.into(),
                    prompt: prompt.into(),
                })
                .collect(),
            active_preset: s.active_preset.filter(|&i| i < s.preset_count()),
            base_prompt: s.system_prompt.clone(),
            system_prompt: TextFieldState::new(s.active_system_prompt().to_string(), true, false),
            opacity: settings::clamp_opacity(s.opacity),
            font_scale: settings::clamp_font_scale(s.font_scale),
            hotkeys_open: false,
            hotkeys: active_hotkeys.clone(),
            status_error: None,
            focused: None,
            open_dropdown: None,
        }
    }

    pub fn tab_order(&self) -> Vec<FocusTarget> {
        let mut order = Vec::with_capacity(12 + settings::HOTKEY_SPECS.len());
        order.extend_from_slice(&[
            FocusTarget::Provider,
            FocusTarget::ApiKey,
            FocusTarget::BaseUrl,
            FocusTarget::Model,
            FocusTarget::Effort,
            FocusTarget::Preset,
            FocusTarget::SystemPrompt,
            FocusTarget::OpacitySlider,
            FocusTarget::FontScaleSlider,
            FocusTarget::HotkeysToggle,
        ]);
        if self.hotkeys_open {
            for i in 0..settings::HOTKEY_SPECS.len() {
                order.push(FocusTarget::Hotkey(i));
            }
        }
        order.push(FocusTarget::CancelBtn);
        order.push(FocusTarget::SaveBtn);
        order
    }

    pub fn step_focus(&mut self, reverse: bool) -> FocusTarget {
        let order = self.tab_order();
        let next = match self.focused.and_then(|cur| order.iter().position(|t| *t == cur)) {
            None => {
                if reverse {
                    order[order.len() - 1]
                } else {
                    order[0]
                }
            }
            Some(i) => {
                if reverse {
                    order[(i + order.len() - 1) % order.len()]
                } else {
                    order[(i + 1) % order.len()]
                }
            }
        };
        self.focused = Some(next);
        next
    }

    pub fn active_text_field_mut(&mut self) -> Option<&mut TextFieldState> {
        match self.focused {
            Some(FocusTarget::ApiKey) => Some(&mut self.api_key),
            Some(FocusTarget::BaseUrl) => Some(&mut self.base_url),
            Some(FocusTarget::Model) => Some(&mut self.model),
            Some(FocusTarget::SystemPrompt) => Some(&mut self.system_prompt),
            _ => None,
        }
    }

    pub fn is_hotkey_focused(&self) -> bool {
        matches!(self.focused, Some(FocusTarget::Hotkey(_)))
    }

    /// Handles dirty/filter/dropdown state transitions after editing a Settings text field.
    /// Returns `(sync_now, model_edited)`.
    pub fn on_text_field_edited(&mut self, target: FocusTarget, pasted: bool) -> (bool, bool) {
        match target {
            FocusTarget::ApiKey => {
                self.api_key_dirty = true;
                self.synced_pool_valid = false;
                if pasted {
                    (!self.base_url.text.trim().is_empty(), false)
                } else {
                    self.sync_pending_on_blur = true;
                    (false, false)
                }
            }
            FocusTarget::BaseUrl => {
                self.synced_pool_valid = false;
                if pasted {
                    (!self.base_url.text.trim().is_empty(), false)
                } else {
                    self.sync_pending_on_blur = true;
                    (false, false)
                }
            }
            FocusTarget::Model => {
                self.model_dirty = true;
                self.model_filter_active = true;
                self.dropdown_scroll = 0;
                self.dropdown_highlight = 0;
                let cur = self.model.text.trim();
                let exact = !cur.is_empty() && self.synced_models.iter().any(|m| m == cur);
                let has_matches =
                    !filter_model_pool(&self.synced_models, &self.model.text, true).is_empty();
                if has_matches && !exact {
                    self.open_dropdown = Some(DropdownKind::SyncedModels);
                } else if self.open_dropdown == Some(DropdownKind::SyncedModels) {
                    self.open_dropdown = None;
                }
                (false, true)
            }
            _ => (false, false),
        }
    }

    pub fn select_preset(&mut self, next: Option<usize>) {
        match self.active_preset {
            Some(i) if i < self.presets.len() => {
                self.presets[i].prompt = self.system_prompt.text.clone();
            }
            _ => self.base_prompt = self.system_prompt.text.clone(),
        }
        self.active_preset = next.filter(|&i| i < self.presets.len());
        let text = match self.active_preset {
            Some(i) => self.presets[i].prompt.clone(),
            None => self.base_prompt.clone(),
        };
        self.system_prompt.set_text(text);
    }

    pub fn to_settings(&self) -> Settings {
        let mut presets = self.presets.clone();
        let mut base = self.base_prompt.clone();
        let active_preset = self.active_preset.filter(|&i| i < presets.len());
        match active_preset {
            Some(i) => presets[i].prompt = self.system_prompt.text.clone(),
            None => base = self.system_prompt.text.clone(),
        }
        if presets == settings::default_prompt_presets() {
            presets.clear();
        }
        Settings {
            provider: self.provider.clone(),
            base_url: self.base_url.text.clone(),
            model: self.model.text.clone(),
            reasoning_effort: self.selected_effort.clone(),
            system_prompt: base,
            opacity: settings::clamp_opacity(self.opacity),
            font_scale: settings::clamp_font_scale(self.font_scale),
            hotkeys: self.hotkeys.clone(),
            window: None,
            provider_profiles: HashMap::new(),
            prompt_presets: presets,
            active_preset,
        }
    }
}

impl Drop for SettingsFormState {
    fn drop(&mut self) {
        crate::core::zeroize_string(&mut self.api_key.text);
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(self) -> f32 {
        self.y + self.h
    }

    pub fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn intersect(self, other: RectF) -> Option<RectF> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        (x1 > x0 && y1 > y0).then_some(RectF::new(x0, y0, x1 - x0, y1 - y0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitId {
    HeaderDrag,
    ModeToggle,
    PresetChip,
    ModelChip,
    HeaderModelOption(usize),
    Stop,
    Retry,
    HistoryPrev,
    HistoryNext,
    FollowUpInput,
    FollowUpSend,
    CopyAll,
    Clear,
    SettingsToggle,
    ActionFull,
    ActionSnip,
    ActionClipboard,
    OpenSettings,
    CopyError,
    DismissError,
    CopyCode(usize),
    Link(String),
    JumpBottom,
    ScrollTrack,
    ScrollThumb,
    // Settings
    ProviderDropdown,
    EffortDropdown,
    ModelsDropdownBtn,
    DropdownOption(DropdownKind, usize),
    ApiKeyInput,
    ToggleKeyMask,
    BaseUrlInput,
    ModelInput,
    SyncModels,
    PresetDropdown,
    SystemPromptInput,
    OpacitySlider,
    FontScaleSlider,
    HotkeysToggle,
    ResetHotkeys,
    HotkeyInput(usize),
    CancelSettings,
    SaveSettings,
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: RectF,
    pub id: HitId,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{Block, InlineRun};

    #[test]
    fn view_precedence_and_action_flags_match_v023() {
        let mut ui = UiState::default();
        assert_eq!(ui.view(), ViewKind::Empty);
        assert!(!ui.show_copy_all());
        assert!(!ui.show_clear());
        assert!(!ui.show_stop());

        ui.streaming = true;
        ui.has_retry = true;
        ui.current_capture_id = Some(1);
        ui.retry_capture_id = Some(1);
        assert_eq!(ui.view(), ViewKind::Loading);
        assert!(ui.show_stop());
        assert!(!ui.show_clear());
        assert!(!ui.show_retry());

        ui.reasoning_chars = 1240;
        assert_eq!(ui.loading_status().as_deref(), Some("Thinking… 1,240 chars"));

        ui.doc = Some(Arc::new(MarkdownDoc {
            blocks: vec![Block::Paragraph {
                runs: vec![InlineRun {
                    text: "hi".into(),
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                    math: false,
                    link: None,
                }],
            }],
        }));
        assert_eq!(ui.view(), ViewKind::Output);
        assert!(ui.loading_status().is_none());
        assert!(ui.show_copy_all());
        assert!(!ui.show_clear());

        ui.streaming = false;
        assert!(ui.show_clear());
        assert!(ui.show_retry());
        assert!(!ui.show_error_retry());

        ui.error = Some("boom".into());
        assert_eq!(ui.view(), ViewKind::Error);
        assert!(ui.show_clear());
        assert!(!ui.show_retry());
        assert!(ui.show_error_retry());

        ui.show_settings = true;
        assert_eq!(ui.view(), ViewKind::Settings);
        assert!(!ui.show_copy_all());
        assert!(!ui.show_clear());
    }

    #[test]
    fn clear_wipes_capture_and_blocks_later_error_retry() {
        let mut ui = UiState {
            streaming: false,
            has_retry: true,
            current_capture_id: Some(3),
            retry_capture_id: Some(3),
            reasoning_chars: 42,
            last_markdown: "answer".into(),
            ..Default::default()
        };
        ui.clear();
        assert!(!ui.has_retry);
        assert_eq!(ui.current_capture_id, None);
        assert_eq!(ui.retry_capture_id, None);
        assert!(!ui.has_output());
        assert_eq!(ui.reasoning_chars, 0);
        assert!(ui.last_markdown.is_empty());

        ui.error = Some("later".into());
        assert!(!ui.show_retry());
        assert!(!ui.show_error_retry());
    }

    #[test]
    fn retry_visibility_supports_text_and_followup_and_respects_capture_id_and_history() {
        let output_doc = Arc::new(MarkdownDoc {
            blocks: vec![Block::Paragraph {
                runs: vec![InlineRun {
                    text: "ok".into(),
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                    math: false,
                    link: None,
                }],
            }],
        });

        // Clipboard text Output -> Retry visible
        let mut ui = UiState {
            interactive: true,
            has_retry: true,
            current_capture_id: None,
            retry_capture_id: None,
            doc: Some(Arc::clone(&output_doc)),
            ..Default::default()
        };
        assert!(ui.show_retry());

        // Clipboard text Error with no history/output -> Retry visible, Follow-up hidden
        ui.doc = None;
        ui.error = Some("timeout".into());
        assert!(ui.show_error_retry());
        assert!(!ui.show_followup());

        // Follow-up Output/Error (image-backed) -> Retry visible
        ui.error = None;
        ui.doc = Some(Arc::clone(&output_doc));
        ui.current_capture_id = Some(5);
        ui.retry_capture_id = Some(5);
        assert!(ui.show_retry());
        ui.error = Some("boom".into());
        assert!(ui.show_error_retry());

        // Viewing older history entry -> Retry hidden
        ui.error = None;
        ui.history_len = 2;
        ui.history_index = Some(0);
        assert!(!ui.show_retry());

        // Dismissed error showing older Capture A while retry is text-only (None) -> Retry hidden
        ui.history_index = Some(1);
        ui.current_capture_id = Some(1);
        ui.retry_capture_id = None;
        assert!(!ui.show_retry());
    }

    #[test]
    fn text_field_handles_utf8_emoji_and_utf16_offsets() {
        let mut f = TextFieldState::new("a🚀b", false, false);
        assert_eq!(f.display_utf16_offset(f.text.len()), 4);
        assert_eq!(f.byte_offset_from_display_utf16(3), 5);
        f.move_left(false, false); // before 'b'
        f.move_left(true, false); // select '🚀'
        assert_eq!(f.selected_text(), "🚀");
        f.insert_str("Привет");
        assert_eq!(f.text, "aПриветb");
        f.select_all();
        assert_eq!(f.selected_text(), "aПриветb");
        assert!(f.backspace());
        assert_eq!(f.text, "");

        let masked = TextFieldState::new("a🚀b", false, true);
        assert_eq!(masked.display_text(), "•••");
        assert_eq!(masked.display_utf16_offset(masked.text.len()), 3);
    }

    #[test]
    fn scroll_state_pins_within_40_dips() {
        let mut s = ScrollState {
            content_h: 1000.0,
            viewport_h: 400.0,
            ..Default::default()
        };
        s.sync_after_layout(true);
        assert_eq!(s.offset_y, 600.0);
        assert!(s.pinned);

        s.scroll_by(-20.0);
        assert!(s.pinned);
        s.scroll_by(-50.0);
        assert!(!s.pinned);

        s.content_h = 1200.0;
        s.sync_after_layout(true);
        assert_eq!(s.offset_y, 530.0);
        s.jump_to_bottom();
        assert_eq!(s.offset_y, 800.0);
        assert!(s.pinned);
    }

    #[test]
    fn filter_model_pool_keeps_full_pool_until_user_filters_non_exact() {
        let pool = vec![
            "deepseek-v4-1-flash-1017".to_string(),
            "gpt-6-1-sol".to_string(),
            "GPT-6-Luna".to_string(),
        ];

        // Exact match with filter_active still shows the full pool and highlights current.
        let exact = filter_model_pool(&pool, "deepseek-v4-1-flash-1017", true);
        assert_eq!(
            exact,
            vec![
                (0, "deepseek-v4-1-flash-1017", true),
                (1, "gpt-6-1-sol", false),
                (2, "GPT-6-Luna", false),
            ]
        );

        // Inactive filter shows full pool even for an unknown custom string.
        let full = filter_model_pool(&pool, "custom-unknown", false);
        assert_eq!(full.len(), 3);
        assert!(full.iter().all(|(_, _, sel)| !sel));

        // Partial query with active filter matches case-insensitively.
        let partial = filter_model_pool(&pool, "gpt-6", true);
        assert_eq!(partial, vec![(1, "gpt-6-1-sol", false), (2, "GPT-6-Luna", false)]);

        // Non-matching query with active filter returns empty.
        assert!(filter_model_pool(&pool, "does-not-exist", true).is_empty());
    }

    #[test]
    fn format_model_option_label_tags_only_explicit_non_vision() {
        let vision = HashMap::from([
            ("text-model".to_string(), false),
            ("vision-model".to_string(), true),
        ]);
        assert_eq!(
            format_model_option_label("text-model", &vision),
            "text-model (text only)"
        );
        assert_eq!(
            format_model_option_label("vision-model", &vision),
            "vision-model"
        );
        assert_eq!(
            format_model_option_label("unknown-model", &vision),
            "unknown-model"
        );
    }

    #[test]
    fn settings_form_preset_switch_keeps_edits() {
        let def = Settings::default();
        let untouched =
            SettingsFormState::from_settings(&def, &def.hotkeys, String::new(), None);
        assert_eq!(untouched.presets.len(), 4);
        assert_eq!(untouched.system_prompt.text, settings::DEFAULT_SYSTEM_PROMPT);
        assert!(untouched.to_settings().prompt_presets.is_empty());

        let mut form = untouched;
        form.system_prompt.set_text("base2");
        form.select_preset(Some(0));
        assert_eq!(form.system_prompt.text, settings::DEFAULT_PRESETS[0].1);

        form.system_prompt.set_text("p0");
        form.select_preset(None);
        assert_eq!(form.system_prompt.text, "base2");

        let out = form.to_settings();
        assert_eq!(out.system_prompt, "base2");
        assert_eq!(out.prompt_presets.len(), 4);
        assert_eq!(out.prompt_presets[0].prompt, "p0");
        assert_eq!(out.active_preset, None);
    }

    #[test]
    fn followup_input_shown_only_in_interactive_with_capture_or_answer() {
        let mut ui = UiState::default();
        assert!(!ui.show_followup());

        ui.current_capture_id = Some(1);
        assert!(!ui.show_followup()); // Stealth mode

        ui.interactive = true;
        assert!(ui.show_followup());

        ui.streaming = true;
        assert!(!ui.show_followup());

        ui.streaming = false;
        ui.show_settings = true;
        assert!(!ui.show_followup());

        ui.show_settings = false;
        ui.current_capture_id = None;
        assert!(!ui.show_followup());

        ui.history_len = 1;
        assert!(ui.show_followup());

        ui.history_len = 0;
        ui.doc = Some(Arc::new(MarkdownDoc {
            blocks: vec![Block::Paragraph {
                runs: vec![InlineRun {
                    text: "answer".into(),
                    bold: false,
                    italic: false,
                    strike: false,
                    code: false,
                    math: false,
                    link: None,
                }],
            }],
        }));
        assert!(ui.show_followup());
    }

    #[test]
    fn history_nav_flags_and_clear_reset_history_and_followup() {
        let mut ui = UiState {
            history_len: 1,
            history_index: Some(0),
            ..Default::default()
        };
        assert!(!ui.show_history_nav());
        assert!(!ui.can_history_prev());
        assert!(!ui.can_history_next());
        assert_eq!(ui.history_position_label(), None);

        ui.history_len = 3;
        ui.history_index = Some(0);
        assert!(ui.show_history_nav());
        assert!(!ui.can_history_prev());
        assert!(ui.can_history_next());
        assert_eq!(ui.history_position_label().as_deref(), Some("1/3"));

        ui.history_index = Some(1);
        assert!(ui.can_history_prev());
        assert!(ui.can_history_next());
        assert_eq!(ui.history_position_label().as_deref(), Some("2/3"));

        ui.history_index = Some(2);
        assert!(ui.can_history_prev());
        assert!(!ui.can_history_next());
        assert_eq!(ui.history_position_label().as_deref(), Some("3/3"));

        ui.streaming = true;
        assert!(!ui.show_history_nav());
        ui.streaming = false;
        ui.show_settings = true;
        assert!(!ui.show_history_nav());
        ui.show_settings = false;

        ui.followup.set_text("why step 2?");
        ui.followup_focused = true;
        ui.history_meta = Some(("m".into(), "Capture".into()));
        ui.streaming_model = "m".into();
        ui.streaming_label = "Capture".into();

        ui.clear();
        assert!(ui.followup.text.is_empty());
        assert_eq!(ui.followup.caret, 0);
        assert_eq!(ui.followup.sel_anchor, None);
        assert!(!ui.followup_focused);
        assert_eq!(ui.history_len, 0);
        assert_eq!(ui.history_index, None);
        assert_eq!(ui.history_meta, None);
        assert!(ui.streaming_model.is_empty());
        assert!(ui.streaming_label.is_empty());
    }

    #[test]
    fn format_font_scale_pct_and_rect_intersect() {
        assert_eq!(format_font_scale_pct(0.5), "85%");
        assert_eq!(format_font_scale_pct(1.0), "100%");
        assert_eq!(format_font_scale_pct(1.15), "115%");
        assert_eq!(format_font_scale_pct(2.0), "130%");
        assert_eq!(format_font_scale_pct(f64::NAN), "100%");

        let a = RectF::new(10.0, 20.0, 100.0, 80.0);
        let b = RectF::new(50.0, 60.0, 100.0, 80.0);
        let hit = a.intersect(b).unwrap();
        assert_eq!(hit.x, 50.0);
        assert_eq!(hit.y, 60.0);
        assert_eq!(hit.w, 60.0);
        assert_eq!(hit.h, 40.0);
        assert!(a.intersect(RectF::new(110.0, 20.0, 10.0, 10.0)).is_none());
    }

    #[test]
    fn settings_form_tab_order_and_step_focus_wrap() {
        let def = Settings::default();
        let mut form =
            SettingsFormState::from_settings(&def, &def.hotkeys, String::new(), None);
        let closed = form.tab_order();
        assert_eq!(closed.len(), 12);
        assert_eq!(closed.first(), Some(&FocusTarget::Provider));
        assert_eq!(closed.last(), Some(&FocusTarget::SaveBtn));
        assert!(!closed.contains(&FocusTarget::Hotkey(0)));

        assert_eq!(form.step_focus(false), FocusTarget::Provider);
        assert_eq!(form.step_focus(true), FocusTarget::SaveBtn);
        assert_eq!(form.step_focus(false), FocusTarget::Provider);

        form.focused = None;
        assert_eq!(form.step_focus(true), FocusTarget::SaveBtn);

        form.hotkeys_open = true;
        let open = form.tab_order();
        assert_eq!(open.len(), 12 + settings::HOTKEY_SPECS.len());
        form.focused = Some(FocusTarget::HotkeysToggle);
        assert_eq!(form.step_focus(false), FocusTarget::Hotkey(0));
        form.focused = Some(FocusTarget::Hotkey(settings::HOTKEY_SPECS.len() - 1));
        assert_eq!(form.step_focus(false), FocusTarget::CancelBtn);
        assert_eq!(
            form.step_focus(true),
            FocusTarget::Hotkey(settings::HOTKEY_SPECS.len() - 1)
        );
    }

    #[test]
    fn loading_and_error_titles_and_status_line() {
        let mut ui = UiState::default();
        assert_eq!(ui.loading_title(), "Analyzing screenshot…");
        assert_eq!(ui.loading_status_line(), "Connecting…");
        ui.streaming_label = "Clipboard".into();
        assert_eq!(ui.loading_title(), "Analyzing clipboard…");
        ui.streaming_label = "Follow-up".into();
        assert_eq!(ui.loading_title(), "Answering follow-up…");
        ui.streaming_label = "Retry".into();
        assert_eq!(ui.loading_title(), "Retrying request…");

        ui.streaming = true;
        ui.loading_started_at = Some(Instant::now());
        assert!(ui.loading_status_line().starts_with("Waiting for response · "));
        ui.reasoning_chars = 512;
        assert!(ui.loading_status_line().starts_with("Thinking… 512 chars"));

        ui.error = Some("Shortcut for Full Capture is already registered".into());
        assert_eq!(ui.error_title(), "Shortcut conflict");
        ui.error = Some("API key missing for Hexide".into());
        assert_eq!(ui.error_title(), "API key required");
        ui.error = Some("Clipboard has no text".into());
        assert_eq!(ui.error_title(), "Clipboard unavailable");
        ui.error = Some("HTTP 502: bad gateway".into());
        assert_eq!(ui.error_title(), "Request failed");

        assert!(!ui.has_feedback_active());
        ui.copy_all_feedback = Some((true, Instant::now()));
        ui.error_copy_feedback = Some((true, Instant::now()));
        assert!(ui.has_feedback_active());
        ui.clear();
        assert!(!ui.has_feedback_active());
        assert!(ui.copy_all_feedback.is_none());
        assert!(ui.error_copy_feedback.is_none());
    }

    #[test]
    fn settings_form_on_text_field_edited_resets_highlight_and_toggles_model_dropdown() {
        let def = Settings::default();
        let mut form =
            SettingsFormState::from_settings(&def, &def.hotkeys, "sk-test".into(), None);
        form.synced_models = vec!["alpha-vision".into(), "beta-text".into()];
        form.dropdown_scroll = 3;
        form.dropdown_highlight = 7;

        form.model.set_text("alpha");
        let (sync_now, model_edited) = form.on_text_field_edited(FocusTarget::Model, false);
        assert!(!sync_now);
        assert!(model_edited);
        assert!(form.model_dirty);
        assert!(form.model_filter_active);
        assert_eq!(form.dropdown_scroll, 0);
        assert_eq!(form.dropdown_highlight, 0);
        assert_eq!(form.open_dropdown, Some(DropdownKind::SyncedModels));

        form.model.set_text("alpha-vision");
        form.on_text_field_edited(FocusTarget::Model, false);
        assert_eq!(form.open_dropdown, None);

        assert_eq!(form.on_text_field_edited(FocusTarget::ApiKey, true), (true, false));
        assert!(form.api_key_dirty);
    }

    #[test]
    fn clean_insert_text_avoids_alloc_on_clean_input_and_normalizes_newlines() {
        assert!(clean_insert_text("plain key", false).is_none());
        assert!(clean_insert_text("line1\nline2", true).is_none());

        let single = clean_insert_text("sk-\r\nabc\rdef\n", false).expect("strips newlines");
        assert_eq!(single.as_str(), "sk-abcdef");

        let multi = clean_insert_text("a\r\nb\rc\r\r\nd", true).expect("normalizes CR");
        assert_eq!(multi.as_str(), "a\nb\nc\n\nd");
    }

    #[test]
    fn insert_str_strips_newlines_and_replaces_selection_safely() {
        let mut masked = TextFieldState::new("old-secret", false, true);
        masked.select_all();
        masked.insert_str("sk-\r\nnew\n");
        assert_eq!(masked.text, "sk-new");
        assert_eq!(masked.caret, 6);
        assert!(masked.selection_range().is_none());

        // Newline-only paste with active selection clears the selection.
        masked.select_all();
        masked.insert_str("\r\n");
        assert_eq!(masked.text, "");
        assert_eq!(masked.caret, 0);

        // Newline-only paste without selection is a no-op.
        masked.set_text("keep");
        masked.insert_str("\r\n");
        assert_eq!(masked.text, "keep");
        assert_eq!(masked.caret, 4);

        let mut multi = TextFieldState::new("x", true, false);
        multi.insert_str("\r\na\rb\r\r\nc");
        assert_eq!(multi.text, "x\na\nb\n\nc");
        assert_eq!(multi.caret, multi.text.len());
    }
}
