pub mod ai;
pub mod capture;
pub mod core;
pub mod hotkeys;
pub mod markdown;
pub mod render;
pub mod settings;
pub mod snip;
pub mod stealth;
pub mod tray;
pub mod ui_state;

pub use stealth::{acquire_single_instance, SingleInstanceGuard};

use crate::core::{AppCore, ModelPool, ModelsSyncResult, SyncOrigin, UiEvent, WM_APP_EVENT};
use crate::hotkeys::{set_hotkey_by_key, ShortcutAction};
use crate::render::{PointerState, Renderer, HEADER_H};
use crate::settings::HotkeyConfig;
use crate::tray::{TrayIcon, IDM_HIDE_TRAY, IDM_QUIT, IDM_SHOW_HIDE, IDM_TOGGLE_MODE, WM_APP_TRAY};
use crate::ui_state::{
    filter_model_pool, DropdownKind, FocusTarget, HitId, ScrollState, SettingsFormState, UiState,
    ViewKind, MAX_DROPDOWN_VISIBLE,
};
use std::collections::HashMap;
use std::mem;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_LWIN, VK_MENU,
    VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, GetWindowLongPtrW, GetWindowRect, IsIconic, KillTimer, LoadCursorW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetCursor, SetTimer,
    SetWindowLongPtrW, SetWindowPos, SystemParametersInfoW, TranslateMessage, CS_HREDRAW,
    CS_VREDRAW, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
    HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, IDC_HAND, IDC_IBEAM, MINMAXINFO, MSG,
    SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOZORDER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_HOTKEY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_SETCURSOR, WM_SIZE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_TIMER,
    WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WINDOW_CLASS: PCWSTR = w!("MarkOverlayWindow");
const DEFAULT_W_DIP: f32 = 440.0;
const DEFAULT_H_DIP: f32 = 560.0;
const MIN_W_DIP: f32 = 340.0;
const MIN_H_DIP: f32 = 320.0;

const TIMER_ANIM: usize = 1;
const TIMER_CARET: usize = 2;
const TIMER_FEEDBACK: usize = 3;

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_LBUTTONUP_TRAY: u32 = 0x0202;
const WM_RBUTTONUP_TRAY: u32 = 0x0205;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    Opacity,
    FontScale,
}

fn should_capture_sys_key(view: ViewKind, form: Option<&SettingsFormState>) -> bool {
    view == ViewKind::Settings && form.is_some_and(SettingsFormState::is_hotkey_focused)
}

fn should_ignore_char_modifiers(ctrl: bool, alt: bool) -> bool {
    ctrl && !alt
}

fn is_pressable_button(id: &HitId) -> bool {
    matches!(
        id,
        HitId::ModeToggle
            | HitId::PresetChip
            | HitId::Stop
            | HitId::Retry
            | HitId::HistoryPrev
            | HitId::HistoryNext
            | HitId::FollowUpSend
            | HitId::CopyAll
            | HitId::Clear
            | HitId::SettingsToggle
            | HitId::ActionFull
            | HitId::ActionSnip
            | HitId::ActionClipboard
            | HitId::OpenSettings
            | HitId::CopyError
            | HitId::DismissError
            | HitId::CopyCode(_)
            | HitId::JumpBottom
            | HitId::ToggleKeyMask
            | HitId::SyncModels
            | HitId::HotkeysToggle
            | HitId::ResetHotkeys
            | HitId::CancelSettings
            | HitId::SaveSettings
    )
}

#[allow(clippy::too_many_arguments)]
fn desired_timers(
    visible: bool,
    interactive: bool,
    window_active: bool,
    streaming: bool,
    view: ViewKind,
    settings_text_focused: bool,
    followup_text_focused: bool,
    has_feedback: bool,
) -> (bool, bool, bool) {
    let need_anim = visible && streaming;
    let text_focused = if view == ViewKind::Settings {
        settings_text_focused
    } else {
        followup_text_focused
    };
    let need_caret = visible && interactive && window_active && text_focused;
    let need_feedback = has_feedback;
    (need_anim, need_caret, need_feedback)
}

pub fn validate_external_url(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    let Some((scheme, after_scheme)) = trimmed.split_once("://") else {
        return Err("only http:// and https:// URLs are allowed".into());
    };
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err("only http:// and https:// URLs are allowed".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("URL contains invalid characters".into());
    }
    let authority = after_scheme
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or("");
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(authority);
    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((inside, rest)) = after_open.split_once(']') else {
            return Err("URL missing host".into());
        };
        if inside.is_empty() {
            return Err("URL missing host".into());
        }
        if !rest.is_empty()
            && !rest
                .strip_prefix(':')
                .is_some_and(|p| !p.is_empty() && p.parse::<u16>().is_ok())
        {
            return Err("URL has invalid port".into());
        }
    } else if let Some((host, port)) = host_port.split_once(':') {
        if host.is_empty() {
            return Err("URL missing host".into());
        }
        if port.is_empty() || port.parse::<u16>().is_err() {
            return Err("URL has invalid port".into());
        }
    } else if host_port.is_empty() {
        return Err("URL missing host".into());
    }
    Ok(trimmed)
}

pub fn validate_sync_base_url(base_url: &str, quiet: bool) -> Result<&str, String> {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        return Err(if quiet {
            String::new()
        } else {
            "Enter a Base URL (http:// or https://) before syncing models".into()
        });
    }
    validate_external_url(trimmed).map_err(|err| {
        if quiet {
            String::new()
        } else {
            format!("Invalid Base URL: {err}")
        }
    })
}

pub fn validate_provider_base_url(provider: &str, base_url: &str) -> Result<(), String> {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        if settings::normalize_provider(provider) == "custom" {
            return Err("Base URL is required for Custom provider".into());
        }
        return Ok(());
    }
    validate_external_url(trimmed).map(|_| ())
}

pub fn validate_provider_settings(provider: &str, base_url: &str, model: &str) -> Result<(), String> {
    validate_provider_base_url(provider, base_url)?;
    if settings::normalize_provider(provider) == "custom" && model.trim().is_empty() {
        return Err("Model is required for Custom provider".into());
    }
    Ok(())
}

fn normalize_base_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

fn rect_to_bounds(rc: RECT) -> Option<settings::WindowBounds> {
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    (w > 0 && h > 0).then_some(settings::WindowBounds {
        x: rc.left,
        y: rc.top,
        width: w,
        height: h,
    })
}

unsafe extern "system" fn enum_work_area_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rc: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let mut info = MONITORINFO {
        cbSize: mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmon, &mut info).as_bool() {
        if let Some(b) = rect_to_bounds(info.rcWork) {
            let out = &mut *(data.0 as *mut Vec<settings::WindowBounds>);
            out.push(b);
        }
    }
    BOOL(1)
}

fn collect_work_areas(primary_work: RECT) -> Vec<settings::WindowBounds> {
    let mut areas: Vec<settings::WindowBounds> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_work_area_proc),
            LPARAM(&mut areas as *mut _ as isize),
        );
    }
    if areas.is_empty() {
        if let Some(b) = rect_to_bounds(primary_work) {
            areas.push(b);
        }
    }
    areas
}

fn current_window_bounds(hwnd: HWND) -> Option<settings::WindowBounds> {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut rc = RECT::default();
        GetWindowRect(hwnd, &mut rc).ok()?;
        rect_to_bounds(rc)
    }
}

fn spawn_models_sync_core(
    core: Arc<AppCore>,
    base_url: String,
    provider: String,
    quiet: bool,
    api_key: Option<String>,
    origin: SyncOrigin,
) {
    let rt = core.runtime.clone();
    let my_gen = core.sync_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let norm_url = normalize_base_url(&base_url);
    rt.spawn(async move {
        let valid_url = match validate_sync_base_url(&base_url, quiet) {
            Ok(u) => u.to_string(),
            Err(hint) => {
                if core.sync_gen.load(Ordering::SeqCst) == my_gen {
                    core.post_event(UiEvent::ModelsSynced(ModelsSyncResult {
                        origin,
                        ok: false,
                        provider,
                        base_url: norm_url,
                        models: Vec::new(),
                        model_efforts: HashMap::new(),
                        model_vision: HashMap::new(),
                        hint,
                    }));
                }
                return;
            }
        };
        let key = match api_key.map(crate::core::ZeroizeString::new) {
            Some(k) => k,
            None => crate::core::ZeroizeString::new(
                settings::get_api_key_for_provider(&provider).unwrap_or_default(),
            ),
        };
        let res = ai::fetch_provider_models(&valid_url, key.as_str()).await;
        drop(key);
        if core.sync_gen.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let res_url = normalize_base_url(&valid_url);
        match res {
            Ok(info) => {
                core.post_event(UiEvent::ModelsSynced(ModelsSyncResult {
                    origin,
                    ok: true,
                    provider,
                    base_url: res_url,
                    models: info.models,
                    model_efforts: info.model_efforts,
                    model_vision: info.model_vision,
                    hint: String::new(),
                }));
            }
            Err(err) => {
                let hint = ai::format_models_sync_hint(0, "", false, quiet, Some(&err));
                core.post_event(UiEvent::ModelsSynced(ModelsSyncResult {
                    origin,
                    ok: false,
                    provider,
                    base_url: res_url,
                    models: Vec::new(),
                    model_efforts: HashMap::new(),
                    model_vision: HashMap::new(),
                    hint,
                }));
            }
        }
    });
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    let valid = validate_external_url(url)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(valid)
            .spawn()
            .map_err(|e| format!("open URL failed: {e}"))?;
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = valid;
        Err("external URL opening is only supported on Windows".into())
    }
}

struct WindowApp {
    core: Arc<AppCore>,
    hwnd: HWND,
    dpi: f32,
    renderer: Renderer,
    tray: TrayIcon,
    taskbar_created_msg: u32,
    ui: UiState,
    form: Option<SettingsFormState>,
    scroll: ScrollState,
    hover: Option<HitId>,
    pressed: Option<HitId>,
    tracking_mouse_leave: bool,
    window_active: bool,
    caret_visible: bool,
    anim_timer_on: bool,
    caret_timer_on: bool,
    feedback_timer_on: bool,
    dragging_field: Option<FocusTarget>,
    dragging_slider: Option<SliderKind>,
}

impl WindowApp {
    fn key_down(vk: i32) -> bool {
        unsafe { (GetKeyState(vk) as u16 & 0x8000) != 0 }
    }

