mod ai;
mod capture;
mod markdown;
mod settings;
mod snip;
mod stealth;
mod ui;
mod ui_style;

pub use stealth::{acquire_single_instance, SingleInstanceGuard};

use settings::{HotkeyConfig, Settings};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};
use tokio::task::AbortHandle;

const TRAY_ID: &str = "mark-tray";

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub active_hotkeys: Mutex<HotkeyConfig>,
    pub interactive: AtomicBool,
    pub active_stream: Mutex<Option<AbortHandle>>,
    pub stream_gen: AtomicU64,
    pub snip_escape_registered: AtomicBool,
    pub shortcuts_suspended: AtomicBool,
    pub tray_visible: AtomicBool,
    pub discovered_efforts: Mutex<HashMap<String, Vec<String>>>,
    pub sync_gen: AtomicU64,
    pub ui: Mutex<ui::UiState>,
    pub has_api_key: AtomicBool,
    pub last_capture: Mutex<Option<String>>,
}

pub(crate) fn current_ui_snapshot(app: &AppHandle) -> ui::UiSnapshot {
    let state = app.state::<AppState>();
    let mut settings = state
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    if let Ok(active) = state.active_hotkeys.lock() {
        settings.hotkeys = active.clone();
    }
    let interactive = state.interactive.load(Ordering::SeqCst);
    let has_api_key = state.has_api_key.load(Ordering::SeqCst);
    let ui_guard = state.ui.lock();
    match ui_guard {
        Ok(u) => ui::build_snapshot(&u, &settings, interactive, has_api_key),
        Err(_) => ui::build_snapshot(&ui::UiState::default(), &settings, interactive, has_api_key),
    }
}

pub(crate) fn emit_ui_state(app: &AppHandle) {
    let _ = app.emit("ui-state", current_ui_snapshot(app));
}

pub(crate) fn set_ui_error(app: &AppHandle, err: String) {
    let state = app.state::<AppState>();
    if let Ok(mut u) = state.ui.lock() {
        u.streaming = false;
        u.error = Some(err);
    }
    emit_ui_state(app);
}

pub(crate) fn set_stream_started(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(mut u) = state.ui.lock() {
        u.show_settings = false;
        u.streaming = true;
        u.has_output = false;
        u.has_capture = true;
        u.reasoning_chars = 0;
        u.error = None;
        u.last_markdown.clear();
    }
    let _ = app.emit("ai-start", ());
    emit_ui_state(app);
}

pub(crate) fn set_stream_reasoning(app: &AppHandle, chars: usize) {
    let state = app.state::<AppState>();
    if let Ok(mut u) = state.ui.lock() {
        u.reasoning_chars = chars;
    }
    emit_ui_state(app);
}

pub(crate) fn set_stream_markdown(app: &AppHandle, full_md: &str, html: String) {
    let state = app.state::<AppState>();
    let became_non_empty = if let Ok(mut u) = state.ui.lock() {
        let was_empty = !u.has_output;
        u.last_markdown.clear();
        u.last_markdown.push_str(full_md);
        u.has_output = !html.is_empty();
        was_empty && u.has_output
    } else {
        false
    };
    let _ = app.emit("ai-html", html);
    if became_non_empty {
        emit_ui_state(app);
    }
}

pub(crate) fn set_stream_finished(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Ok(mut u) = state.ui.lock() {
        u.streaming = false;
    }
    let _ = app.emit("ai-done", ());
    emit_ui_state(app);
}

fn clear_capture_and_ui(last_capture: &Mutex<Option<String>>, ui: &Mutex<ui::UiState>) {
    if let Ok(mut cap) = last_capture.lock() {
        if let Some(buf) = cap.take() {
            let mut bytes = buf.into_bytes();
            bytes.fill(0);
            std::hint::black_box(&bytes);
        }
    }
    if let Ok(mut u) = ui.lock() {
        u.clear();
    }
}

pub(crate) fn set_stream_cleared(app: &AppHandle) {
    let state = app.state::<AppState>();
    clear_capture_and_ui(&state.last_capture, &state.ui);
    let _ = app.emit("ai-clear", ());
    emit_ui_state(app);
}

