use crate::markdown::MarkdownDoc;
use crate::settings::{self, EffortOption, HotkeyConfig, Settings};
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
    pub has_capture: bool,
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
    pub code_copy_feedback: HashMap<usize, (bool, Instant)>,
    pub header_models_open: bool,
    pub header_models_scroll: usize,
    pub header_models_syncing: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            show_settings: false,
            streaming: false,
            has_capture: false,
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
            code_copy_feedback: HashMap::new(),
            header_models_open: false,
            header_models_scroll: 0,
            header_models_syncing: false,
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

    pub fn show_retry(&self) -> bool {
        !self.streaming && self.has_capture && self.view() == ViewKind::Output
    }

    pub fn show_error_retry(&self) -> bool {
        !self.streaming && self.has_capture && self.view() == ViewKind::Error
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

    pub fn clear(&mut self) {
        self.streaming = false;
        self.has_capture = false;
        self.reasoning_chars = 0;
        self.error = None;
        self.last_markdown.clear();
        self.doc = None;
        self.loading_started_at = None;
        self.code_copy_feedback.clear();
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

pub fn format_opacity_pct(opacity: f64) -> String {
    format!("{}%", (settings::clamp_opacity(opacity) * 100.0).round() as i64)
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
        let cleaned = if self.multiline {
            raw.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            raw.replace(['\r', '\n'], "")
        };
        if cleaned.is_empty() && self.selection_range().is_none() {
            return;
        }
        self.delete_selection();
        self.text.insert_str(self.caret, &cleaned);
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
    ApiKey,
    BaseUrl,
    Model,
    SystemPrompt,
    Hotkey(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropdownKind {
    Provider,
    Effort,
    SyncedModels,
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
    pub effort_options: Vec<EffortOption>,
    pub selected_effort: String,
    pub effort_hint: String,
    pub syncing_models: bool,
    pub system_prompt: TextFieldState,
    pub opacity: f64,
    pub hotkeys_open: bool,
    pub hotkeys: HotkeyConfig,
    pub status_error: Option<String>,
    pub focused: Option<FocusTarget>,
    pub open_dropdown: Option<DropdownKind>,
    pub slider_dragging: bool,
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
            effort_options: resolved.options,
            selected_effort: resolved.selected,
            effort_hint: String::new(),
            syncing_models: false,
            system_prompt: TextFieldState::new(s.system_prompt.clone(), true, false),
            opacity: settings::clamp_opacity(s.opacity),
            hotkeys_open: false,
            hotkeys: active_hotkeys.clone(),
            status_error: None,
            focused: None,
            open_dropdown: None,
            slider_dragging: false,
        }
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

    pub fn to_settings(&self) -> Settings {
        Settings {
            provider: self.provider.clone(),
            base_url: self.base_url.text.clone(),
            model: self.model.text.clone(),
            reasoning_effort: self.selected_effort.clone(),
            system_prompt: self.system_prompt.text.clone(),
            opacity: settings::clamp_opacity(self.opacity),
            hotkeys: self.hotkeys.clone(),
            window: None,
            provider_profiles: HashMap::new(),
        }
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitId {
    HeaderDrag,
    ModeToggle,
    ModelChip,
    HeaderModelOption(usize),
    Stop,
    Retry,
    CopyAll,
    Clear,
    SettingsToggle,
    ActionFull,
    ActionSnip,
    OpenSettings,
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
    SystemPromptInput,
    OpacitySlider,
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
        ui.has_capture = true;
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
            has_capture: true,
            reasoning_chars: 42,
            last_markdown: "answer".into(),
            ..Default::default()
        };
        ui.clear();
        assert!(!ui.has_capture);
        assert!(!ui.has_output());
        assert_eq!(ui.reasoning_chars, 0);
        assert!(ui.last_markdown.is_empty());

        ui.error = Some("later".into());
        assert!(!ui.show_retry());
        assert!(!ui.show_error_retry());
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
}