    fn client_size(&self) -> (i32, i32) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        ((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1))
    }

    fn px_to_dip(&self, px: i32) -> f32 {
        px as f32 * 96.0 / self.dpi
    }

    fn paint_now(&mut self) {
        let (pw, ph) = self.client_size();
        let settings = self.core.settings.lock().map(|s| s.clone()).unwrap_or_default();
        let (pool_models, pool_vision) = self
            .core
            .model_pool
            .lock()
            .ok()
            .filter(|p| {
                p.provider == settings::normalize_provider(&settings.provider)
                    && p.base_url == normalize_base_url(&settings.base_url)
            })
            .map(|p| (Arc::clone(&p.models), Arc::clone(&p.model_vision)))
            .unwrap_or_default();
        let active_hk = self
            .core
            .active_hotkeys
            .lock()
            .map(|h| h.clone())
            .unwrap_or_else(|_| settings.hotkeys.clone());
        let _ = self.renderer.paint(
            self.hwnd,
            pw,
            ph,
            self.dpi,
            &self.ui,
            &settings,
            &pool_models,
            &pool_vision,
            &active_hk,
            self.form.as_ref(),
            &mut self.scroll,
            PointerState {
                hover: self.hover.as_ref(),
                pressed: self.pressed.as_ref(),
            },
            self.caret_visible,
            self.window_active,
        );
        self.sync_timers();
    }

    fn sync_timers(&mut self) {
        let settings_text_focused = self.form.as_ref().is_some_and(|f| {
            matches!(
                f.focused,
                Some(
                    FocusTarget::ApiKey
                        | FocusTarget::BaseUrl
                        | FocusTarget::Model
                        | FocusTarget::SystemPrompt
                )
            )
        });
        let (need_anim, need_caret, need_fb) = desired_timers(
            stealth::is_window_visible(self.hwnd),
            self.ui.interactive,
            self.window_active,
            self.ui.streaming,
            self.ui.view(),
            settings_text_focused,
            self.ui.show_followup() && self.ui.followup_focused,
            self.ui.has_feedback_active(),
        );
        if need_anim && !self.anim_timer_on {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_ANIM, 33, None);
            }
            self.anim_timer_on = true;
        } else if !need_anim && self.anim_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_ANIM);
            }
            self.anim_timer_on = false;
        }

        if need_caret && !self.caret_timer_on {
            self.caret_visible = true;
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_CARET, 530, None);
            }
            self.caret_timer_on = true;
        } else if !need_caret && self.caret_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_CARET);
            }
            self.caret_timer_on = false;
            self.caret_visible = false;
        }

        if need_fb && !self.feedback_timer_on {
            unsafe {
                let _ = SetTimer(Some(self.hwnd), TIMER_FEEDBACK, 2000, None);
            }
            self.feedback_timer_on = true;
        } else if !need_fb && self.feedback_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FEEDBACK);
            }
            self.feedback_timer_on = false;
        }
    }

    fn set_shortcuts_suspended(&self, active: bool) {
        if active {
            if self.core.shortcuts_suspended.swap(true, Ordering::SeqCst) {
                return;
            }
            hotkeys::unregister_all(self.hwnd);
            self.core.snip_escape_registered.store(false, Ordering::SeqCst);
        } else {
            if !self.core.shortcuts_suspended.swap(false, Ordering::SeqCst) {
                return;
            }
            let hk = self
                .core
                .active_hotkeys
                .lock()
                .map(|h| h.clone())
                .unwrap_or_default();
            let (active_hk, _err) = hotkeys::register_shortcuts_startup(self.hwnd, &hk);
            if let Ok(mut g) = self.core.active_hotkeys.lock() {
                *g = active_hk;
            }
        }
    }

    fn toggle_visibility(&mut self) {
        if stealth::is_window_visible(self.hwnd) {
            self.set_shortcuts_suspended(false);
            let _ = stealth::hide_window(self.hwnd);
            self.sync_timers();
        } else {
            let interactive = self.core.interactive.load(Ordering::SeqCst);
            let _ = stealth::show_window_no_activate(self.hwnd, interactive);
            self.paint_now();
        }
    }

    fn toggle_mode(&mut self) {
        let next = !self.core.interactive.load(Ordering::SeqCst);
        if stealth::apply_mode(self.hwnd, next).is_ok() {
            if next {
                self.window_active = true;
                let _ = stealth::focus_window(self.hwnd);
            } else {
                self.window_active = false;
                self.pressed = None;
                self.set_shortcuts_suspended(false);
                self.ui.header_models_open = false;
                self.ui.followup_focused = false;
                if let Some(f) = self.form.as_mut() {
                    f.focused = None;
                    f.open_dropdown = None;
                }
            }
            self.core.interactive.store(next, Ordering::SeqCst);
            self.ui.interactive = next;
            self.paint_now();
        }
    }

    fn trigger_full_capture(&self) {
        let core = Arc::clone(&self.core);
        std::thread::spawn(move || match capture::capture_full_active_monitor_base64() {
            Ok(b64) => ai::start_stateless_stream(core, Arc::new(b64)),
            Err(err) => core.post_event(UiEvent::Error(err)),
        });
    }

    fn trigger_region_snip(&self) {
        let gen = snip::begin_snip_session();
        let core = Arc::clone(&self.core);
        std::thread::spawn(move || {
            if !snip::is_snip_session_current(gen) {
                return;
            }
            match capture::capture_active_monitor_raw() {
                Ok(pending) => {
                    if !snip::is_snip_session_current(gen) {
                        return;
                    }
                    if let Err(err) = snip::open_snip_overlay(Arc::clone(&core), pending, gen) {
                        core.post_event(UiEvent::Error(err));
                    }
                }
                Err(err) => {
                    if snip::is_snip_session_current(gen) {
                        core.post_event(UiEvent::Error(err));
                    }
                }
            }
        });
    }

    fn trigger_clipboard_analysis(&self) {
        let core = Arc::clone(&self.core);
        std::thread::spawn(move || match stealth::read_text_from_clipboard() {
            Ok(t) if !t.trim().is_empty() => ai::start_text_stream(core, t),
            Ok(_) => {
                core.post_event(UiEvent::ShowIfHidden);
                core.post_event(UiEvent::Error(
                    "Clipboard has no text — copy some text, then press Analyze Clipboard again."
                        .into(),
                ));
            }
            Err(e) => {
                core.post_event(UiEvent::ShowIfHidden);
                core.post_event(UiEvent::Error(format!(
                    "Clipboard has no readable text ({e})."
                )));
            }
        });
    }

    fn cycle_preset(&mut self) {
        self.ui.header_models_open = false;
        let mut next = self.core.settings.lock().map(|s| s.clone()).unwrap_or_default();
        next.active_preset = settings::next_preset_index(next.active_preset, next.preset_count());
        match settings::save_settings_disk(&next) {
            Ok(saved) => {
                if let Ok(mut g) = self.core.settings.lock() {
                    *g = saved;
                }
            }
            Err(err) => {
                self.ui.error = Some(err);
            }
        }
        self.paint_now();
    }

    fn retry_last_request(&self) {
        let core = Arc::clone(&self.core);
        std::thread::spawn(move || ai::start_retry_stream(core));
    }

    fn submit_followup(&mut self) {
        if self.ui.streaming || self.ui.followup.text.trim().is_empty() {
            return;
        }
        let Some((capture, prev_answer)) = resolve_followup_input(
            &self.core,
            self.ui.view(),
            &self.ui.last_markdown,
            self.ui.current_capture_id,
        ) else {
            return;
        };
        let prompt = std::mem::take(&mut self.ui.followup.text);
        self.ui.followup.caret = 0;
        self.ui.followup.sel_anchor = None;
        self.ui.followup_focused = false;
        let core = Arc::clone(&self.core);
        std::thread::spawn(move || ai::start_followup_stream(core, capture, prev_answer, prompt));
        self.paint_now();
    }

    fn sync_history_ui(&mut self) {
        if let Ok(h) = self.core.history.lock() {
            self.ui.history_len = h.len();
            self.ui.history_index = h.cursor();
        }
    }

    fn commit_current_to_history(&mut self) {
        let Some(doc) = self.ui.doc.as_ref().filter(|d| !d.blocks.is_empty()) else {
            return;
        };
        if self.ui.last_markdown.trim().is_empty() {
            return;
        }
        let model = self.ui.streaming_model.clone();
        let label = self.ui.streaming_label.clone();
        let entry = crate::core::HistoryEntry {
            markdown: Arc::new(self.ui.last_markdown.clone()),
            doc: Arc::clone(doc),
            model: model.clone(),
            label: label.clone(),
            capture_id: self.ui.current_capture_id,
        };
        if let Ok(mut h) = self.core.history.lock() {
            h.push(entry);
            self.ui.history_len = h.len();
            self.ui.history_index = h.cursor();
        }
        self.ui.history_meta = Some((model, label));
    }

    fn navigate_history(&mut self, delta: isize) {
        let snapshot = self.core.history.lock().ok().and_then(|mut h| {
            let entry = if delta < 0 {
                h.step_prev()
            } else {
                h.step_next()
            }?;
            Some((
                entry.markdown.as_str().to_string(),
                Arc::clone(&entry.doc),
                entry.model.clone(),
                entry.label.clone(),
                entry.capture_id,
                h.len(),
                h.cursor(),
            ))
        });
        if let Some((md, doc, model, label, capture_id, len, idx)) = snapshot {
            crate::core::zeroize_string(&mut self.ui.last_markdown);
            self.ui.last_markdown = md;
            self.ui.doc = Some(doc);
            self.ui.history_meta = Some((model, label));
            self.ui.current_capture_id = capture_id;
            self.ui.history_len = len;
            self.ui.history_index = idx;
            self.ui.error = None;
            self.ui.code_copy_feedback.clear();
            self.scroll.reset();
            self.paint_now();
        }
    }

    fn restore_current_history_if_empty(&mut self) {
        if self.ui.has_output() {
            return;
        }
        let snapshot = self.core.history.lock().ok().and_then(|h| {
            let entry = h.current()?;
            Some((
                entry.markdown.as_str().to_string(),
                Arc::clone(&entry.doc),
                entry.model.clone(),
                entry.label.clone(),
                entry.capture_id,
                h.len(),
                h.cursor(),
            ))
        });
        if let Some((md, doc, model, label, capture_id, len, idx)) = snapshot {
            self.ui.last_markdown = md;
            self.ui.doc = Some(doc);
            self.ui.history_meta = Some((model, label));
            self.ui.current_capture_id = capture_id;
            self.ui.history_len = len;
            self.ui.history_index = idx;
        }
    }

    fn form_api_key_arg(f: &SettingsFormState) -> Option<String> {
        if f.key_read_error.is_some() && !f.api_key_dirty {
            None
        } else {
            Some(f.api_key.text.trim().to_string())
        }
    }

    fn sync_form_models(&mut self, quiet: bool) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        f.syncing_models = true;
        f.sync_pending_on_blur = false;
        let url = f.base_url.text.clone();
        let prov = f.provider.clone();
        let key = Self::form_api_key_arg(f);
        spawn_models_sync_core(Arc::clone(&self.core), url, prov, quiet, key, SyncOrigin::Form);
    }

    fn refresh_form_efforts(&mut self, reconcile_for_switch: bool, quiet: bool) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let pref = if reconcile_for_switch {
            settings::reconcile_effort_for_model(
                &f.model.text,
                &f.selected_effort,
                &f.synced_efforts,
            )
        } else {
            f.selected_effort.clone()
        };
        let resolved = settings::resolve_effort_options(
            &f.provider,
            &f.model.text,
            &pref,
            &f.synced_efforts,
        );
        f.effort_options = resolved.options;
        f.selected_effort = resolved.selected;
        if f.synced_pool_valid {
            f.effort_hint = ai::format_models_sync_hint(
                f.synced_models.len(),
                &f.model.text,
                resolved.from_api,
                quiet,
                None,
            );
        }
    }

    fn copy_last_answer(&mut self) {
        if self.ui.last_markdown.trim().is_empty() {
            return;
        }
        let ok = stealth::copy_text_to_clipboard(&self.ui.last_markdown).is_ok();
        self.ui.copy_all_feedback = Some((ok, Instant::now()));
        self.paint_now();
    }

    fn switch_active_model(&mut self, new_model: String) {
        self.ui.header_models_open = false;
        let cur = self.core.settings.lock().map(|s| s.clone()).unwrap_or_default();
        let efforts = self
            .core
            .model_pool
            .lock()
            .ok()
            .filter(|p| {
                p.provider == settings::normalize_provider(&cur.provider)
                    && p.base_url == normalize_base_url(&cur.base_url)
            })
            .map(|p| Arc::clone(&p.model_efforts))
            .unwrap_or_default();
        let mut next = cur.clone();
        next.model = new_model.clone();
        next.reasoning_effort =
            settings::reconcile_effort_for_model(&new_model, &cur.reasoning_effort, &efforts);
        settings::record_provider_profile(
            &mut next.provider_profiles,
            &next.provider,
            &next.model,
            &next.reasoning_effort,
        );
        match settings::save_settings_disk(&next) {
            Ok(saved) => {
                if let Ok(mut g) = self.core.settings.lock() {
                    *g = saved;
                }
            }
            Err(err) => {
                self.ui.error = Some(err);
            }
        }
        self.paint_now();
    }

    fn open_settings(&mut self) {
        self.ui.header_models_open = false;
        self.ui.followup_focused = false;
        let s = self.core.settings.lock().map(|s| s.clone()).unwrap_or_default();
        let active_hk = self
            .core
            .active_hotkeys
            .lock()
            .map(|h| h.clone())
            .unwrap_or_else(|_| s.hotkeys.clone());
        let provider = settings::normalize_provider(&s.provider);
        self.core.sync_gen.fetch_add(1, Ordering::SeqCst);
        let (api_key, key_err) = match settings::get_api_key_for_provider(&provider) {
            Ok(k) => (k, None),
            Err(e) => (String::new(), Some(e)),
        };
        let mut form = SettingsFormState::from_settings(&s, &active_hk, api_key, key_err.clone());
        form.focused = Some(if self.ui.has_api_key {
            FocusTarget::Provider
        } else {
            FocusTarget::ApiKey
        });
        if key_err.is_some() {
            self.ui.key_read_failed_provider = Some(provider.clone());
        } else {
            self.ui.key_read_failed_provider = None;
        }
        let norm_url = normalize_base_url(&s.base_url);
        let cached = self
            .core
            .model_pool
            .lock()
            .ok()
            .filter(|p| p.provider == provider && p.base_url == norm_url && !p.models.is_empty())
            .map(|p| p.clone());
        if let Some(pool) = cached {
            form.synced_models = pool.models.to_vec();
            form.synced_efforts = (*pool.model_efforts).clone();
            form.synced_vision = (*pool.model_vision).clone();
            form.synced_pool_valid = true;
            let eff = settings::resolve_effort_options(
                &provider,
                &form.model.text,
                &form.selected_effort,
                &form.synced_efforts,
            );
            form.effort_options = eff.options;
            form.selected_effort = eff.selected;
            form.effort_hint = ai::format_models_sync_hint(
                form.synced_models.len(),
                &form.model.text,
                eff.from_api,
                true,
                None,
            );
        }
        if !s.base_url.trim().is_empty() {
            form.syncing_models = true;
            let key_arg = Self::form_api_key_arg(&form);
            spawn_models_sync_core(
                Arc::clone(&self.core),
                s.base_url.clone(),
                provider,
                true,
                key_arg,
                SyncOrigin::Form,
            );
        }
        self.form = Some(form);
        self.ui.show_settings = true;
        self.scroll.reset();
        self.paint_now();
    }

    fn close_settings(&mut self) {
        self.set_shortcuts_suspended(false);
        self.ui.show_settings = false;
        self.ui.key_read_failed_provider = None;
        self.form = None;
        self.scroll.reset();
        self.paint_now();
    }

    fn select_provider(&mut self, provider_id: &str) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let next_provider = settings::normalize_provider(provider_id);
        if f.provider == next_provider {
            self.paint_now();
            return;
        }
        settings::record_provider_profile(
            &mut f.draft_profiles,
            &f.provider,
            &f.model.text,
            &f.selected_effort,
        );
        if f.provider == "custom" && !f.base_url.text.trim().is_empty() {
            f.draft_custom_url = f.base_url.text.clone();
        }
        let switched = settings::plan_provider_switch_with_profiles(
            &next_provider,
            &f.base_url.text,
            &f.model.text,
            &f.draft_profiles,
        );
        let plan = switched.plan;
        self.core.sync_gen.fetch_add(1, Ordering::SeqCst);
        let (api_key, key_err) = match settings::get_api_key_for_provider(&plan.provider) {
            Ok(k) => (k, None),
            Err(e) => (String::new(), Some(e)),
        };
        f.provider = plan.provider.clone();
        crate::core::zeroize_string(&mut f.api_key.text);
        f.api_key.set_text(api_key);
        f.api_key_dirty = false;
        f.key_read_error = key_err.clone();
        self.ui.key_read_failed_provider = key_err.map(|_| plan.provider.clone());
        let mut eff_url = plan.effective_url;
        let mut should_sync = plan.should_sync;
        if plan.provider == "custom"
            && plan.base_url.as_deref() == Some("")
            && !f.draft_custom_url.trim().is_empty()
        {
            f.base_url.set_text(f.draft_custom_url.clone());
            eff_url = f.draft_custom_url.trim().to_string();
            should_sync = false;
        } else if let Some(url) = plan.base_url {
            f.base_url.set_text(url);
        }
        if let Some(model) = plan.model {
            f.model.set_text(model);
        }
        f.model_dirty = false;
        f.model_filter_active = false;
        f.sync_pending_on_blur = false;
        f.synced_pool_valid = false;
        f.dropdown_scroll = 0;
        f.synced_models.clear();
        f.synced_efforts.clear();
        f.synced_vision.clear();
        f.effort_hint.clear();
        f.syncing_models = should_sync;
        let eff = settings::resolve_effort_options(
            &plan.provider,
            &plan.effective_model,
            &switched.reasoning_effort,
            &HashMap::new(),
        );
        f.effort_options = eff.options;
        f.selected_effort = eff.selected;
        let key_arg = Self::form_api_key_arg(f);
        let prov = plan.provider;
        if should_sync {
            spawn_models_sync_core(
                Arc::clone(&self.core),
                eff_url,
                prov,
                true,
                key_arg,
                SyncOrigin::Form,
            );
        }
        self.paint_now();
    }

    fn save_settings(&mut self) {
        let (mut next, api_key_opt, synced_ok, form_models, form_efforts, form_vision, form_url) = {
            let Some(f) = self.form.as_ref() else {
                return;
            };
            (
                f.to_settings(),
                f.api_key_dirty
                    .then(|| crate::core::ZeroizeString::new(f.api_key.text.clone())),
                f.synced_pool_valid,
                f.synced_models.clone(),
                f.synced_efforts.clone(),
                f.synced_vision.clone(),
                f.base_url.text.clone(),
            )
        };

        if let Err(err) = validate_provider_settings(&next.provider, &next.base_url, &next.model) {
            if let Some(f) = self.form.as_mut() {
                f.status_error = Some(err);
            }
            self.set_shortcuts_suspended(false);
            self.paint_now();
            return;
        }
        if let Err(err) = hotkeys::validate_hotkeys(&next.hotkeys) {
            if let Some(f) = self.form.as_mut() {
                f.status_error = Some(err);
                f.hotkeys_open = true;
            }
            self.set_shortcuts_suspended(false);
            self.paint_now();
            return;
        }

        let old = self.core.settings.lock().map(|s| s.clone()).unwrap_or_default();
        next.window = current_window_bounds(self.hwnd).or(old.window);
        next.provider_profiles = old.provider_profiles.clone();
        let (_, def_model) = settings::provider_defaults(&settings::normalize_provider(&next.provider));
        let eff_model = if next.model.trim().is_empty() {
            def_model
        } else {
            next.model.trim()
        };
        settings::record_provider_profile(
            &mut next.provider_profiles,
            &next.provider,
            eff_model,
            &next.reasoning_effort,
        );
        let old_active = self
            .core
            .active_hotkeys
            .lock()
            .map(|h| h.clone())
            .unwrap_or_else(|_| old.hotkeys.clone());
        let hotkeys_changed = next.hotkeys != old_active;

        if hotkeys_changed {
            if let Err(err) = hotkeys::register_shortcuts(self.hwnd, &next.hotkeys) {
                let (restored, _) = hotkeys::register_shortcuts_startup(self.hwnd, &old_active);
                if let Ok(mut g) = self.core.active_hotkeys.lock() {
                    *g = restored;
                }
                self.core.shortcuts_suspended.store(false, Ordering::SeqCst);
                if let Some(f) = self.form.as_mut() {
                    f.status_error = Some(err);
                    f.hotkeys_open = true;
                }
                self.paint_now();
                return;
            }
            if let Ok(mut g) = self.core.active_hotkeys.lock() {
                *g = next.hotkeys.clone();
            }
            self.core.shortcuts_suspended.store(false, Ordering::SeqCst);
        } else if self.core.shortcuts_suspended.load(Ordering::SeqCst) {
            self.set_shortcuts_suspended(false);
        }

        let saved = match settings::save_settings_disk(&next) {
            Ok(s) => s,
            Err(err) => {
                if hotkeys_changed {
                    let (restored, _) = hotkeys::register_shortcuts_startup(self.hwnd, &old_active);
                    if let Ok(mut g) = self.core.active_hotkeys.lock() {
                        *g = restored;
                    }
                }
                if let Some(f) = self.form.as_mut() {
                    f.status_error = Some(err);
                }
                self.paint_now();
                return;
            }
        };

        let read_failed = self
            .ui
            .key_read_failed_provider
            .as_deref()
            .is_some_and(|p| p == saved.provider);
        let key_action = settings::plan_api_key_update(
            api_key_opt.as_ref().map(crate::core::ZeroizeString::as_str),
            read_failed,
        );
        let kr_res = match key_action {
            settings::ApiKeyAction::Keep => Ok(()),
            settings::ApiKeyAction::Set(k) => settings::save_api_key_for_provider(&saved.provider, k),
            settings::ApiKeyAction::Delete => settings::save_api_key_for_provider(&saved.provider, ""),
        };
        if let Err(err) = kr_res {
            let _ = settings::save_settings_disk(&old);
            if hotkeys_changed {
                let (restored, _) = hotkeys::register_shortcuts_startup(self.hwnd, &old_active);
                if let Ok(mut g) = self.core.active_hotkeys.lock() {
                    *g = restored;
                }
            }
            if let Some(f) = self.form.as_mut() {
                f.status_error = Some(err);
            }
            self.paint_now();
            return;
        }

        let has_key = match key_action {
            settings::ApiKeyAction::Set(_) => true,
            settings::ApiKeyAction::Delete => false,
            settings::ApiKeyAction::Keep => match settings::get_api_key_for_provider(&saved.provider) {
                Ok(k) => !k.trim().is_empty(),
                Err(_) => saved.provider == old.provider && self.core.has_api_key.load(Ordering::SeqCst),
            },
        };
        self.core.has_api_key.store(has_key, Ordering::SeqCst);
        self.ui.has_api_key = has_key;

        let deleted_key = matches!(key_action, settings::ApiKeyAction::Delete);
        let saved_provider = saved.provider.clone();
        let saved_url = saved.base_url.clone();
        let saved_norm_url = normalize_base_url(&saved_url);
        if synced_ok
            && !form_models.is_empty()
            && normalize_base_url(&form_url) == saved_norm_url
            && !deleted_key
        {
            if let Ok(mut pool) = self.core.model_pool.lock() {
                *pool = ModelPool {
                    provider: saved_provider.clone(),
                    base_url: saved_norm_url,
                    models: Arc::from(form_models),
                    model_efforts: Arc::new(form_efforts),
                    model_vision: Arc::new(form_vision),
                };
            }
        } else {
            if let Ok(mut pool) = self.core.model_pool.lock() {
                *pool = ModelPool::default();
            }
            if !saved_url.trim().is_empty() {
                spawn_models_sync_core(
                    Arc::clone(&self.core),
                    saved_url,
                    settings::normalize_provider(&saved_provider),
                    true,
                    None,
                    SyncOrigin::Active,
                );
            }
        }

        if let Ok(mut g) = self.core.settings.lock() {
            *g = saved;
        }
        self.ui.show_settings = false;
        self.ui.header_models_open = false;
        self.ui.error = None;
        self.ui.key_read_failed_provider = None;
        self.form = None;
        self.scroll.reset();
        self.paint_now();
    }

    fn drain_core_events(&mut self) {
        let mut need_paint = false;
        for ev in self.core.drain_events() {
            match ev {
                UiEvent::ShowIfHidden => {
                    if !stealth::is_window_visible(self.hwnd) {
                        let interactive = self.core.interactive.load(Ordering::SeqCst);
                        let _ = stealth::show_window_no_activate(self.hwnd, interactive);
                        need_paint = true;
                    }
                }
                UiEvent::StreamStarted {
                    model,
                    label,
                    capture_id,
                } => {
                    self.set_shortcuts_suspended(false);
                    self.ui.show_settings = false;
                    self.ui.header_models_open = false;
                    self.ui.followup_focused = false;
                    self.form = None;
                    self.ui.streaming = true;
                    self.ui.has_retry = self.core.has_last_request();
                    self.ui.current_capture_id = capture_id;
                    self.ui.retry_capture_id = self.core.last_request_capture_id();
                    self.ui.reasoning_chars = 0;
                    self.ui.error = None;
                    crate::core::zeroize_string(&mut self.ui.last_markdown);
                    self.ui.doc = None;
                    self.ui.streaming_model = model;
                    self.ui.streaming_label = label.to_string();
                    self.ui.history_meta = None;
                    self.ui.loading_started_at = Some(Instant::now());
                    self.ui.error_copy_feedback = None;
                    self.ui.code_copy_feedback.clear();
                    self.scroll.reset();
                    need_paint = true;
                }
                UiEvent::StreamReasoning(n) => {
                    self.ui.reasoning_chars = n;
                    need_paint = true;
                }
                UiEvent::StreamDoc { full_md, doc } => {
                    crate::core::zeroize_string(&mut self.ui.last_markdown);
                    self.ui.last_markdown = full_md;
                    self.ui.doc = Some(doc);
                    need_paint = true;
                }
                UiEvent::StreamFinished => {
                    self.ui.streaming = false;
                    self.ui.loading_started_at = None;
                    self.commit_current_to_history();
                    need_paint = true;
                }
                UiEvent::StreamCleared => {
                    self.ui.clear();
                    self.scroll.reset();
                    need_paint = true;
                }
                UiEvent::Error(err) => {
                    self.ui.streaming = false;
                    self.ui.loading_started_at = None;
                    self.ui.error = Some(err);
                    self.ui.has_retry = self.core.has_last_request();
                    self.ui.retry_capture_id = self.core.last_request_capture_id();
                    self.sync_history_ui();
                    need_paint = true;
                }
                UiEvent::ModelsSynced(res) => {
                    let active_matches = self.core.settings.lock().ok().is_some_and(|s| {
                        settings::normalize_provider(&s.provider) == res.provider
                            && normalize_base_url(&s.base_url) == res.base_url
                    });
                    match res.origin {
                        SyncOrigin::Active => {
                            self.ui.header_models_syncing = false;
                            if active_matches {
                                if let Ok(mut pool) = self.core.model_pool.lock() {
                                    if res.ok {
                                        *pool = ModelPool {
                                            provider: res.provider.clone(),
                                            base_url: res.base_url.clone(),
                                            models: Arc::from(res.models.as_slice()),
                                            model_efforts: Arc::new(res.model_efforts.clone()),
                                            model_vision: Arc::new(res.model_vision.clone()),
                                        };
                                    } else {
                                        *pool = ModelPool::default();
                                    }
                                }
                            }
                            if self.ui.header_models_open || self.ui.view() != ViewKind::Settings {
                                need_paint = true;
                            }
                        }
                        SyncOrigin::Form => {
                            if res.ok
                                && active_matches
                                && self.form.as_ref().is_none_or(|f| !f.api_key_dirty)
                            {
                                if let Ok(mut pool) = self.core.model_pool.lock() {
                                    *pool = ModelPool {
                                        provider: res.provider.clone(),
                                        base_url: res.base_url.clone(),
                                        models: Arc::from(res.models.as_slice()),
                                        model_efforts: Arc::new(res.model_efforts.clone()),
                                        model_vision: Arc::new(res.model_vision.clone()),
                                    };
                                }
                            }
                            if let Some(f) = self.form.as_mut() {
                                if f.provider == res.provider
                                    && normalize_base_url(&f.base_url.text) == res.base_url
                                {
                                    f.syncing_models = false;
                                    if res.ok {
                                        f.synced_pool_valid = true;
                                        f.synced_models = res.models;
                                        f.synced_efforts = res.model_efforts;
                                        f.synced_vision = res.model_vision;
                                        let switched = if let Some(picked) =
                                            settings::pick_model_from_pool(
                                                &f.model.text,
                                                &f.synced_models,
                                                &f.synced_vision,
                                                f.model_dirty,
                                            )
                                        {
                                            f.model.set_text(picked);
                                            true
                                        } else {
                                            false
                                        };
                                        let pref = if switched {
                                            settings::reconcile_effort_for_model(
                                                &f.model.text,
                                                &f.selected_effort,
                                                &f.synced_efforts,
                                            )
                                        } else {
                                            f.selected_effort.clone()
                                        };
                                        let eff = settings::resolve_effort_options(
                                            &f.provider,
                                            &f.model.text,
                                            &pref,
                                            &f.synced_efforts,
                                        );
                                        f.effort_options = eff.options;
                                        f.selected_effort = eff.selected;
                                        f.effort_hint = ai::format_models_sync_hint(
                                            f.synced_models.len(),
                                            &f.model.text,
                                            eff.from_api,
                                            true,
                                            None,
                                        );
                                        f.dropdown_scroll = f.dropdown_scroll.min(
                                            f.synced_models
                                                .len()
                                                .saturating_sub(MAX_DROPDOWN_VISIBLE),
                                        );
                                    } else {
                                        f.synced_pool_valid = false;
                                        f.synced_models.clear();
                                        f.synced_efforts.clear();
                                        f.synced_vision.clear();
                                        if f.open_dropdown == Some(DropdownKind::SyncedModels) {
                                            f.open_dropdown = None;
                                        }
                                        let eff = settings::resolve_effort_options(
                                            &f.provider,
                                            &f.model.text,
                                            &f.selected_effort,
                                            &HashMap::new(),
                                        );
                                        f.effort_options = eff.options;
                                        f.selected_effort = eff.selected;
                                        f.effort_hint = res.hint;
                                    }
                                    need_paint = true;
                                }
                            }
                        }
                    }
                }
                UiEvent::SnipEscape(register) => {
                    if register {
                        if hotkeys::register_snip_escape(self.hwnd) {
                            self.core.snip_escape_registered.store(true, Ordering::SeqCst);
                        }
                    } else if self.core.snip_escape_registered.swap(false, Ordering::SeqCst) {
                        hotkeys::unregister_snip_escape(self.hwnd);
                    }
                }
            }
        }
        if need_paint {
            self.paint_now();
        }
    }

    fn handle_hotkey(&mut self, id: i32) {
        if id == hotkeys::SNIP_ESCAPE_ID {
            snip::cancel_active_snip();
            return;
        }
        let Some(action) = ShortcutAction::from_id(id) else {
            return;
        };
        match action {
            ShortcutAction::FullCapture => self.trigger_full_capture(),
            ShortcutAction::RegionSnip => self.trigger_region_snip(),
            ShortcutAction::ToggleVisibility => self.toggle_visibility(),
            ShortcutAction::ToggleMode => self.toggle_mode(),
            ShortcutAction::ScrollUp => {
                self.scroll.scroll_by(-160.0);
                self.paint_now();
            }
            ShortcutAction::ScrollDown => {
                self.scroll.scroll_by(160.0);
                self.paint_now();
            }
            ShortcutAction::CancelClear => {
                snip::cancel_active_snip();
                ai::cancel_active_stream(&self.core, true);
            }
            ShortcutAction::ToggleTray => {
                let next = !self.tray.is_visible();
                let _ = self.tray.set_visible(next);
                self.core
                    .tray_visible
                    .store(self.tray.is_visible(), Ordering::SeqCst);
            }
            ShortcutAction::CopyAll => self.copy_last_answer(),
            ShortcutAction::AnalyzeClipboard => self.trigger_clipboard_analysis(),
        }
    }

    fn handle_tray_cmd(&mut self, cmd: usize) {
        match cmd {
            IDM_SHOW_HIDE => self.toggle_visibility(),
            IDM_TOGGLE_MODE => self.toggle_mode(),
            IDM_HIDE_TRAY => {
                self.tray.hide();
                self.core
                    .tray_visible
                    .store(self.tray.is_visible(), Ordering::SeqCst);
            }
            IDM_QUIT => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            _ => {}
        }
    }

    fn hit_at(&self, dx: f32, dy: f32) -> Option<HitId> {
        self.renderer
            .last_frame
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(dx, dy))
            .map(|h| h.id.clone())
    }

    fn dropdown_item_count(f: &SettingsFormState, kind: DropdownKind) -> usize {
        match kind {
            DropdownKind::Provider => settings::PROVIDERS.len(),
            DropdownKind::Effort => f.effort_options.len(),
            DropdownKind::SyncedModels => {
                filter_model_pool(&f.synced_models, &f.model.text, f.model_filter_active).len()
            }
            DropdownKind::Preset => f.presets.len() + 1,
        }
    }

    fn dropdown_orig_idx_at(f: &SettingsFormState, kind: DropdownKind, vis_idx: usize) -> Option<usize> {
        match kind {
            DropdownKind::Provider => (vis_idx < settings::PROVIDERS.len()).then_some(vis_idx),
            DropdownKind::Effort => (vis_idx < f.effort_options.len()).then_some(vis_idx),
            DropdownKind::SyncedModels => {
                filter_model_pool(&f.synced_models, &f.model.text, f.model_filter_active)
                    .get(vis_idx)
                    .map(|(orig_i, _, _)| *orig_i)
            }
            DropdownKind::Preset => (vis_idx <= f.presets.len()).then_some(vis_idx),
        }
    }

    fn dropdown_selected_vis_idx(f: &SettingsFormState, kind: DropdownKind) -> usize {
        match kind {
            DropdownKind::Provider => settings::PROVIDERS
                .iter()
                .position(|p| p.id == f.provider)
                .unwrap_or(0),
            DropdownKind::Effort => f
                .effort_options
                .iter()
                .position(|o| o.value == f.selected_effort)
                .unwrap_or(0),
            DropdownKind::SyncedModels => {
                filter_model_pool(&f.synced_models, &f.model.text, f.model_filter_active)
                    .iter()
                    .position(|(_, _, sel)| *sel)
                    .unwrap_or(0)
            }
            DropdownKind::Preset => f.active_preset.map_or(0, |i| i + 1),
        }
    }

    fn open_settings_dropdown(f: &mut SettingsFormState, kind: DropdownKind) {
        let sel = Self::dropdown_selected_vis_idx(f, kind);
        let count = Self::dropdown_item_count(f, kind);
        let max_scroll = count.saturating_sub(MAX_DROPDOWN_VISIBLE);
        f.dropdown_highlight = sel.min(count.saturating_sub(1));
        f.dropdown_scroll = sel.saturating_sub(3).min(max_scroll);
        f.open_dropdown = Some(kind);
    }

    fn commit_dropdown_option(&mut self, kind: DropdownKind, idx: usize) {
        let mut switch_prov: Option<String> = None;
        let mut picked_model = false;
        if let Some(f) = self.form.as_mut() {
            f.open_dropdown = None;
            match kind {
                DropdownKind::Provider => {
                    if let Some(p) = settings::PROVIDERS.get(idx) {
                        switch_prov = Some(p.id.to_string());
                    }
                }
                DropdownKind::Effort => {
                    if let Some(o) = f.effort_options.get(idx) {
                        f.selected_effort = o.value.clone();
                    }
                }
                DropdownKind::SyncedModels => {
                    if let Some(m) = f.synced_models.get(idx) {
                        f.model.set_text(m.clone());
                        f.model_dirty = true;
                        f.model_filter_active = false;
                        picked_model = true;
                    }
                }
                DropdownKind::Preset => f.select_preset(idx.checked_sub(1)),
            }
        }
        if let Some(p) = switch_prov {
            self.select_provider(&p);
        } else {
            if picked_model {
                self.refresh_form_efforts(true, true);
            }
            self.paint_now();
        }
    }

    fn scroll_focused_setting_into_view(&mut self) {
        let Some(f) = self.form.as_ref() else {
            return;
        };
        let Some(target) = f.focused else {
            return;
        };
        let hit_id = match target {
            FocusTarget::Provider => HitId::ProviderDropdown,
            FocusTarget::ApiKey => HitId::ApiKeyInput,
            FocusTarget::BaseUrl => HitId::BaseUrlInput,
            FocusTarget::Model => HitId::ModelInput,
            FocusTarget::Effort => HitId::EffortDropdown,
            FocusTarget::Preset => HitId::PresetDropdown,
            FocusTarget::SystemPrompt => HitId::SystemPromptInput,
            FocusTarget::OpacitySlider => HitId::OpacitySlider,
            FocusTarget::FontScaleSlider => HitId::FontScaleSlider,
            FocusTarget::HotkeysToggle => HitId::HotkeysToggle,
            FocusTarget::Hotkey(i) => HitId::HotkeyInput(i),
            FocusTarget::CancelBtn | FocusTarget::SaveBtn | FocusTarget::FollowUp => return,
        };
        let vp = self.renderer.last_frame.output_vp;
        if let Some(r) = self
            .renderer
            .last_frame
            .hits
            .iter()
            .rev()
            .find(|h| h.id == hit_id)
            .map(|h| h.rect)
        {
            if r.y <= vp.y + 4.0 {
                self.scroll.scroll_by(-48.0);
            } else if r.bottom() >= vp.bottom() - 4.0 {
                self.scroll.scroll_by(48.0);
            }
        } else {
            let order = f.tab_order();
            let pos = order.iter().position(|t| *t == target).unwrap_or(0) as f32;
            let frac = pos / (order.len().saturating_sub(1).max(1) as f32);
            self.scroll.offset_y = (frac * self.scroll.max_offset()).clamp(0.0, self.scroll.max_offset());
            self.scroll.pinned = (self.scroll.max_offset() - self.scroll.offset_y) <= 40.0;
        }
    }

    fn activate_button(&mut self, id: HitId) {
        let prev_focus = self.form.as_ref().and_then(|f| f.focused);
        let prev_hk_focus = self.form.as_ref().is_some_and(SettingsFormState::is_hotkey_focused);

        match id.clone() {
            HitId::ModeToggle => self.toggle_mode(),
            HitId::PresetChip => self.cycle_preset(),
            HitId::Stop => {
                ai::cancel_active_stream(&self.core, false);
                self.ui.streaming = false;
                self.ui.loading_started_at = None;
                if self.ui.has_output() {
                    self.commit_current_to_history();
                } else {
                    self.restore_current_history_if_empty();
                }
                self.paint_now();
            }
            HitId::Retry => self.retry_last_request(),
            HitId::HistoryPrev => self.navigate_history(-1),
            HitId::HistoryNext => self.navigate_history(1),
            HitId::FollowUpSend => self.submit_followup(),
            HitId::CopyAll => self.copy_last_answer(),
            HitId::Clear => {
                ai::cancel_active_stream(&self.core, true);
            }
            HitId::SettingsToggle => {
                if self.ui.view() == ViewKind::Settings {
                    self.close_settings();
                } else {
                    self.open_settings();
                }
            }
            HitId::OpenSettings => self.open_settings(),
            HitId::CopyError => {
                if let Some(err) = self.ui.error.as_deref() {
                    let ok = stealth::copy_text_to_clipboard(err).is_ok();
                    self.ui.error_copy_feedback = Some((ok, Instant::now()));
                    self.paint_now();
                }
            }
            HitId::DismissError => {
                self.ui.error = None;
                self.ui.error_copy_feedback = None;
                self.restore_current_history_if_empty();
                self.paint_now();
            }
            HitId::ActionFull => self.trigger_full_capture(),
            HitId::ActionSnip => self.trigger_region_snip(),
            HitId::ActionClipboard => self.trigger_clipboard_analysis(),
            HitId::CopyCode(idx) => {
                let raw = self.ui.doc.as_ref().and_then(|d| find_code_raw(&d.blocks, idx));
                if let Some(code) = raw {
                    let ok = stealth::copy_text_to_clipboard(&code).is_ok();
                    self.ui.code_copy_feedback.insert(idx, (ok, Instant::now()));
                    self.paint_now();
                }
            }
            HitId::JumpBottom => {
                self.scroll.jump_to_bottom();
                self.paint_now();
            }
            HitId::ToggleKeyMask => {
                if let Some(f) = self.form.as_mut() {
                    f.api_key.masked = !f.api_key.masked;
                }
                self.paint_now();
            }
            HitId::SyncModels => {
                self.sync_form_models(false);
                self.paint_now();
            }
            HitId::HotkeysToggle => {
                if let Some(f) = self.form.as_mut() {
                    f.hotkeys_open = !f.hotkeys_open;
                    f.focused = Some(FocusTarget::HotkeysToggle);
                }
                self.paint_now();
            }
            HitId::ResetHotkeys => {
                if let Some(f) = self.form.as_mut() {
                    f.hotkeys = HotkeyConfig::default();
                }
                self.paint_now();
            }
            HitId::CancelSettings => self.close_settings(),
            HitId::SaveSettings => self.save_settings(),
            _ => return,
        }

        let now_hk_focus = self.form.as_ref().is_some_and(SettingsFormState::is_hotkey_focused);
        if prev_hk_focus && !now_hk_focus {
            self.set_shortcuts_suspended(false);
        }

        let now_focus = self.form.as_ref().and_then(|f| f.focused);
        if matches!(prev_focus, Some(FocusTarget::ApiKey | FocusTarget::BaseUrl))
            && now_focus != prev_focus
            && !matches!(
                id,
                HitId::CancelSettings | HitId::SaveSettings | HitId::SyncModels | HitId::ToggleKeyMask
            )
            && self
                .form
                .as_ref()
                .is_some_and(|f| f.sync_pending_on_blur && !f.base_url.text.trim().is_empty())
        {
            self.sync_form_models(true);
            self.paint_now();
        }
    }

    fn handle_left_down(&mut self, dx: f32, dy: f32) {
        let clicked_hit = self.hit_at(dx, dy);
        let mut unfocused_followup = false;
        if self.ui.followup_focused && clicked_hit.as_ref() != Some(&HitId::FollowUpInput) {
            self.ui.followup_focused = false;
            unfocused_followup = true;
        }
        let mut closed_header_popup = false;
        if self.ui.header_models_open && self.ui.view() != ViewKind::Settings {
            match clicked_hit.as_ref() {
                Some(HitId::HeaderModelOption(idx)) => {
                    let chosen = self
                        .core
                        .model_pool
                        .lock()
                        .ok()
                        .and_then(|p| p.models.get(*idx).cloned());
                    if let Some(m) = chosen {
                        self.switch_active_model(m);
                    } else {
                        self.ui.header_models_open = false;
                        self.paint_now();
                    }
                    return;
                }
                Some(HitId::ModelChip) => {
                    self.ui.header_models_open = false;
                    self.paint_now();
                    return;
                }
                _ => {
                    self.ui.header_models_open = false;
                    closed_header_popup = true;
                }
            }
        }

        // Check scrollbar thumb / track first.
        if let Some(thumb) = self.renderer.last_frame.thumb_rect {
            if thumb.contains(dx, dy) {
                self.scroll.thumb_dragging = Some((dy - thumb.y, thumb.h));
                unsafe { let _ = SetCapture(self.hwnd); }
                if closed_header_popup || unfocused_followup {
                    self.paint_now();
                }
                return;
            }
        }

        // Check clickable markdown links in Output.
        if self.ui.view() == ViewKind::Output {
            if let Some(url) = self.renderer.hit_test_link(dx, dy) {
                let _ = open_external_url(&url);
                if closed_header_popup || unfocused_followup {
                    self.paint_now();
                }
                return;
            }
        }

        let Some(id) = clicked_hit else {
            let mut need_paint = closed_header_popup || unfocused_followup;
            if let Some(f) = self.form.as_mut() {
                if f.open_dropdown.is_some() {
                    f.open_dropdown = None;
                    need_paint = true;
                }
            }
            if need_paint {
                self.paint_now();
            }
            return;
        };

        // Close open dropdown when clicking outside it.
        if !matches!(id, HitId::DropdownOption(_, _)) {
            if let Some(f) = self.form.as_mut() {
                if f.open_dropdown.is_some()
                    && !matches!(
                        id,
                        HitId::ProviderDropdown
                            | HitId::EffortDropdown
                            | HitId::PresetDropdown
                            | HitId::ModelsDropdownBtn
                    )
                {
                    f.open_dropdown = None;
                }
            }
        }

        if is_pressable_button(&id) {
            self.pressed = Some(id);
            unsafe { let _ = SetCapture(self.hwnd); }
            self.paint_now();
            return;
        }

        let prev_focus = self.form.as_ref().and_then(|f| f.focused);
        let prev_hk_focus = self.form.as_ref().is_some_and(SettingsFormState::is_hotkey_focused);

        match id.clone() {
            HitId::HeaderDrag => {
                if closed_header_popup || unfocused_followup {
                    self.paint_now();
                }
            }
            HitId::ModelChip => {
                let (provider, base_url, active_model) = self
                    .core
                    .settings
                    .lock()
                    .ok()
                    .map(|s| (settings::normalize_provider(&s.provider), s.base_url.clone(), s.model.clone()))
                    .unwrap_or_default();
                let norm_url = normalize_base_url(&base_url);
                let (pool_empty, scroll_idx) = self
                    .core
                    .model_pool
                    .lock()
                    .ok()
                    .filter(|p| p.provider == provider && p.base_url == norm_url)
                    .map(|p| {
                        let idx = p
                            .models
                            .iter()
                            .position(|m| m == active_model.trim())
                            .unwrap_or(0)
                            .saturating_sub(3);
                        (p.models.is_empty(), idx)
                    })
                    .unwrap_or((true, 0));
                self.ui.header_models_open = true;
                self.ui.header_models_scroll = scroll_idx;
                if pool_empty && !base_url.trim().is_empty() {
                    self.ui.header_models_syncing = true;
                    spawn_models_sync_core(
                        Arc::clone(&self.core),
                        base_url,
                        provider,
                        true,
                        None,
                        SyncOrigin::Active,
                    );
                }
                self.paint_now();
            }
            HitId::FollowUpInput => {
                let extend = Self::key_down(VK_SHIFT.0 as i32);
                self.ui.followup_focused = true;
                if let Some(u16_pos) =
                    self.renderer.hit_test_field_caret(FocusTarget::FollowUp, dx, dy)
                {
                    let bp = self.ui.followup.byte_offset_from_display_utf16(u16_pos);
                    self.ui.followup.set_caret(bp, extend);
                }
                self.caret_visible = true;
                self.dragging_field = Some(FocusTarget::FollowUp);
                unsafe { let _ = SetCapture(self.hwnd); }
                self.paint_now();
            }
            HitId::ScrollTrack => {
                if let Some(track) = self.renderer.last_frame.track_rect {
                    let frac = ((dy - track.y) / track.h.max(1.0)).clamp(0.0, 1.0);
                    self.scroll.offset_y = frac * self.scroll.max_offset();
                    self.scroll.pinned =
                        (self.scroll.max_offset() - self.scroll.offset_y) <= 40.0;
                    self.paint_now();
                }
            }
            HitId::ProviderDropdown => {
                if let Some(f) = self.form.as_mut() {
                    if f.open_dropdown == Some(DropdownKind::Provider) {
                        f.open_dropdown = None;
                    } else {
                        Self::open_settings_dropdown(f, DropdownKind::Provider);
                    }
                    f.focused = Some(FocusTarget::Provider);
                }
                self.paint_now();
            }
            HitId::EffortDropdown => {
                if let Some(f) = self.form.as_mut() {
                    if f.open_dropdown == Some(DropdownKind::Effort) {
                        f.open_dropdown = None;
                    } else {
                        Self::open_settings_dropdown(f, DropdownKind::Effort);
                    }
                    f.focused = Some(FocusTarget::Effort);
                }
                self.paint_now();
            }
            HitId::PresetDropdown => {
                if let Some(f) = self.form.as_mut() {
                    if f.open_dropdown == Some(DropdownKind::Preset) {
                        f.open_dropdown = None;
                    } else {
                        Self::open_settings_dropdown(f, DropdownKind::Preset);
                    }
                    f.focused = Some(FocusTarget::Preset);
                }
                self.paint_now();
            }
            HitId::ModelsDropdownBtn => {
                if let Some(f) = self.form.as_mut() {
                    if f.open_dropdown == Some(DropdownKind::SyncedModels) {
                        f.open_dropdown = None;
                    } else {
                        f.model_filter_active = false;
                        Self::open_settings_dropdown(f, DropdownKind::SyncedModels);
                    }
                    f.focused = Some(FocusTarget::Model);
                }
                self.paint_now();
            }
            HitId::DropdownOption(kind, idx) => {
                self.commit_dropdown_option(kind, idx);
            }
            HitId::ApiKeyInput | HitId::BaseUrlInput | HitId::ModelInput | HitId::SystemPromptInput => {
                let target = match id {
                    HitId::ApiKeyInput => FocusTarget::ApiKey,
                    HitId::BaseUrlInput => FocusTarget::BaseUrl,
                    HitId::ModelInput => FocusTarget::Model,
                    _ => FocusTarget::SystemPrompt,
                };
                let extend = Self::key_down(VK_SHIFT.0 as i32);
                if let Some(u16_pos) = self.renderer.hit_test_field_caret(target, dx, dy) {
                    if let Some(f) = self.form.as_mut() {
                        f.focused = Some(target);
                        if let Some(tf) = f.active_text_field_mut() {
                            let bp = tf.byte_offset_from_display_utf16(u16_pos);
                            tf.set_caret(bp, extend);
                        }
                    }
                } else if let Some(f) = self.form.as_mut() {
                    f.focused = Some(target);
                }
                self.caret_visible = true;
                self.dragging_field = Some(target);
                unsafe { let _ = SetCapture(self.hwnd); }
                self.paint_now();
            }
            HitId::OpacitySlider => {
                if let Some(f) = self.form.as_mut() {
                    f.focused = Some(FocusTarget::OpacitySlider);
                }
                self.dragging_slider = Some(SliderKind::Opacity);
                unsafe { let _ = SetCapture(self.hwnd); }
                self.update_slider_from_x(SliderKind::Opacity, dx);
                self.paint_now();
            }
            HitId::FontScaleSlider => {
                if let Some(f) = self.form.as_mut() {
                    f.focused = Some(FocusTarget::FontScaleSlider);
                }
                self.dragging_slider = Some(SliderKind::FontScale);
                unsafe { let _ = SetCapture(self.hwnd); }
                self.update_slider_from_x(SliderKind::FontScale, dx);
                self.paint_now();
            }
            HitId::HotkeyInput(idx) => {
                if let Some(f) = self.form.as_mut() {
                    f.focused = Some(FocusTarget::Hotkey(idx));
                }
                self.set_shortcuts_suspended(true);
                self.paint_now();
            }
            _ => {}
        }

        let now_hk_focus = self.form.as_ref().is_some_and(SettingsFormState::is_hotkey_focused);
        if prev_hk_focus && !now_hk_focus {
            self.set_shortcuts_suspended(false);
        }

        let now_focus = self.form.as_ref().and_then(|f| f.focused);
        if matches!(prev_focus, Some(FocusTarget::ApiKey | FocusTarget::BaseUrl))
            && now_focus != prev_focus
            && self
                .form
                .as_ref()
                .is_some_and(|f| f.sync_pending_on_blur && !f.base_url.text.trim().is_empty())
        {
            self.sync_form_models(true);
            self.paint_now();
        }
    }

    fn handle_left_up(&mut self, dx: f32, dy: f32) {
        if let Some(pid) = self.pressed.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            let hit_now = self.hit_at(dx, dy).filter(|h| !matches!(h, HitId::HeaderDrag));
            self.hover = hit_now.clone();
            if hit_now.as_ref() == Some(&pid) {
                self.activate_button(pid);
            } else {
                self.paint_now();
            }
            return;
        }
        if self.scroll.thumb_dragging.take().is_some()
            || self.dragging_field.take().is_some()
            || self.dragging_slider.take().is_some()
        {
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    fn update_slider_from_x(&mut self, kind: SliderKind, dx: f32) {
        let Some(f) = self.form.as_mut() else {
            return;
        };
        match kind {
            SliderKind::Opacity => {
                if let Some(sr) = self.renderer.last_frame.slider_rect {
                    let t = ((dx - sr.x) / sr.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    let raw = 0.40 + t * (0.95 - 0.40);
                    f.opacity = (raw * 100.0).round() / 100.0;
                }
            }
            SliderKind::FontScale => {
                if let Some(sr) = self.renderer.last_frame.font_scale_slider_rect {
                    let t = ((dx - sr.x) / sr.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    let raw = settings::MIN_FONT_SCALE
                        + t * (settings::MAX_FONT_SCALE - settings::MIN_FONT_SCALE);
                    f.font_scale = settings::clamp_font_scale((raw * 20.0).round() / 20.0);
                }
            }
        }
    }

    fn handle_mouse_move(&mut self, dx: f32, dy: f32) {
        if !self.tracking_mouse_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                if TrackMouseEvent(&mut tme).is_ok() {
                    self.tracking_mouse_leave = true;
                }
            }
        }
        if let Some((grab_off, thumb_h)) = self.scroll.thumb_dragging {
            if let Some(track) = self.renderer.last_frame.track_rect {
                let avail = (track.h - thumb_h).max(1.0);
                let frac = ((dy - grab_off - track.y) / avail).clamp(0.0, 1.0);
                self.scroll.offset_y = frac * self.scroll.max_offset();
                self.scroll.pinned = (self.scroll.max_offset() - self.scroll.offset_y) <= 40.0;
                self.paint_now();
            }
            return;
        }
        if let Some(kind) = self.dragging_slider {
            self.update_slider_from_x(kind, dx);
            self.paint_now();
            return;
        }
        if let Some(target) = self.dragging_field {
            if let Some(u16_pos) = self.renderer.hit_test_field_caret(target, dx, dy) {
                if target == FocusTarget::FollowUp {
                    let bp = self.ui.followup.byte_offset_from_display_utf16(u16_pos);
                    self.ui.followup.set_caret(bp, true);
                } else if let Some(f) = self.form.as_mut() {
                    if let Some(tf) = f.active_text_field_mut() {
                        let bp = tf.byte_offset_from_display_utf16(u16_pos);
                        tf.set_caret(bp, true);
                    }
                }
                self.paint_now();
            }
            return;
        }

        let next_hover = if self.pressed.is_some() {
            self.hit_at(dx, dy).filter(|h| !matches!(h, HitId::HeaderDrag))
        } else if self.ui.view() == ViewKind::Output {
            if let Some(url) = self.renderer.hit_test_link(dx, dy) {
                Some(HitId::Link(url))
            } else {
                self.hit_at(dx, dy).filter(|h| !matches!(h, HitId::HeaderDrag))
            }
        } else {
            self.hit_at(dx, dy).filter(|h| !matches!(h, HitId::HeaderDrag))
        };
        if next_hover != self.hover {
            self.hover = next_hover;
            self.paint_now();
        }
    }

    fn handle_key_down(&mut self, vk: u32) {
        if vk == VK_ESCAPE.0 as u32 && self.ui.view() != ViewKind::Settings && self.ui.header_models_open {
            self.ui.header_models_open = false;
            self.paint_now();
            return;
        }
        if self.ui.view() != ViewKind::Settings {
            if self.ui.show_followup() && self.ui.followup_focused {
                let ctrl = Self::key_down(VK_CONTROL.0 as i32);
                let alt = Self::key_down(VK_MENU.0 as i32);
                let shift = Self::key_down(VK_SHIFT.0 as i32);
                if vk == VK_ESCAPE.0 as u32 {
                    self.ui.followup_focused = false;
                    self.paint_now();
                    return;
                }
                if vk == VK_RETURN.0 as u32 && !ctrl && !alt && !shift {
                    self.submit_followup();
                    return;
                }
                if ctrl && !alt {
                    match vk as u8 {
                        b'A' => {
                            self.ui.followup.select_all();
                            self.paint_now();
                        }
                        b'C' => {
                            let s = self.ui.followup.selected_text();
                            if !s.is_empty() {
                                let _ = stealth::copy_text_to_clipboard(s);
                            }
                        }
                        b'X' => {
                            let s = self.ui.followup.selected_text().to_string();
                            if !s.is_empty() {
                                let _ = stealth::copy_text_to_clipboard(&s);
                            }
                            if self.ui.followup.delete_selection() {
                                self.caret_visible = true;
                                self.paint_now();
                            }
                        }
                        b'V' => {
                            if let Ok(clip) = stealth::read_text_from_clipboard() {
                                self.ui.followup.insert_str(&clip);
                                self.caret_visible = true;
                                self.paint_now();
                            }
                        }
                        _ => {}
                    }
                    return;
                }
                match vk {
                    k if k == VK_LEFT.0 as u32 => self.ui.followup.move_left(shift, ctrl),
                    k if k == VK_RIGHT.0 as u32 => self.ui.followup.move_right(shift, ctrl),
                    k if k == VK_HOME.0 as u32 => self.ui.followup.move_home(shift),
                    k if k == VK_END.0 as u32 => self.ui.followup.move_end(shift),
                    k if k == VK_BACK.0 as u32 => {
                        self.ui.followup.backspace();
                    }
                    k if k == VK_DELETE.0 as u32 => {
                        self.ui.followup.delete_forward();
                    }
                    _ => return,
                }
                self.caret_visible = true;
                self.paint_now();
            }
            return;
        }
        let ctrl = Self::key_down(VK_CONTROL.0 as i32);
        let alt = Self::key_down(VK_MENU.0 as i32);
        let shift = Self::key_down(VK_SHIFT.0 as i32);
        let win = Self::key_down(VK_LWIN.0 as i32) || Self::key_down(VK_RWIN.0 as i32);

        if vk == VK_ESCAPE.0 as u32 {
            if let Some(f) = self.form.as_mut() {
                if f.open_dropdown.is_some() {
                    f.open_dropdown = None;
                    self.paint_now();
                    return;
                }
            }
            self.close_settings();
            return;
        }

        // Open dropdown keyboard navigation (Up/Down/Enter, Space on non-Model dropdowns).
        if let Some(kind) = self.form.as_ref().and_then(|f| f.open_dropdown) {
            if vk == VK_UP.0 as u32 || vk == VK_DOWN.0 as u32 {
                if let Some(f) = self.form.as_mut() {
                    let count = Self::dropdown_item_count(f, kind);
                    if count > 0 {
                        let cur = f.dropdown_highlight.min(count - 1);
                        let next = if vk == VK_UP.0 as u32 {
                            cur.saturating_sub(1)
                        } else {
                            (cur + 1).min(count - 1)
                        };
                        f.dropdown_highlight = next;
                        let vis_rows = self.renderer.last_frame.dropdown_visible_rows.max(1);
                        let max_scroll = count.saturating_sub(vis_rows);
                        if next < f.dropdown_scroll {
                            f.dropdown_scroll = next;
                        } else if next >= f.dropdown_scroll + vis_rows {
                            f.dropdown_scroll = (next + 1 - vis_rows).min(max_scroll);
                        }
                    }
                }
                self.paint_now();
                return;
            }
            if vk == VK_RETURN.0 as u32 || (vk == VK_SPACE.0 as u32 && kind != DropdownKind::SyncedModels) {
                let chosen = self.form.as_ref().and_then(|f| {
                    let count = Self::dropdown_item_count(f, kind);
                    (count > 0)
                        .then(|| Self::dropdown_orig_idx_at(f, kind, f.dropdown_highlight.min(count - 1)))
                        .flatten()
                });
                if let Some(orig_idx) = chosen {
                    self.commit_dropdown_option(kind, orig_idx);
                } else {
                    if let Some(f) = self.form.as_mut() {
                        f.open_dropdown = None;
                    }
                    self.paint_now();
                }
                return;
            }
        }

        // Tab / Shift+Tab focus traversal across Settings controls.
        if vk == VK_TAB.0 as u32 {
            let prev_focus = self.form.as_ref().and_then(|f| f.focused);
            let prev_hk = self.form.as_ref().is_some_and(SettingsFormState::is_hotkey_focused);
            let next_focus = self.form.as_mut().map(|f| {
                f.open_dropdown = None;
                f.step_focus(shift)
            });
            let now_hk = matches!(next_focus, Some(FocusTarget::Hotkey(_)));
            if prev_hk && !now_hk {
                self.set_shortcuts_suspended(false);
            } else if !prev_hk && now_hk {
                self.set_shortcuts_suspended(true);
            }
            if matches!(prev_focus, Some(FocusTarget::ApiKey | FocusTarget::BaseUrl))
                && next_focus != prev_focus
                && self
                    .form
                    .as_ref()
                    .is_some_and(|f| f.sync_pending_on_blur && !f.base_url.text.trim().is_empty())
            {
                self.sync_form_models(true);
            }
            self.caret_visible = true;
            self.scroll_focused_setting_into_view();
            self.paint_now();
            return;
        }

        // Hotkey recorder handling (except Tab/Esc already handled above).
        if let Some(FocusTarget::Hotkey(idx)) = self.form.as_ref().and_then(|f| f.focused) {
            if (vk == VK_BACK.0 as u32 || vk == VK_DELETE.0 as u32) && !ctrl && !alt && !shift && !win {
                if let Some(spec) = settings::HOTKEY_SPECS.get(idx) {
                    if let Some(f) = self.form.as_mut() {
                        set_hotkey_by_key(&mut f.hotkeys, spec.key, String::new());
                    }
                    self.paint_now();
                }
                return;
            }
            if let Some(combo) = hotkeys::combo_from_vk(vk, ctrl, alt, shift, win) {
                if let Some(spec) = settings::HOTKEY_SPECS.get(idx) {
                    if let Some(f) = self.form.as_mut() {
                        set_hotkey_by_key(&mut f.hotkeys, spec.key, combo);
                    }
                    self.paint_now();
                }
            }
            return;
        }

        // Ctrl+S saves Settings from anywhere outside hotkey recording.
        if ctrl && !alt && vk as u8 == b'S' {
            self.save_settings();
            return;
        }

        let Some(target) = self.form.as_ref().and_then(|f| f.focused) else {
            return;
        };

        // Non-text focused Settings controls (dropdowns, sliders, collapsible, action buttons).
        match target {
            FocusTarget::Provider | FocusTarget::Effort | FocusTarget::Preset => {
                if vk == VK_RETURN.0 as u32 || vk == VK_SPACE.0 as u32 {
                    let kind = match target {
                        FocusTarget::Provider => DropdownKind::Provider,
                        FocusTarget::Effort => DropdownKind::Effort,
                        _ => DropdownKind::Preset,
                    };
                    if let Some(f) = self.form.as_mut() {
                        Self::open_settings_dropdown(f, kind);
                    }
                    self.paint_now();
                }
                return;
            }
            FocusTarget::OpacitySlider => {
                if vk == VK_RETURN.0 as u32 {
                    self.save_settings();
                    return;
                }
                if vk == VK_LEFT.0 as u32 || vk == VK_RIGHT.0 as u32 {
                    let step = if shift { 0.01 } else { 0.05 };
                    let delta = if vk == VK_LEFT.0 as u32 { -step } else { step };
                    if let Some(f) = self.form.as_mut() {
                        f.opacity = settings::clamp_opacity(((f.opacity + delta) * 100.0).round() / 100.0);
                    }
                    self.paint_now();
                }
                return;
            }
            FocusTarget::FontScaleSlider => {
                if vk == VK_RETURN.0 as u32 {
                    self.save_settings();
                    return;
                }
                if vk == VK_LEFT.0 as u32 || vk == VK_RIGHT.0 as u32 {
                    let delta = if vk == VK_LEFT.0 as u32 { -0.05 } else { 0.05 };
                    if let Some(f) = self.form.as_mut() {
                        f.font_scale = settings::clamp_font_scale(((f.font_scale + delta) * 20.0).round() / 20.0);
                    }
                    self.paint_now();
                }
                return;
            }
            FocusTarget::HotkeysToggle => {
                if vk == VK_RETURN.0 as u32 || vk == VK_SPACE.0 as u32 {
                    if let Some(f) = self.form.as_mut() {
                        f.hotkeys_open = !f.hotkeys_open;
                    }
                    self.paint_now();
                }
                return;
            }
            FocusTarget::CancelBtn => {
                if vk == VK_RETURN.0 as u32 || vk == VK_SPACE.0 as u32 {
                    self.close_settings();
                }
                return;
            }
            FocusTarget::SaveBtn => {
                if vk == VK_RETURN.0 as u32 || vk == VK_SPACE.0 as u32 {
                    self.save_settings();
                }
                return;
            }
            _ => {}
        }

        // Ctrl shortcuts for text editing
        if ctrl && !alt {
            match vk as u8 {
                b'A' => {
                    if let Some(tf) = self.form.as_mut().and_then(SettingsFormState::active_text_field_mut) {
                        tf.select_all();
                        self.paint_now();
                    }
                    return;
                }
                b'C' => {
                    if let Some(tf) = self.form.as_mut().and_then(SettingsFormState::active_text_field_mut) {
                        let s = tf.selected_text();
                        if !s.is_empty() && !tf.masked {
                            let _ = stealth::copy_text_to_clipboard(s);
                        }
                    }
                    return;
                }
                b'X' => {
                    let mut deleted = false;
                    let mut model_edited = false;
                    if let Some(f) = self.form.as_mut() {
                        deleted = if let Some(tf) = f.active_text_field_mut() {
                            let s = tf.selected_text();
                            if !s.is_empty() && !tf.masked {
                                let _ = stealth::copy_text_to_clipboard(s);
                            }
                            tf.delete_selection()
                        } else {
                            false
                        };
                        if deleted {
                            (_, model_edited) = f.on_text_field_edited(target, false);
                        }
                    }
                    if deleted {
                        self.caret_visible = true;
                    }
                    if model_edited {
                        self.refresh_form_efforts(false, true);
                    }
                    self.paint_now();
                    return;
                }
                b'V' => {
                    if let Ok(clip) = stealth::read_text_from_clipboard() {
                        let clip = crate::core::ZeroizeString::new(clip);
                        let mut sync_now = false;
                        let mut model_edited = false;
                        if let Some(f) = self.form.as_mut() {
                            if let Some(tf) = f.active_text_field_mut() {
                                tf.insert_str(clip.as_str());
                            }
                            (sync_now, model_edited) = f.on_text_field_edited(target, true);
                        }
                        drop(clip);
                        self.caret_visible = true;
                        if sync_now {
                            self.sync_form_models(true);
                        } else if model_edited {
                            self.refresh_form_efforts(false, true);
                        }
                        self.paint_now();
                    }
                    return;
                }
                _ => {}
            }
        }

        if vk == VK_RETURN.0 as u32
            && (matches!(target, FocusTarget::ApiKey | FocusTarget::BaseUrl | FocusTarget::Model)
                || (ctrl && target == FocusTarget::SystemPrompt))
        {
            self.save_settings();
            return;
        }

        let mut model_edited = false;
        if let Some(f) = self.form.as_mut() {
            let mut changed = false;
            if let Some(tf) = f.active_text_field_mut() {
                match vk {
                    k if k == VK_LEFT.0 as u32 => tf.move_left(shift, ctrl),
                    k if k == VK_RIGHT.0 as u32 => tf.move_right(shift, ctrl),
                    k if k == VK_HOME.0 as u32 => tf.move_home(shift),
                    k if k == VK_END.0 as u32 => tf.move_end(shift),
                    k if k == VK_BACK.0 as u32 => changed = tf.backspace(),
                    k if k == VK_DELETE.0 as u32 => changed = tf.delete_forward(),
                    k if k == VK_RETURN.0 as u32 && tf.multiline => {
                        tf.insert_str("\n");
                        changed = true;
                    }
                    _ => return,
                }
            }
            if changed {
                (_, model_edited) = f.on_text_field_edited(target, false);
            }
        }
        if model_edited {
            self.refresh_form_efforts(false, true);
        }
        self.caret_visible = true;
        self.paint_now();
    }

    fn handle_char(&mut self, ch_u16: u16) {
        if self.ui.view() != ViewKind::Settings {
            if self.ui.show_followup() && self.ui.followup_focused {
                if should_ignore_char_modifiers(
                    Self::key_down(VK_CONTROL.0 as i32),
                    Self::key_down(VK_MENU.0 as i32),
                ) {
                    return;
                }
                let Some(ch) = char::from_u32(ch_u16 as u32) else {
                    return;
                };
                if ch.is_control() {
                    return;
                }
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                self.ui.followup.insert_str(s);
                self.caret_visible = true;
                self.paint_now();
            }
            return;
        }
        let Some(f) = self.form.as_mut() else {
            return;
        };
        let Some(target) = f.focused else {
            return;
        };
        if matches!(target, FocusTarget::Hotkey(_)) {
            return;
        }
        if should_ignore_char_modifiers(
            Self::key_down(VK_CONTROL.0 as i32),
            Self::key_down(VK_MENU.0 as i32),
        ) {
            return;
        }
        let Some(ch) = char::from_u32(ch_u16 as u32) else {
            return;
        };
        if ch.is_control() {
            return;
        }
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        if let Some(tf) = f.active_text_field_mut() {
            tf.insert_str(s);
        }
        let (_, model_edited) = f.on_text_field_edited(target, false);
        if model_edited {
            self.refresh_form_efforts(false, true);
        }
        self.caret_visible = true;
        self.paint_now();
    }

    fn hit_test_nc(&self, screen_x: i32, screen_y: i32) -> Option<LRESULT> {
        if !self.ui.interactive {
            return None;
        }
        let mut rc = RECT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.hwnd, &mut rc);
        }
        let border = (6.0 * self.dpi / 96.0).round() as i32;
        let left = screen_x - rc.left < border;
        let right = rc.right - screen_x < border;
        let top = screen_y - rc.top < border;
        let bottom = rc.bottom - screen_y < border;
        if top && left {
            return Some(LRESULT(HTTOPLEFT as isize));
        }
        if top && right {
            return Some(LRESULT(HTTOPRIGHT as isize));
        }
        if bottom && left {
            return Some(LRESULT(HTBOTTOMLEFT as isize));
        }
        if bottom && right {
            return Some(LRESULT(HTBOTTOMRIGHT as isize));
        }
        if left {
            return Some(LRESULT(HTLEFT as isize));
        }
        if right {
            return Some(LRESULT(HTRIGHT as isize));
        }
        if top {
            return Some(LRESULT(HTTOP as isize));
        }
        if bottom {
            return Some(LRESULT(HTBOTTOM as isize));
        }

        let dx = self.px_to_dip(screen_x - rc.left);
        let dy = self.px_to_dip(screen_y - rc.top);
        if dy <= HEADER_H && self.hit_at(dx, dy) == Some(HitId::HeaderDrag) {
            return Some(LRESULT(HTCAPTION as isize));
        }
        Some(LRESULT(HTCLIENT as isize))
    }
}