pub fn normalize_shortcut(raw: &str) -> String {
    raw.split('+')
        .map(|part| match part.trim() {
            "Up" | "up" => "ArrowUp".to_string(),
            "Down" | "down" => "ArrowDown".to_string(),
            "Left" | "left" => "ArrowLeft".to_string(),
            "Right" | "right" => "ArrowRight".to_string(),
            "Esc" | "esc" => "Escape".to_string(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn is_function_key(key: Code) -> bool {
    matches!(
        key,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
            | Code::F13
            | Code::F14
            | Code::F15
            | Code::F16
            | Code::F17
            | Code::F18
            | Code::F19
            | Code::F20
            | Code::F21
            | Code::F22
            | Code::F23
            | Code::F24
    )
}

fn parse_shortcut(raw: &str, label: &str) -> Result<Shortcut, String> {
    let normalized = normalize_shortcut(raw);
    let shortcut = Shortcut::from_str(&normalized)
        .map_err(|e| format!("invalid shortcut for {label} ('{raw}'): {e}"))?;
    if shortcut.mods.is_empty() && !is_function_key(shortcut.key) {
        return Err(format!(
            "shortcut for {label} ('{raw}') requires a modifier (Ctrl, Alt, Shift, or Super) unless it is F1–F24"
        ));
    }
    Ok(shortcut)
}

pub(crate) fn register_snip_escape(app: &AppHandle) {
    let Ok(esc) = Shortcut::from_str("Escape") else {
        return;
    };
    let gs = app.global_shortcut();
    if gs.is_registered(esc) {
        return;
    }
    if gs
        .on_shortcut(esc, |_app, _, event| {
            if event.state == ShortcutState::Pressed {
                snip::cancel_active_snip();
            }
        })
        .is_ok()
    {
        app.state::<AppState>()
            .snip_escape_registered
            .store(true, Ordering::SeqCst);
    }
}

pub(crate) fn unregister_snip_escape(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !state.snip_escape_registered.swap(false, Ordering::SeqCst) {
        return;
    }
    if let Ok(esc) = Shortcut::from_str("Escape") {
        let _ = app.global_shortcut().unregister(esc);
    }
}

fn toggle_main_visibility(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Some(main_win) = app.get_webview_window("main") else {
        return;
    };
    if main_win.is_visible().unwrap_or(false) {
        let _ = set_shortcuts_suspended(app, false);
        let _ = stealth::hide_window(&main_win);
    } else {
        let interactive = state.interactive.load(Ordering::SeqCst);
        let _ = stealth::show_window_no_activate(&main_win, interactive);
    }
}

fn set_tray_visibility(app: &AppHandle, visible: bool) -> Result<bool, String> {
    let tray = app
        .tray_by_id(TRAY_ID)
        .ok_or_else(|| "tray icon not found".to_string())?;
    tray.set_visible(visible)
        .map_err(|e| format!("set tray visibility failed: {e}"))?;
    app.state::<AppState>()
        .tray_visible
        .store(visible, Ordering::SeqCst);
    Ok(visible)
}

fn toggle_tray_visibility(app: &AppHandle) -> Result<bool, String> {
    let next = !app.state::<AppState>().tray_visible.load(Ordering::SeqCst);
    set_tray_visibility(app, next)
}

fn toggle_mode_inner(app: &AppHandle) -> Result<String, String> {
    let state = app.state::<AppState>();
    let next = !state.interactive.load(Ordering::SeqCst);

    if let Some(main_win) = app.get_webview_window("main") {
        stealth::apply_mode(&main_win, next)?;
        if next {
            let _ = stealth::focus_window(&main_win);
        }
    }
    if !next {
        let _ = set_shortcuts_suspended(app, false);
    }
    state.interactive.store(next, Ordering::SeqCst);
    let label = if next { "interactive" } else { "stealth" }.to_string();
    let _ = app.emit("mode-changed", &label);
    emit_ui_state(app);
    Ok(label)
}

fn trigger_full_capture(app: &AppHandle) {
    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        match capture::capture_full_active_monitor_base64() {
            Ok(b64) => ai::start_stateless_stream(app_handle, b64),
            Err(err) => set_ui_error(&app_handle, err),
        }
    });
}

fn trigger_region_snip(app: &AppHandle) {
    let gen = snip::begin_snip_session();
    let app_handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !snip::is_snip_session_current(gen) {
            return;
        }
        match capture::capture_active_monitor_raw() {
            Ok(pending) => {
                if !snip::is_snip_session_current(gen) {
                    return;
                }
                if let Err(err) = snip::open_snip_overlay(app_handle.clone(), pending, gen) {
                    set_ui_error(&app_handle, err);
                }
            }
            Err(err) => {
                if snip::is_snip_session_current(gen) {
                    set_ui_error(&app_handle, err);
                }
            }
        }
    });
}

#[derive(Clone, Copy)]
enum ShortcutAction {
    FullCapture,
    RegionSnip,
    ToggleVisibility,
    ToggleMode,
    ScrollUp,
    ScrollDown,
    CancelClear,
    ToggleTray,
}