type FollowUpInput = (Option<(u64, Arc<String>)>, Option<String>);

fn resolve_followup_input(
    core: &AppCore,
    view: ViewKind,
    ui_last_md: &str,
    current_capture_id: Option<u64>,
) -> Option<FollowUpInput> {
    let capture = core.capture_for_id(current_capture_id);
    let history_current_md = (capture.is_none()
        && !(view == ViewKind::Output && !ui_last_md.trim().is_empty()))
        .then(|| {
            core.history
                .lock()
                .ok()
                .and_then(|h| h.current().map(|e| e.markdown.as_str().to_string()))
        })
        .flatten();
    let prev_answer = resolve_followup_prev_answer(
        view,
        ui_last_md,
        capture.is_some(),
        history_current_md.as_deref(),
    );
    if capture.is_none() && prev_answer.is_none() {
        return None;
    }
    Some((capture, prev_answer))
}

fn resolve_followup_prev_answer(
    view: ViewKind,
    ui_last_md: &str,
    has_capture: bool,
    history_current_md: Option<&str>,
) -> Option<String> {
    if view == ViewKind::Output && !ui_last_md.trim().is_empty() {
        return Some(ui_last_md.to_string());
    }
    if !has_capture {
        if let Some(h) = history_current_md.filter(|s| !s.trim().is_empty()) {
            return Some(h.to_string());
        }
    }
    None
}