fn hotkey_entries(hotkeys: &HotkeyConfig) -> [(ShortcutAction, &'static str, &str); 8] {
    [
        (ShortcutAction::FullCapture, "Full Capture", &hotkeys.capture_full),
        (ShortcutAction::RegionSnip, "Region Snip", &hotkeys.capture_snip),
        (
            ShortcutAction::ToggleVisibility,
            "Show / Hide",
            &hotkeys.toggle_visibility,
        ),
        (ShortcutAction::ToggleMode, "Toggle Mode", &hotkeys.toggle_mode),
        (ShortcutAction::ScrollUp, "Scroll Up", &hotkeys.scroll_up),
        (ShortcutAction::ScrollDown, "Scroll Down", &hotkeys.scroll_down),
        (ShortcutAction::CancelClear, "Cancel / Clear", &hotkeys.cancel_clear),
        (ShortcutAction::ToggleTray, "Show / Hide Tray", &hotkeys.toggle_tray),
    ]
}

fn validate_hotkeys(
    hotkeys: &HotkeyConfig,
) -> Result<Vec<(ShortcutAction, &'static str, Shortcut)>, String> {
    let mut parsed = Vec::with_capacity(8);
    let mut seen: HashMap<u32, &'static str> = HashMap::with_capacity(8);
    for (action, label, raw) in hotkey_entries(hotkeys) {
        let shortcut = parse_shortcut(raw, label)?;
        if let Some(prev) = seen.insert(shortcut.id(), label) {
            return Err(format!("duplicate shortcut '{raw}' for {label} and {prev}"));
        }
        parsed.push((action, label, shortcut));
    }
    Ok(parsed)
}

fn set_hotkey_field(hotkeys: &mut HotkeyConfig, action: ShortcutAction, value: String) {
    match action {
        ShortcutAction::FullCapture => hotkeys.capture_full = value,
        ShortcutAction::RegionSnip => hotkeys.capture_snip = value,
        ShortcutAction::ToggleVisibility => hotkeys.toggle_visibility = value,
        ShortcutAction::ToggleMode => hotkeys.toggle_mode = value,
        ShortcutAction::ScrollUp => hotkeys.scroll_up = value,
        ShortcutAction::ScrollDown => hotkeys.scroll_down = value,
        ShortcutAction::CancelClear => hotkeys.cancel_clear = value,
        ShortcutAction::ToggleTray => hotkeys.toggle_tray = value,
    }
}

fn is_already_registered_err(err: &str) -> bool {
    err.to_ascii_lowercase().contains("already registered")
}

fn format_register_error(label: &str, raw: &str, raw_err: &str) -> String {
    if is_already_registered_err(raw_err) {
        format!("Shortcut for {label} ({raw}) is already used by another app")
    } else {
        format!("Could not register shortcut for {label} ({raw}): {raw_err}")
    }
}

fn fallback_candidates(raw: &str) -> Vec<String> {
    let key = raw.rsplit('+').next().unwrap_or(raw).trim();
    if key.is_empty() {
        return Vec::new();
    }
    let mut cands = vec![format!("Alt+Shift+{key}"), format!("Ctrl+Alt+Shift+{key}")];
    match key.to_ascii_lowercase().as_str() {
        "up" | "arrowup" => {
            cands.push("Ctrl+Alt+PageUp".into());
            cands.push("Alt+Shift+PageUp".into());
        }
        "down" | "arrowdown" => {
            cands.push("Ctrl+Alt+PageDown".into());
            cands.push("Alt+Shift+PageDown".into());
        }
        _ => {}
    }
    cands
}

fn resolve_and_register_startup<F>(
    hotkeys: &HotkeyConfig,
    mut try_register: F,
) -> (HotkeyConfig, Option<String>)
where
    F: FnMut(ShortcutAction, &'static str, &str, Shortcut) -> Result<(), (bool, String)>,
{
    let mut active = hotkeys.clone();
    let mut errors = Vec::new();
    let mut reserved = std::collections::HashSet::with_capacity(8);
    for (action, label, raw) in hotkey_entries(hotkeys) {
        let _ = action;
        if let Ok(sc) = parse_shortcut(raw, label) {
            reserved.insert(sc.id());
        }
    }

    let mut seen: HashMap<u32, &'static str> = HashMap::with_capacity(8);
    for (action, label, raw) in hotkey_entries(hotkeys) {
        let shortcut = match parse_shortcut(raw, label) {
            Ok(sc) => sc,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if let Some(prev) = seen.insert(shortcut.id(), label) {
            errors.push(format!("duplicate shortcut '{raw}' for {label} and {prev}"));
            continue;
        }
        match try_register(action, label, raw, shortcut) {
            Ok(()) => {}
            Err((true, first_err)) => {
                let mut resolved = false;
                for cand in fallback_candidates(raw) {
                    let Ok(fb) = parse_shortcut(&cand, label) else {
                        continue;
                    };
                    if reserved.contains(&fb.id()) || seen.contains_key(&fb.id()) {
                        continue;
                    }
                    if try_register(action, label, &cand, fb).is_ok() {
                        reserved.insert(fb.id());
                        seen.insert(fb.id(), label);
                        set_hotkey_field(&mut active, action, cand);
                        resolved = true;
                        break;
                    }
                }
                if !resolved {
                    errors.push(first_err);
                }
            }
            Err((false, err)) => errors.push(err),
        }
    }

    (active, (!errors.is_empty()).then(|| errors.join("\n")))
}

fn register_one_shortcut(
    app: &AppHandle,
    action: ShortcutAction,
    label: &str,
    raw: &str,
    shortcut: Shortcut,
) -> Result<(), (bool, String)> {
    let gs = app.global_shortcut();
    let res = match action {
        ShortcutAction::FullCapture => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                trigger_full_capture(app);
            }
        }),
        ShortcutAction::RegionSnip => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                trigger_region_snip(app);
            }
        }),
        ShortcutAction::ToggleVisibility => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                toggle_main_visibility(app);
            }
        }),
        ShortcutAction::ToggleMode => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                let _ = toggle_mode_inner(app);
            }
        }),
        ShortcutAction::ScrollUp => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                let _ = app.emit("scroll-overlay", "up");
            }
        }),
        ShortcutAction::ScrollDown => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                let _ = app.emit("scroll-overlay", "down");
            }
        }),
        ShortcutAction::CancelClear => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                snip::cancel_active_snip();
                ai::cancel_active_stream(app, true);
            }
        }),
        ShortcutAction::ToggleTray => gs.on_shortcut(shortcut, |app, _, event| {
            if event.state == ShortcutState::Pressed {
                let _ = toggle_tray_visibility(app);
            }
        }),
    };
    res.map_err(|e| {
        let raw_err = e.to_string();
        (
            is_already_registered_err(&raw_err),
            format_register_error(label, raw, &raw_err),
        )
    })
}

fn register_shortcuts(app: &AppHandle, hotkeys: &HotkeyConfig) -> Result<(), String> {
    let parsed = validate_hotkeys(hotkeys)?;

    let gs = app.global_shortcut();
    gs.unregister_all()
        .map_err(|e| format!("unregister_all shortcuts failed: {e}"))?;
    app.state::<AppState>()
        .snip_escape_registered
        .store(false, Ordering::SeqCst);

    for (action, label, shortcut) in parsed {
        let raw = hotkey_entries(hotkeys)
            .into_iter()
            .find(|(a, _, _)| std::mem::discriminant(a) == std::mem::discriminant(&action))
            .map(|(_, _, r)| r)
            .unwrap_or("");
        register_one_shortcut(app, action, label, raw, shortcut).map_err(|(_, msg)| msg)?;
    }

    let state = app.state::<AppState>();
    if let Ok(mut active) = state.active_hotkeys.lock() {
        *active = hotkeys.clone();
    }
    state.shortcuts_suspended.store(false, Ordering::SeqCst);
    Ok(())
}

fn set_shortcuts_suspended(app: &AppHandle, active: bool) -> Result<(), String> {
    let state = app.state::<AppState>();
    if active {
        if state.shortcuts_suspended.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        if let Err(e) = app.global_shortcut().unregister_all() {
            state.shortcuts_suspended.store(false, Ordering::SeqCst);
            return Err(format!("unregister_all shortcuts failed: {e}"));
        }
        state.snip_escape_registered.store(false, Ordering::SeqCst);
        Ok(())
    } else {
        if !state.shortcuts_suspended.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        let hotkeys = state
            .active_hotkeys
            .lock()
            .map(|h| h.clone())
            .unwrap_or_else(|_| {
                state
                    .settings
                    .lock()
                    .map(|s| s.hotkeys.clone())
                    .unwrap_or_default()
            });
        if let Some(err) = register_shortcuts_startup(app, &hotkeys) {
            return Err(err);
        }
        Ok(())
    }
}