fn find_code_raw(blocks: &[crate::markdown::Block], target_idx: usize) -> Option<String> {
    for b in blocks {
        match b {
            crate::markdown::Block::CodeBlock { idx, raw, .. } if *idx == target_idx => {
                return Some(raw.clone());
            }
            crate::markdown::Block::BlockQuote { blocks } => {
                if let Some(s) = find_code_raw(blocks, target_idx) {
                    return Some(s);
                }
            }
            crate::markdown::Block::List { items, .. } => {
                for it in items {
                    if let Some(s) = find_code_raw(&it.blocks, target_idx) {
                        return Some(s);
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn loword_i32(lp: LPARAM) -> i32 {
    ((lp.0 as usize) & 0xFFFF) as u16 as i16 as i32
}

fn hiword_i32(lp: LPARAM) -> i32 {
    (((lp.0 as usize) >> 16) & 0xFFFF) as u16 as i16 as i32
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowApp;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let app = &mut *ptr;

    if msg == app.taskbar_created_msg && app.taskbar_created_msg != 0 {
        app.tray.recreate_if_visible();
        app.core
            .tray_visible
            .store(app.tray.is_visible(), Ordering::SeqCst);
        return LRESULT(0);
    }

    match msg {
        WM_APP_EVENT => {
            app.drain_core_events();
            LRESULT(0)
        }
        WM_HOTKEY => {
            app.handle_hotkey(wparam.0 as i32);
            LRESULT(0)
        }
        WM_APP_TRAY => {
            match lparam.0 as u32 {
                WM_LBUTTONUP_TRAY => app.toggle_visibility(),
                WM_RBUTTONUP_TRAY => {
                    if let Some(cmd) = tray::show_context_menu(hwnd) {
                        app.handle_tray_cmd(cmd);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_ANIM => {
                    app.ui.spinner_phase += 0.08;
                    app.paint_now();
                }
                TIMER_CARET => {
                    app.caret_visible = !app.caret_visible;
                    app.paint_now();
                }
                TIMER_FEEDBACK => {
                    let _ = KillTimer(Some(hwnd), TIMER_FEEDBACK);
                    app.feedback_timer_on = false;
                    let now = Instant::now();
                    let keep = |(_, t): &(bool, Instant)| now.saturating_duration_since(*t).as_secs_f32() < 2.0;
                    if app.ui.copy_all_feedback.as_ref().is_some_and(|v| !keep(v)) {
                        app.ui.copy_all_feedback = None;
                    }
                    if app.ui.error_copy_feedback.as_ref().is_some_and(|v| !keep(v)) {
                        app.ui.error_copy_feedback = None;
                    }
                    app.ui.code_copy_feedback.retain(|_, v| keep(v));
                    // Re-arm with exact remaining duration if newer badges remain.
                    let remaining_ms = app
                        .ui
                        .copy_all_feedback
                        .iter()
                        .chain(app.ui.error_copy_feedback.iter())
                        .chain(app.ui.code_copy_feedback.values())
                        .map(|(_, t)| {
                            let elapsed_ms = now.saturating_duration_since(*t).as_millis() as u32;
                            2000u32.saturating_sub(elapsed_ms).clamp(50, 2000)
                        })
                        .min();
                    if let Some(ms) = remaining_ms {
                        let _ = SetTimer(Some(hwnd), TIMER_FEEDBACK, ms, None);
                        app.feedback_timer_on = true;
                    }
                    app.paint_now();
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            if let Some(ht) = app.hit_test_nc(loword_i32(lparam), hiword_i32(lparam)) {
                return ht;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let scale = app.dpi / 96.0;
            mmi.ptMinTrackSize.x = (MIN_W_DIP * scale).round() as i32;
            mmi.ptMinTrackSize.y = (MIN_H_DIP * scale).round() as i32;
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 & 0xFFFF) as u16) as f32;
            if new_dpi > 0.0 {
                app.dpi = new_dpi;
            }
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let interactive = app.core.interactive.load(Ordering::SeqCst);
            let _ = stealth::apply_mode(hwnd, interactive);
            app.paint_now();
            LRESULT(0)
        }
        WM_SIZE => {
            app.paint_now();
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let active = (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE;
            app.window_active = active;
            if !active {
                let had_hk = app.form.as_ref().is_some_and(SettingsFormState::is_hotkey_focused);
                if had_hk {
                    app.set_shortcuts_suspended(false);
                }
                app.pressed = None;
                app.ui.header_models_open = false;
                app.ui.followup_focused = false;
                if let Some(f) = app.form.as_mut() {
                    if f.is_hotkey_focused() {
                        f.focused = None;
                    }
                    f.open_dropdown = None;
                }
            }
            app.paint_now();
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let cursor_id = match app.hover.as_ref() {
                    Some(HitId::ApiKeyInput | HitId::BaseUrlInput | HitId::ModelInput | HitId::SystemPromptInput | HitId::FollowUpInput) => IDC_IBEAM,
                    Some(
                        HitId::ModeToggle
                        | HitId::PresetChip
                        | HitId::ModelChip
                        | HitId::HeaderModelOption(_)
                        | HitId::Stop
                        | HitId::Retry
                        | HitId::HistoryPrev
                        | HitId::HistoryNext
                        | HitId::FollowUpSend
                        | HitId::CopyAll
                        | HitId::Clear
                        | HitId::SettingsToggle
                        | HitId::ActionFull
                        | HitId::ActionSnip
                        | HitId::ActionClipboard
                        | HitId::OpenSettings
                        | HitId::CopyError
                        | HitId::DismissError
                        | HitId::CopyCode(_)
                        | HitId::Link(_)
                        | HitId::JumpBottom
                        | HitId::ProviderDropdown
                        | HitId::EffortDropdown
                        | HitId::PresetDropdown
                        | HitId::ModelsDropdownBtn
                        | HitId::DropdownOption(_, _)
                        | HitId::ToggleKeyMask
                        | HitId::SyncModels
                        | HitId::OpacitySlider
                        | HitId::FontScaleSlider
                        | HitId::HotkeysToggle
                        | HitId::ResetHotkeys
                        | HitId::HotkeyInput(_)
                        | HitId::CancelSettings
                        | HitId::SaveSettings,
                    ) => IDC_HAND,
                    _ => IDC_ARROW,
                };
                let _ = SetCursor(LoadCursorW(None, cursor_id).ok());
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN => {
            let dx = app.px_to_dip(loword_i32(lparam));
            let dy = app.px_to_dip(hiword_i32(lparam));
            app.handle_left_down(dx, dy);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let dx = app.px_to_dip(loword_i32(lparam));
            let dy = app.px_to_dip(hiword_i32(lparam));
            app.handle_mouse_move(dx, dy);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            app.tracking_mouse_leave = false;
            if app.hover.take().is_some() {
                app.paint_now();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let dx = app.px_to_dip(loword_i32(lparam));
            let dy = app.px_to_dip(hiword_i32(lparam));
            app.handle_left_up(dx, dy);
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            app.scroll.thumb_dragging = None;
            app.dragging_field = None;
            app.dragging_slider = None;
            if app.pressed.take().is_some() {
                app.paint_now();
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as u16 as i16) as f32;
            let steps = if delta > 0.0 {
                -1isize
            } else if delta < 0.0 {
                1isize
            } else {
                0isize
            };
            if app.ui.view() == ViewKind::Settings {
                if let Some(kind) = app.form.as_ref().and_then(|f| f.open_dropdown) {
                    if let Some(f) = app.form.as_mut() {
                        let count = match kind {
                            DropdownKind::Provider => settings::PROVIDERS.len(),
                            DropdownKind::Effort => f.effort_options.len(),
                            DropdownKind::SyncedModels => filter_model_pool(
                                &f.synced_models,
                                &f.model.text,
                                f.model_filter_active,
                            )
                            .len(),
                            DropdownKind::Preset => f.presets.len() + 1,
                        };
                        let vis_rows = app.renderer.last_frame.dropdown_visible_rows.max(1);
                        let max_scroll = count.saturating_sub(vis_rows);
                        f.dropdown_scroll = (f.dropdown_scroll as isize + steps)
                            .clamp(0, max_scroll as isize)
                            as usize;
                    }
                    app.paint_now();
                    return LRESULT(0);
                }
            } else if app.ui.header_models_open {
                let count = app
                    .core
                    .model_pool
                    .lock()
                    .ok()
                    .map(|p| p.models.len())
                    .unwrap_or(0);
                let max_scroll = count.saturating_sub(MAX_DROPDOWN_VISIBLE);
                app.ui.header_models_scroll = (app.ui.header_models_scroll as isize + steps)
                    .clamp(0, max_scroll as isize)
                    as usize;
                app.paint_now();
                return LRESULT(0);
            }
            app.scroll.scroll_by(-delta * 0.5);
            app.paint_now();
            LRESULT(0)
        }
        WM_KEYDOWN => {
            app.handle_key_down(wparam.0 as u32);
            LRESULT(0)
        }
        WM_CHAR => {
            app.handle_char(wparam.0 as u16);
            LRESULT(0)
        }
        WM_SYSKEYDOWN => {
            if should_capture_sys_key(app.ui.view(), app.form.as_ref()) {
                app.handle_key_down(wparam.0 as u32);
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_SYSCHAR => {
            if should_capture_sys_key(app.ui.view(), app.form.as_ref()) {
                LRESULT(0)
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_DESTROY => {
            if let Some(bounds) = current_window_bounds(hwnd) {
                if let Ok(mut s) = app.core.settings.lock() {
                    if s.window != Some(bounds) {
                        s.window = Some(bounds);
                        let _ = settings::save_settings_disk(&s);
                    }
                }
            }
            let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            let _ = KillTimer(Some(hwnd), TIMER_CARET);
            let _ = KillTimer(Some(hwnd), TIMER_FEEDBACK);
            hotkeys::unregister_all(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run() {
    let initial_settings = settings::load_settings_disk();
    let initial_hotkeys = initial_settings.hotkeys.clone();
    let initial_has_key = settings::get_api_key_for_provider(&initial_settings.provider)
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false);

    // Single lightweight current_thread tokio runtime solely for reqwest streaming.
    let (tx_handle, rx_handle) = std::sync::mpsc::channel();
    let (tx_stop, rx_stop) = std::sync::mpsc::channel::<()>();
    let rt_thread = std::thread::Builder::new()
        .name("mark-rt".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime init failed");
            let _ = tx_handle.send(rt.handle().clone());
            rt.block_on(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = rx_stop.recv();
                })
                .await;
            });
        })
        .expect("failed to spawn runtime thread");
    let rt_handle = rx_handle.recv().expect("failed to receive tokio handle");

    let core = AppCore::new(rt_handle, initial_settings, initial_has_key);

    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(PCWSTR::null())
            .expect("GetModuleHandleW failed")
            .into();
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            lpszClassName: WINDOW_CLASS,
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);

        let mut work = RECT::default();
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let work_areas = collect_work_areas(work);
        let saved_window = core.settings.lock().ok().and_then(|s| s.window);
        let default_centered = |w_px: i32, h_px: i32| {
            let x = work.left + ((work.right - work.left - w_px) / 2).max(0);
            let y = work.top + ((work.bottom - work.top - h_px) / 2).max(0);
            settings::WindowBounds {
                x,
                y,
                width: w_px,
                height: h_px,
            }
        };
        let prelim = saved_window
            .and_then(|b| {
                settings::clamp_window_bounds(b, &work_areas, MIN_W_DIP as i32, MIN_H_DIP as i32)
            })
            .unwrap_or_else(|| default_centered(DEFAULT_W_DIP as i32, DEFAULT_H_DIP as i32));

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
            WINDOW_CLASS,
            w!("Mark"),
            WS_POPUP,
            prelim.x,
            prelim.y,
            prelim.width,
            prelim.height,
            None,
            None,
            Some(hinstance),
            None,
        )
        .expect("CreateWindowExW failed");

        let dpi = {
            let d = GetDpiForWindow(hwnd);
            if d > 0 { d as f32 } else { 96.0 }
        };
        let scale = dpi / 96.0;
        let min_w_px = (MIN_W_DIP * scale).round() as i32;
        let min_h_px = (MIN_H_DIP * scale).round() as i32;
        let final_bounds = saved_window
            .and_then(|b| settings::clamp_window_bounds(b, &work_areas, min_w_px, min_h_px))
            .unwrap_or_else(|| {
                let sw = (DEFAULT_W_DIP * scale).round() as i32;
                let sh = (DEFAULT_H_DIP * scale).round() as i32;
                default_centered(sw, sh)
            });
        let _ = SetWindowPos(
            hwnd,
            None,
            final_bounds.x,
            final_bounds.y,
            final_bounds.width,
            final_bounds.height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );

        core.set_hwnd(hwnd);

        let renderer = Renderer::new().expect("Direct2D/DirectWrite init failed");
        let mut tray = TrayIcon::new(hwnd, hinstance);
        let _ = tray.show();
        core.tray_visible.store(tray.is_visible(), Ordering::SeqCst);

        let (active_hk, startup_err) = hotkeys::register_shortcuts_startup(hwnd, &initial_hotkeys);
        if let Ok(mut g) = core.active_hotkeys.lock() {
            *g = active_hk;
        }
        let ui = UiState {
            has_api_key: initial_has_key,
            error: startup_err,
            ..Default::default()
        };

        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let app = Box::new(WindowApp {
            core: Arc::clone(&core),
            hwnd,
            dpi,
            renderer,
            tray,
            taskbar_created_msg,
            ui,
            form: None,
            scroll: ScrollState::default(),
            hover: None,
            pressed: None,
            tracking_mouse_leave: false,
            window_active: false,
            caret_visible: false,
            anim_timer_on: false,
            caret_timer_on: false,
            feedback_timer_on: false,
            dragging_field: None,
            dragging_slider: None,
        });

        let raw_ptr = Box::into_raw(app);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);

        // Paint layered surface first, then apply stealth + WDA_EXCLUDEFROMCAPTURE before/after show.
        (*raw_ptr).paint_now();
        let _ = stealth::show_window_no_activate(hwnd, false);

        if let Ok(s) = core.settings.lock().map(|s| s.clone()) {
            if !s.base_url.trim().is_empty() {
                spawn_models_sync_core(
                    Arc::clone(&core),
                    s.base_url.clone(),
                    settings::normalize_provider(&s.provider),
                    true,
                    None,
                    SyncOrigin::Active,
                );
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(raw_ptr));
    }

    let _ = tx_stop.send(());
    let _ = rt_thread.join();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_url_validation_allows_only_http_https() {
        assert_eq!(
            validate_external_url(" https://example.com/path?a=1 ").unwrap(),
            "https://example.com/path?a=1"
        );
        assert_eq!(
            validate_external_url("HTTPS://Example.COM/v1").unwrap(),
            "HTTPS://Example.COM/v1"
        );
        assert_eq!(
            validate_external_url("http://[::1]:8080/v1").unwrap(),
            "http://[::1]:8080/v1"
        );
        for bad in [
            "javascript:alert(1)",
            "file:///C:/Windows/System32",
            "https://example.com/bad space",
            "https://example.com/\nline",
            "https://",
            "https:///only-path",
            "https://?a=1",
            "https://#x",
            "https://:8080",
            "https://user@",
            "https://[]",
            "https://example.com:abc",
            "https://example.com:99999",
            "https://\\bad",
        ] {
            assert!(validate_external_url(bad).is_err(), "expected {bad} rejected");
        }
    }

    #[test]
    fn validate_sync_base_url_returns_hint_only_when_not_quiet() {
        assert!(validate_sync_base_url("", false)
            .unwrap_err()
            .contains("Enter a Base URL"));
        assert_eq!(validate_sync_base_url("   ", true).unwrap_err(), "");
        assert!(validate_sync_base_url("ftp://bad/v1", false)
            .unwrap_err()
            .contains("Invalid Base URL"));
        assert_eq!(
            validate_sync_base_url(" HTTPS://Example.COM/v1 ", false).unwrap(),
            "HTTPS://Example.COM/v1"
        );
    }

    #[test]
    fn validate_provider_settings_rejects_blank_custom_fields() {
        for (p, u) in [("custom", ""), ("custom", "   "), (" CUSTOM ", "")] {
            assert!(validate_provider_base_url(p, u).is_err());
        }
        assert!(validate_provider_base_url("custom", "javascript:alert(1)").is_err());
        assert!(validate_provider_base_url("hexide", "ftp://bad").is_err());
        assert!(validate_provider_settings("custom", "https://my.local/v1", "  ").is_err());
        assert!(validate_provider_settings("custom", "https://my.local/v1", "local-vlm").is_ok());
        assert!(validate_provider_settings("hexide", "", "").is_ok());
    }

    #[test]
    fn clear_capture_ram_zeroizes_and_empties_buffer() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let core = AppCore::new(rt.handle().clone(), settings::Settings::default(), false);
        core.set_last_request(crate::core::LastRequest::Image {
            capture_id: 1,
            base64: crate::core::ZeroizeArcString::new(Arc::new("secret-base64-image".into())),
        });
        core.clear_capture_ram();
        assert!(!core.has_last_request());
    }

    #[test]
    fn followup_after_history_back_never_attaches_newer_capture() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let core = AppCore::new(rt.handle().clone(), settings::Settings::default(), false);
        let cap_a = Arc::new("img-A".to_string());
        core.set_last_request(crate::core::LastRequest::Image {
            capture_id: 2,
            base64: crate::core::ZeroizeArcString::new(Arc::clone(&cap_a)),
        });

        // Case 1: history back to clipboard Answer B (capture_id: None)
        {
            let mut h = core.history.lock().unwrap();
            h.push(crate::core::HistoryEntry {
                markdown: Arc::new("Answer B".into()),
                doc: Arc::new(crate::markdown::MarkdownDoc { blocks: Vec::new() }),
                model: "m".into(),
                label: "Clipboard".into(),
                capture_id: None,
            });
            h.push(crate::core::HistoryEntry {
                markdown: Arc::new("Answer A".into()),
                doc: Arc::new(crate::markdown::MarkdownDoc { blocks: Vec::new() }),
                model: "m".into(),
                label: "Capture".into(),
                capture_id: Some(2),
            });
        }
        let (cap, prev) =
            resolve_followup_input(&core, ViewKind::Output, "Answer B", None).unwrap();
        assert!(cap.is_none());
        assert_eq!(prev.as_deref(), Some("Answer B"));

        // Case 2: history back to older Capture B (capture_id: Some(1))
        let (cap, prev) =
            resolve_followup_input(&core, ViewKind::Output, "Older B", Some(1)).unwrap();
        assert!(cap.is_none());
        assert_eq!(prev.as_deref(), Some("Older B"));

        // Case 3: follow-up on Answer A (capture_id: Some(2)) still attaches A
        let (cap, prev) =
            resolve_followup_input(&core, ViewKind::Output, "Answer A", Some(2)).unwrap();
        assert_eq!(
            cap.map(|(id, s)| (id, s.as_str().to_string())),
            Some((2, "img-A".into()))
        );
        assert_eq!(prev.as_deref(), Some("Answer A"));

        // Case 4: follow-up on A's follow-up answer still attaches A
        core.set_last_request(crate::core::LastRequest::FollowUp {
            capture_id: Some(2),
            base64: Some(crate::core::ZeroizeArcString::new(cap_a)),
            prev_answer: Some(crate::core::ZeroizeArcString::new(Arc::new("Answer A".into()))),
            prompt: crate::core::ZeroizeArcString::new(Arc::new("detail".into())),
        });
        let (cap, prev) =
            resolve_followup_input(&core, ViewKind::Output, "Follow-up answer", Some(2)).unwrap();
        assert_eq!(
            cap.map(|(id, s)| (id, s.as_str().to_string())),
            Some((2, "img-A".into()))
        );
        assert_eq!(prev.as_deref(), Some("Follow-up answer"));
    }

    #[test]
    fn resolve_followup_prev_answer_falls_back_to_history_for_text_only() {
        assert_eq!(
            resolve_followup_prev_answer(ViewKind::Output, "live answer", true, Some("hist")),
            Some("live answer".into())
        );
        assert_eq!(
            resolve_followup_prev_answer(ViewKind::Error, "", false, Some("prior text answer")),
            Some("prior text answer".into())
        );
        assert_eq!(
            resolve_followup_prev_answer(ViewKind::Empty, "   ", false, Some("  ")),
            None
        );
        assert_eq!(
            resolve_followup_prev_answer(ViewKind::Error, "", true, Some("prior answer")),
            None
        );
    }

    #[test]
    fn desired_timers_strictly_off_when_idle_or_inactive() {
        assert_eq!(
            desired_timers(true, false, false, false, ViewKind::Empty, false, false, false),
            (false, false, false)
        );
        assert_eq!(
            desired_timers(true, true, true, false, ViewKind::Settings, false, false, false),
            (false, false, false)
        );
        assert_eq!(
            desired_timers(true, true, false, false, ViewKind::Settings, true, false, false),
            (false, false, false)
        );
        assert_eq!(
            desired_timers(true, true, true, false, ViewKind::Settings, true, false, false),
            (false, true, false)
        );
        assert_eq!(
            desired_timers(false, true, true, true, ViewKind::Loading, true, true, true),
            (false, false, true)
        );
        assert_eq!(
            desired_timers(true, false, false, true, ViewKind::Output, false, false, true),
            (true, false, true)
        );
        assert_eq!(
            desired_timers(true, true, true, false, ViewKind::Output, false, true, false),
            (false, true, false)
        );
    }

    #[test]
    fn should_capture_sys_key_only_when_recording_hotkey_in_settings() {
        let s = settings::Settings::default();
        let mut form = SettingsFormState::from_settings(&s, &s.hotkeys, String::new(), None);
        form.focused = Some(FocusTarget::Hotkey(0));
        assert!(should_capture_sys_key(ViewKind::Settings, Some(&form)));

        for non_settings in [
            ViewKind::Empty,
            ViewKind::Output,
            ViewKind::Loading,
            ViewKind::Error,
        ] {
            assert!(
                !should_capture_sys_key(non_settings, Some(&form)),
                "must not capture sys key in {non_settings:?}"
            );
        }

        form.focused = Some(FocusTarget::Model);
        assert!(!should_capture_sys_key(ViewKind::Settings, Some(&form)));

        form.focused = None;
        assert!(!should_capture_sys_key(ViewKind::Settings, Some(&form)));
        assert!(!should_capture_sys_key(ViewKind::Settings, None));
    }

    #[test]
    fn should_ignore_char_modifiers_allows_altgr_and_blocks_ctrl_only() {
        assert!(!should_ignore_char_modifiers(false, false));
        assert!(should_ignore_char_modifiers(true, false));
        assert!(!should_ignore_char_modifiers(false, true));
        assert!(!should_ignore_char_modifiers(true, true));
    }
}