#[tauri::command]
fn ui_hotkey_capture(app: AppHandle, active: bool) -> Result<(), String> {
    set_shortcuts_suspended(&app, active)
}

fn register_shortcuts_startup(app: &AppHandle, hotkeys: &HotkeyConfig) -> Option<String> {
    let mut prefix_err = None;
    let gs = app.global_shortcut();
    if let Err(e) = gs.unregister_all() {
        prefix_err = Some(format!("unregister_all shortcuts failed: {e}"));
    }
    let state = app.state::<AppState>();
    state.snip_escape_registered.store(false, Ordering::SeqCst);
    state.shortcuts_suspended.store(false, Ordering::SeqCst);

    let (active, err) = resolve_and_register_startup(hotkeys, |action, label, raw, sc| {
        register_one_shortcut(app, action, label, raw, sc)
    });
    if let Ok(mut guard) = state.active_hotkeys.lock() {
        *guard = active;
    }

    match (prefix_err, err) {
        (Some(p), Some(e)) => Some(format!("{p}\n{e}")),
        (Some(p), None) => Some(p),
        (None, Some(e)) => Some(e),
        (None, None) => None,
    }
}

fn validate_sync_base_url(base_url: &str, quiet: bool) -> Result<&str, String> {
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

async fn run_models_sync(
    app: &AppHandle,
    base_url: String,
    provider: String,
    model: String,
    preferred_effort: String,
    quiet: bool,
    api_key: Option<String>,
) -> ui::ModelsSyncPayload {
    let state = app.state::<AppState>();
    let my_gen = state.sync_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let valid_url = match validate_sync_base_url(&base_url, quiet) {
        Ok(url) => url.to_string(),
        Err(hint) => {
            if state.sync_gen.load(Ordering::SeqCst) == my_gen {
                if let Ok(mut guard) = state.discovered_efforts.lock() {
                    guard.clear();
                }
            }
            let efforts = settings::resolve_effort_options(
                &provider,
                &model,
                &preferred_effort,
                &HashMap::new(),
            );
            return ui::ModelsSyncPayload {
                stale: false,
                datalist_html: String::new(),
                effort_options_html: ui::render_effort_options_html(&efforts),
                selected_effort: efforts.selected,
                hint,
            };
        }
    };
    let resolved_key = match api_key {
        Some(k) if !k.trim().is_empty() => k,
        _ => settings::get_api_key_for_provider(&provider).unwrap_or_default(),
    };

    let fetch_res = ai::fetch_provider_models(&valid_url, &resolved_key).await;
    if state.sync_gen.load(Ordering::SeqCst) != my_gen {
        return ui::ModelsSyncPayload {
            stale: true,
            datalist_html: String::new(),
            effort_options_html: String::new(),
            selected_effort: String::new(),
            hint: String::new(),
        };
    }

    match fetch_res {
        Ok(info) => {
            let efforts = settings::resolve_effort_options(
                &provider,
                &model,
                &preferred_effort,
                &info.model_efforts,
            );
            let hint = ai::format_models_sync_hint(
                info.models.len(),
                &model,
                efforts.from_api,
                quiet,
                false,
            );
            let datalist_html = ui::render_model_datalist_html(&info.models);
            if let Ok(mut guard) = state.discovered_efforts.lock() {
                *guard = info.model_efforts;
            }
            ui::ModelsSyncPayload {
                stale: false,
                datalist_html,
                effort_options_html: ui::render_effort_options_html(&efforts),
                selected_effort: efforts.selected,
                hint,
            }
        }
        Err(_) => {
            let efforts = match state.discovered_efforts.lock() {
                Ok(guard) => {
                    settings::resolve_effort_options(&provider, &model, &preferred_effort, &guard)
                }
                Err(_) => settings::resolve_effort_options(
                    &provider,
                    &model,
                    &preferred_effort,
                    &HashMap::new(),
                ),
            };
            let hint = ai::format_models_sync_hint(0, &model, false, quiet, true);
            ui::ModelsSyncPayload {
                stale: false,
                datalist_html: String::new(),
                effort_options_html: ui::render_effort_options_html(&efforts),
                selected_effort: efforts.selected,
                hint,
            }
        }
    }
}

fn spawn_quiet_models_sync(
    app: AppHandle,
    base_url: String,
    provider: String,
    model: String,
    preferred_effort: String,
    api_key: Option<String>,
) {
    tauri::async_runtime::spawn(async move {
        let payload = run_models_sync(
            &app,
            base_url,
            provider,
            model,
            preferred_effort,
            true,
            api_key,
        )
        .await;
        if !payload.stale {
            let _ = app.emit("models-synced", payload);
        }
    });
}

#[tauri::command]
fn ui_bootstrap(app: AppHandle, state: tauri::State<'_, AppState>) -> ui::UiBootstrapPayload {
    let mut settings = state
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    if let Ok(active) = state.active_hotkeys.lock() {
        settings.hotkeys = active.clone();
    }
    ui::UiBootstrapPayload {
        css: ui_style::render_css(),
        shell_html: ui::render_shell_html(&settings),
        state: current_ui_snapshot(&app),
    }
}

#[tauri::command]
fn ui_open_settings(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> ui::SettingsOpenPayload {
    let settings = state
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let active_provider = settings::normalize_provider(&settings.provider);
    let spec = settings::provider_spec(&active_provider);

    state.sync_gen.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = state.discovered_efforts.lock() {
        guard.clear();
    }
    let (api_key, key_read_error) = match settings::get_api_key_for_provider(&active_provider) {
        Ok(k) => (k, None),
        Err(err) => (String::new(), Some(err)),
    };
    if let Ok(mut u) = state.ui.lock() {
        u.show_settings = true;
        u.key_read_failed_provider = key_read_error.as_ref().map(|_| active_provider.clone());
    }
    let resolved = settings::resolve_effort_options(
        &active_provider,
        &settings.model,
        &settings.reasoning_effort,
        &HashMap::new(),
    );
    let effort_options_html = ui::render_effort_options_html(&resolved);
    let selected_effort = resolved.selected;
    let opacity = settings::clamp_opacity(settings.opacity);
    let opacity_pct = ui::format_opacity_pct(opacity);
    let hotkey_keys = settings::HOTKEY_SPECS.iter().map(|h| h.key).collect();

    if !settings.base_url.trim().is_empty() {
        spawn_quiet_models_sync(
            app.clone(),
            settings.base_url.clone(),
            active_provider.clone(),
            settings.model.clone(),
            settings.reasoning_effort.clone(),
            (!api_key.trim().is_empty()).then(|| api_key.clone()),
        );
    }

    let active_hotkeys = state
        .active_hotkeys
        .lock()
        .map(|h| h.clone())
        .unwrap_or_else(|_| settings.hotkeys.clone());

    ui::SettingsOpenPayload {
        state: current_ui_snapshot(&app),
        provider: active_provider,
        key_label: spec.key_label.to_string(),
        key_placeholder: spec.key_placeholder.to_string(),
        api_key,
        key_read_error,
        base_url: settings.base_url,
        model: settings.model,
        effort_options_html,
        selected_effort,
        system_prompt: settings.system_prompt,
        opacity,
        opacity_pct,
        hotkeys: active_hotkeys,
        hotkey_keys,
    }
}

#[tauri::command]
fn ui_close_settings(app: AppHandle, state: tauri::State<'_, AppState>) -> ui::UiSnapshot {
    let _ = set_shortcuts_suspended(&app, false);
    if let Ok(mut u) = state.ui.lock() {
        u.show_settings = false;
        u.key_read_failed_provider = None;
    }
    current_ui_snapshot(&app)
}

#[tauri::command]
fn ui_dismiss_error(app: AppHandle, state: tauri::State<'_, AppState>) -> ui::UiSnapshot {
    if let Ok(mut u) = state.ui.lock() {
        u.error = None;
    }
    current_ui_snapshot(&app)
}

#[tauri::command]
fn ui_select_provider(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    provider: String,
    current_model: String,
    current_base_url: String,
) -> ui::ProviderSelectionPayload {
    let plan = settings::plan_provider_switch(&provider, &current_base_url, &current_model);
    let spec = settings::provider_spec(&plan.provider);

    state.sync_gen.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut guard) = state.discovered_efforts.lock() {
        guard.clear();
    }

    let (api_key, key_read_error) = match settings::get_api_key_for_provider(&plan.provider) {
        Ok(k) => (k, None),
        Err(err) => (String::new(), Some(err)),
    };
    if let Ok(mut u) = state.ui.lock() {
        u.key_read_failed_provider = key_read_error.as_ref().map(|_| plan.provider.clone());
    }
    let resolved = settings::resolve_effort_options(
        &plan.provider,
        &plan.effective_model,
        settings::DEFAULT_REASONING_EFFORT,
        &HashMap::new(),
    );

    if plan.should_sync {
        spawn_quiet_models_sync(
            app,
            plan.effective_url,
            plan.provider.clone(),
            plan.effective_model,
            settings::DEFAULT_REASONING_EFFORT.to_string(),
            (!api_key.trim().is_empty()).then(|| api_key.clone()),
        );
    }

    ui::ProviderSelectionPayload {
        provider: plan.provider,
        key_label: spec.key_label.to_string(),
        key_placeholder: spec.key_placeholder.to_string(),
        api_key,
        key_read_error,
        base_url: plan.base_url,
        model: plan.model,
        effort_options_html: ui::render_effort_options_html(&resolved),
        selected_effort: resolved.selected,
    }
}

#[tauri::command]
fn ui_resolve_efforts(
    state: tauri::State<'_, AppState>,
    provider: String,
    model: String,
    preferred: String,
) -> ui::EffortHtmlPayload {
    let resolved = match state.discovered_efforts.lock() {
        Ok(map) => settings::resolve_effort_options(&provider, &model, &preferred, &map),
        Err(_) => settings::resolve_effort_options(&provider, &model, &preferred, &HashMap::new()),
    };
    ui::EffortHtmlPayload {
        options_html: ui::render_effort_options_html(&resolved),
        selected: resolved.selected,
    }
}

#[tauri::command]
async fn ui_sync_models(
    app: AppHandle,
    base_url: String,
    provider: String,
    model: String,
    preferred_effort: String,
    api_key: Option<String>,
) -> ui::ModelsSyncPayload {
    run_models_sync(&app, base_url, provider, model, preferred_effort, false, api_key).await
}

fn validate_provider_base_url(provider: &str, base_url: &str) -> Result<(), String> {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        if settings::normalize_provider(provider) == "custom" {
            return Err("Base URL is required for Custom provider".into());
        }
        return Ok(());
    }
    validate_external_url(trimmed).map(|_| ())
}

fn validate_provider_settings(provider: &str, base_url: &str, model: &str) -> Result<(), String> {
    validate_provider_base_url(provider, base_url)?;
    if settings::normalize_provider(provider) == "custom" && model.trim().is_empty() {
        return Err("Model is required for Custom provider".into());
    }
    Ok(())
}

#[tauri::command]
fn ui_save_settings(
    app: AppHandle,
    state: tauri::State<'_, AppState>,
    settings: Settings,
    api_key: Option<String>,
) -> ui::SaveSettingsOutcome {
    if let Err(err) =
        validate_provider_settings(&settings.provider, &settings.base_url, &settings.model)
    {
        let _ = set_shortcuts_suspended(&app, false);
        return ui::SaveSettingsOutcome {
            ok: false,
            state: None,
            open_hotkeys: ui::is_hotkey_error(&err),
            error: Some(err),
        };
    }

    if let Err(err) = validate_hotkeys(&settings.hotkeys) {
        let _ = set_shortcuts_suspended(&app, false);
        return ui::SaveSettingsOutcome {
            ok: false,
            state: None,
            open_hotkeys: ui::is_hotkey_error(&err),
            error: Some(err),
        };
    }

    let old = state
        .settings
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();
    let old_active = state
        .active_hotkeys
        .lock()
        .map(|h| h.clone())
        .unwrap_or_else(|_| old.hotkeys.clone());
    let hotkeys_changed = settings.hotkeys != old_active;

    if hotkeys_changed {
        if let Err(err) = register_shortcuts(&app, &settings.hotkeys) {
            let _ = register_shortcuts_startup(&app, &old_active);
            return ui::SaveSettingsOutcome {
                ok: false,
                state: None,
                open_hotkeys: ui::is_hotkey_error(&err),
                error: Some(err),
            };
        }
    } else if state.shortcuts_suspended.load(Ordering::SeqCst) {
        let _ = set_shortcuts_suspended(&app, false);
    }

    let saved = match settings::save_settings_disk(&settings) {
        Ok(saved) => saved,
        Err(err) => {
            if hotkeys_changed {
                let _ = register_shortcuts_startup(&app, &old_active);
            }
            return ui::SaveSettingsOutcome {
                ok: false,
                state: None,
                open_hotkeys: false,
                error: Some(err),
            };
        }
    };

    let read_failed = state
        .ui
        .lock()
        .ok()
        .and_then(|u| {
            u.key_read_failed_provider
                .as_deref()
                .map(|p| p == saved.provider)
        })
        .unwrap_or(false);
    let key_action = settings::plan_api_key_update(api_key.as_deref(), read_failed);
    let keyring_res = match key_action {
        settings::ApiKeyAction::Keep => Ok(()),
        settings::ApiKeyAction::Set(key) => settings::save_api_key_for_provider(&saved.provider, key),
        settings::ApiKeyAction::Delete => settings::save_api_key_for_provider(&saved.provider, ""),
    };
    if let Err(err) = keyring_res {
        let _ = settings::save_settings_disk(&old);
        if hotkeys_changed {
            let _ = register_shortcuts_startup(&app, &old_active);
        }
        return ui::SaveSettingsOutcome {
            ok: false,
            state: None,
            open_hotkeys: false,
            error: Some(err),
        };
    }

    let has_key = match key_action {
        settings::ApiKeyAction::Set(_) => true,
        settings::ApiKeyAction::Delete => false,
        settings::ApiKeyAction::Keep => match settings::get_api_key_for_provider(&saved.provider) {
            Ok(k) => !k.trim().is_empty(),
            Err(_) => saved.provider == old.provider && state.has_api_key.load(Ordering::SeqCst),
        },
    };
    state.has_api_key.store(has_key, Ordering::SeqCst);

    if let Ok(mut guard) = state.settings.lock() {
        *guard = saved;
    }
    if let Ok(mut u) = state.ui.lock() {
        u.show_settings = false;
        u.error = None;
        u.key_read_failed_provider = None;
    }
    let snap = current_ui_snapshot(&app);
    let _ = app.emit("ui-state", &snap);
    ui::SaveSettingsOutcome {
        ok: true,
        state: Some(snap),
        error: None,
        open_hotkeys: false,
    }
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    stealth::copy_text_to_clipboard(&text)
}

#[tauri::command]
fn copy_last_response(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let md = state
        .ui
        .lock()
        .map(|u| u.last_markdown.clone())
        .map_err(|_| "response buffer unavailable".to_string())?;
    if md.trim().is_empty() {
        return Err("nothing to copy".into());
    }
    stealth::copy_text_to_clipboard(&md)
}

#[tauri::command]
fn trigger_capture_full(app: AppHandle) {
    trigger_full_capture(&app);
}

#[tauri::command]
fn trigger_capture_snip(app: AppHandle) {
    trigger_region_snip(&app);
}

#[tauri::command]
fn retry_last_capture(app: AppHandle) -> Result<(), String> {
    let b64 = app
        .state::<AppState>()
        .last_capture
        .lock()
        .map_err(|_| "capture buffer unavailable".to_string())?
        .clone()
        .ok_or_else(|| "No previous capture to retry".to_string())?;
    tauri::async_runtime::spawn_blocking(move || ai::start_stateless_stream(app, b64));
    Ok(())
}

#[tauri::command]
fn default_hotkeys() -> HotkeyConfig {
    HotkeyConfig::default()
}

#[tauri::command]
fn cancel_stream(app: AppHandle, clear: Option<bool>) {
    if clear.unwrap_or(false) {
        ai::cancel_active_stream(&app, true);
    } else {
        ai::cancel_active_stream(&app, false);
        set_stream_finished(&app);
    }
}

#[tauri::command]
fn toggle_interactive_mode(app: AppHandle) -> Result<String, String> {
    toggle_mode_inner(&app)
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

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let valid = validate_external_url(&url)?;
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let initial_settings = settings::load_settings_disk();
    let initial_hotkeys = initial_settings.hotkeys.clone();
    let initial_has_key = settings::get_api_key_for_provider(&initial_settings.provider)
        .map(|k| !k.trim().is_empty())
        .unwrap_or(false);

    let builder = tauri::Builder::default()
        .manage(AppState {
            settings: Mutex::new(initial_settings),
            active_hotkeys: Mutex::new(initial_hotkeys.clone()),
            interactive: AtomicBool::new(false),
            active_stream: Mutex::new(None),
            stream_gen: AtomicU64::new(0),
            snip_escape_registered: AtomicBool::new(false),
            shortcuts_suspended: AtomicBool::new(false),
            tray_visible: AtomicBool::new(true),
            discovered_efforts: Mutex::new(HashMap::new()),
            sync_gen: AtomicU64::new(0),
            ui: Mutex::new(ui::UiState::default()),
            has_api_key: AtomicBool::new(initial_has_key),
            last_capture: Mutex::new(None),
        })
        .plugin(tauri_plugin_global_shortcut::Builder::new().build());

    #[cfg(debug_assertions)]
    let builder = builder.plugin(tauri_plugin_mcp_bridge::init());

    let builder = builder
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::ScaleFactorChanged { .. } => {
                let app = window.app_handle().clone();
                let label = window.label().to_string();
                let _ = app.clone().run_on_main_thread(move || {
                    if label == "main" {
                        if let Some(win) = app.get_webview_window("main") {
                            let interactive =
                                app.state::<AppState>().interactive.load(Ordering::SeqCst);
                            let _ = stealth::apply_mode(&win, interactive);
                        }
                    }
                });
            }
            tauri::WindowEvent::Focused(false)
                if window.label() == "main"
                    && window
                        .app_handle()
                        .state::<AppState>()
                        .shortcuts_suspended
                        .load(Ordering::SeqCst) =>
            {
                let app = window.app_handle().clone();
                let _ = app.clone().run_on_main_thread(move || {
                    let _ = set_shortcuts_suspended(&app, false);
                });
            }
            _ => {}
        })
        .setup(move |app| {
            let handle = app.handle();

            if let Some(main_win) = app.get_webview_window("main") {
                stealth::show_window_no_activate(&main_win, false)?;
            }

            let show_hide =
                MenuItemBuilder::with_id("show_hide", "Show / Hide").build(app)?;
            let toggle_mode =
                MenuItemBuilder::with_id("toggle_mode", "Toggle Stealth / Interactive")
                    .build(app)?;
            let hide_tray =
                MenuItemBuilder::with_id("hide_tray", "Hide Tray Icon").build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
            let menu = MenuBuilder::new(app)
                .items(&[&show_hide, &toggle_mode, &hide_tray, &quit])
                .build()?;

            let mut tray_builder = TrayIconBuilder::with_id(TRAY_ID)
                .menu(&menu)
                .tooltip("Mark")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "show_hide" => toggle_main_visibility(app),
                    "toggle_mode" => {
                        let _ = toggle_mode_inner(app);
                    }
                    "hide_tray" => {
                        let _ = set_tray_visibility(app, false);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_main_visibility(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            tray_builder.build(app)?;

            if let Some(err) = register_shortcuts_startup(handle, &initial_hotkeys) {
                set_ui_error(handle, err);
            }

            std::thread::spawn(markdown::warm_up);

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ui_bootstrap,
            ui_open_settings,
            ui_close_settings,
            ui_hotkey_capture,
            ui_dismiss_error,
            ui_select_provider,
            ui_resolve_efforts,
            ui_sync_models,
            ui_save_settings,
            copy_text,
            copy_last_response,
            trigger_capture_full,
            trigger_capture_snip,
            retry_last_capture,
            default_hotkeys,
            cancel_stream,
            toggle_interactive_mode,
            open_external_url,
        ]);

    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(debug_assertions)]
    {
        context.config_mut().app.security.csp = None;
    }

    builder
        .run(context)
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkeys_parse_cleanly() {
        let cfg = HotkeyConfig::default();
        let mut seen = std::collections::HashSet::new();
        for (name, key) in [
            ("capture_full", &cfg.capture_full),
            ("capture_snip", &cfg.capture_snip),
            ("toggle_visibility", &cfg.toggle_visibility),
            ("toggle_mode", &cfg.toggle_mode),
            ("scroll_up", &cfg.scroll_up),
            ("scroll_down", &cfg.scroll_down),
            ("cancel_clear", &cfg.cancel_clear),
            ("toggle_tray", &cfg.toggle_tray),
        ] {
            let parsed = parse_shortcut(key, name).unwrap();
            seen.insert(parsed.id());
        }
        assert_eq!(seen.len(), 8);
    }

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
            validate_external_url("Http://localhost:11434/v1").unwrap(),
            "Http://localhost:11434/v1"
        );
        assert_eq!(
            validate_external_url("http://[::1]:8080/v1").unwrap(),
            "http://[::1]:8080/v1"
        );
        assert_eq!(
            validate_external_url("http://localhost:8080").unwrap(),
            "http://localhost:8080"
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
            "https://:8080/v1",
            "https://user@",
            "https://user@:8080",
            "https://[]",
            "https://example.com:abc",
            "https://example.com:99999",
            "https://\\bad",
        ] {
            assert!(
                validate_external_url(bad).is_err(),
                "expected invalid URL '{bad}' to be rejected"
            );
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
        assert_eq!(validate_sync_base_url("https://?a=1", true).unwrap_err(), "");
        assert!(validate_sync_base_url("https://:8080", false)
            .unwrap_err()
            .contains("Invalid Base URL"));
        assert_eq!(
            validate_sync_base_url(" HTTPS://Example.COM/v1 ", false).unwrap(),
            "HTTPS://Example.COM/v1"
        );
    }

    #[test]
    fn validate_provider_base_url_rejects_blank_custom_and_invalid_urls() {
        for (provider, url) in [("custom", ""), ("custom", "   "), (" CUSTOM ", "")] {
            let err = validate_provider_base_url(provider, url).unwrap_err();
            assert!(!ui::is_hotkey_error(&err));
        }
        assert!(validate_provider_base_url("custom", "javascript:alert(1)").is_err());
        assert!(validate_provider_base_url("hexide", "ftp://bad").is_err());

        for (provider, url) in [
            ("custom", "https://api.example.com/v1"),
            ("custom", "http://localhost:11434/v1"),
            ("hexide", ""),
            ("eide", "  "),
            ("coarena", ""),
        ] {
            assert!(
                validate_provider_base_url(provider, url).is_ok(),
                "expected ok for ({provider}, '{url}')"
            );
        }
    }

    #[test]
    fn validate_provider_settings_rejects_blank_custom_model() {
        for (provider, model) in [("custom", ""), ("custom", "   "), (" CUSTOM ", "\t\n")] {
            let err =
                validate_provider_settings(provider, "https://my.local/v1", model).unwrap_err();
            assert!(!ui::is_hotkey_error(&err));
            assert!(err.contains("Model"), "unexpected error: {err}");
        }
        assert!(
            validate_provider_settings("custom", "https://my.local/v1", "local-vlm").is_ok()
        );
        for provider in ["hexide", "eide", "coarena"] {
            assert!(validate_provider_settings(provider, "", "").is_ok());
        }
    }

    #[test]
    fn validate_hotkeys_rejects_duplicates_and_invalid_syntax() {
        let dup = HotkeyConfig {
            toggle_tray: HotkeyConfig::default().capture_full,
            ..Default::default()
        };
        let err = validate_hotkeys(&dup).err().unwrap();
        assert!(err.contains("duplicate shortcut"));
        assert!(err.contains("Show / Hide Tray"));
        assert!(err.contains("Full Capture"));

        let bad = HotkeyConfig {
            cancel_clear: "NotARealKey+++".into(),
            ..Default::default()
        };
        let err_bad = validate_hotkeys(&bad).err().unwrap();
        assert!(err_bad.contains("Cancel / Clear"));
    }

    #[test]
    fn format_register_error_hides_raw_hotkey_debug_and_matches_is_hotkey_error() {
        let occupied = format_register_error(
            "Full Capture",
            "Ctrl+Alt+S",
            "HotKey already registered: HotKey { mods: Modifiers(ALT | CONTROL), key: KeyS, id: 589861 }",
        );
        assert_eq!(
            occupied,
            "Shortcut for Full Capture (Ctrl+Alt+S) is already used by another app"
        );
        assert!(ui::is_hotkey_error(&occupied));
        assert!(!occupied.contains("589861"));
        assert!(!occupied.contains("Modifiers("));

        let other = format_register_error("Scroll Up", "Ctrl+Alt+Up", "OS error 5");
        assert!(other.contains("Could not register shortcut for Scroll Up (Ctrl+Alt+Up): OS error 5"));
        assert!(ui::is_hotkey_error(&other));
    }

    #[test]
    fn resolve_startup_shortcuts_falls_back_cleanly_and_avoids_reserved() {
        let cfg = HotkeyConfig::default();
        let (active, err) = resolve_and_register_startup(&cfg, |_action, label, raw, _sc| {
            if matches!(raw, "Ctrl+Alt+S" | "Ctrl+Alt+Up" | "Ctrl+Alt+Down") {
                Err((
                    true,
                    format_register_error(label, raw, "HotKey already registered"),
                ))
            } else {
                Ok(())
            }
        });
        assert!(err.is_none(), "expected clean fallback, got {err:?}");
        assert_eq!(active.capture_full, "Alt+Shift+S");
        assert_eq!(active.scroll_up, "Alt+Shift+Up");
        assert_eq!(active.scroll_down, "Alt+Shift+Down");
        assert_eq!(active.capture_snip, "Ctrl+Alt+A");

        // Ensure fallback skips a combo already reserved by another configured Mark shortcut.
        let cfg_reserved = HotkeyConfig {
            toggle_tray: "Alt+Shift+S".into(),
            ..Default::default()
        };
        let (active2, err2) =
            resolve_and_register_startup(&cfg_reserved, |_action, label, raw, _sc| {
                if raw == "Ctrl+Alt+S" {
                    Err((
                        true,
                        format_register_error(label, raw, "HotKey already registered"),
                    ))
                } else {
                    Ok(())
                }
            });
        assert!(err2.is_none());
        assert_eq!(active2.capture_full, "Ctrl+Alt+Shift+S");
        assert_eq!(active2.toggle_tray, "Alt+Shift+S");

        // When every fallback is occupied, surface the clean formatted error.
        let (active3, err3) = resolve_and_register_startup(&cfg, |_action, label, raw, _sc| {
            if label == "Full Capture" {
                Err((
                    true,
                    format_register_error(label, raw, "HotKey already registered"),
                ))
            } else {
                Ok(())
            }
        });
        assert_eq!(active3.capture_full, "Ctrl+Alt+S");
        let msg = err3.unwrap();
        assert_eq!(
            msg,
            "Shortcut for Full Capture (Ctrl+Alt+S) is already used by another app"
        );
    }

    #[test]
    fn clear_capture_and_ui_wipes_ram_while_stop_keeps_capture() {
        let last_capture = Mutex::new(Some("base64-secret-screenshot".to_string()));
        let ui = Mutex::new(ui::UiState {
            streaming: true,
            has_output: true,
            has_capture: true,
            reasoning_chars: 120,
            error: Some("err".into()),
            last_markdown: "partial".into(),
            ..Default::default()
        });

        // Simulate Stop (clear: false): streaming flips false, capture remains.
        ui.lock().unwrap().streaming = false;
        assert!(last_capture.lock().unwrap().is_some());
        assert!(ui.lock().unwrap().has_capture);

        // Simulate Clear (clear: true): both RAM buffer and UI capture flag are wiped.
        clear_capture_and_ui(&last_capture, &ui);
        assert!(last_capture.lock().unwrap().is_none());
        let u = ui.lock().unwrap();
        assert!(!u.has_capture);
        assert!(!u.has_output);
        assert!(!u.streaming);
        assert_eq!(u.reasoning_chars, 0);
        assert!(u.error.is_none());
        assert!(u.last_markdown.is_empty());
    }

    #[test]
    fn validate_hotkeys_rejects_bare_keys_except_function_keys() {
        for bare in ["A", "Enter", "Space", "Up", "1", "Escape"] {
            let cfg = HotkeyConfig {
                capture_full: bare.into(),
                ..Default::default()
            };
            let err = validate_hotkeys(&cfg).err().unwrap_or_else(|| {
                panic!("expected bare hotkey '{bare}' to be rejected")
            });
            assert!(ui::is_hotkey_error(&err));
            assert!(err.contains("modifier"));
        }

        for fn_key in ["F1", "F12", "F24"] {
            let cfg = HotkeyConfig {
                capture_full: fn_key.into(),
                ..Default::default()
            };
            assert!(
                validate_hotkeys(&cfg).is_ok(),
                "expected function key '{fn_key}' to be accepted"
            );
        }

        for combo in ["Shift+A", "Ctrl+Space", "Alt+Enter", "Super+1"] {
            let cfg = HotkeyConfig {
                capture_full: combo.into(),
                ..Default::default()
            };
            assert!(
                validate_hotkeys(&cfg).is_ok(),
                "expected modified combo '{combo}' to be accepted"
            );
        }
    }
}
