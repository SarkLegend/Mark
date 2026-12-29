use crate::settings::HotkeyConfig;
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::HWND;

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

pub const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
pub const SNIP_ESCAPE_ID: i32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ShortcutAction {
    FullCapture = 1,
    RegionSnip = 2,
    ToggleVisibility = 3,
    ToggleMode = 4,
    ScrollUp = 5,
    ScrollDown = 6,
    CancelClear = 7,
    ToggleTray = 8,
    CopyAll = 10,
    AnalyzeClipboard = 11,
}

impl ShortcutAction {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::FullCapture),
            2 => Some(Self::RegionSnip),
            3 => Some(Self::ToggleVisibility),
            4 => Some(Self::ToggleMode),
            5 => Some(Self::ScrollUp),
            6 => Some(Self::ScrollDown),
            7 => Some(Self::CancelClear),
            8 => Some(Self::ToggleTray),
            10 => Some(Self::CopyAll),
            11 => Some(Self::AnalyzeClipboard),
            _ => None,
        }
    }

    pub fn id(self) -> i32 {
        self as i32
    }

    pub fn allows_repeat(self) -> bool {
        matches!(self, Self::ScrollUp | Self::ScrollDown)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParsedHotkey {
    pub mods: u32,
    pub vk: u32,
}

pub fn hotkey_entries(hotkeys: &HotkeyConfig) -> [(ShortcutAction, &'static str, &str); 10] {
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
        (ShortcutAction::CopyAll, "Copy Last Answer", &hotkeys.copy_all),
        (
            ShortcutAction::AnalyzeClipboard,
            "Analyze Clipboard",
            &hotkeys.analyze_clipboard,
        ),
    ]
}

pub fn set_hotkey_field(hotkeys: &mut HotkeyConfig, action: ShortcutAction, value: String) {
    match action {
        ShortcutAction::FullCapture => hotkeys.capture_full = value,
        ShortcutAction::RegionSnip => hotkeys.capture_snip = value,
        ShortcutAction::ToggleVisibility => hotkeys.toggle_visibility = value,
        ShortcutAction::ToggleMode => hotkeys.toggle_mode = value,
        ShortcutAction::ScrollUp => hotkeys.scroll_up = value,
        ShortcutAction::ScrollDown => hotkeys.scroll_down = value,
        ShortcutAction::CancelClear => hotkeys.cancel_clear = value,
        ShortcutAction::ToggleTray => hotkeys.toggle_tray = value,
        ShortcutAction::CopyAll => hotkeys.copy_all = value,
        ShortcutAction::AnalyzeClipboard => hotkeys.analyze_clipboard = value,
    }
}

pub fn get_hotkey_field<'a>(hotkeys: &'a HotkeyConfig, key: &str) -> &'a str {
    match key {
        "captureFull" => &hotkeys.capture_full,
        "captureSnip" => &hotkeys.capture_snip,
        "toggleVisibility" => &hotkeys.toggle_visibility,
        "toggleMode" => &hotkeys.toggle_mode,
        "scrollUp" => &hotkeys.scroll_up,
        "scrollDown" => &hotkeys.scroll_down,
        "cancelClear" => &hotkeys.cancel_clear,
        "toggleTray" => &hotkeys.toggle_tray,
        "copyAll" => &hotkeys.copy_all,
        "analyzeClipboard" => &hotkeys.analyze_clipboard,
        _ => "",
    }
}

pub fn set_hotkey_by_key(hotkeys: &mut HotkeyConfig, key: &str, value: String) {
    match key {
        "captureFull" => hotkeys.capture_full = value,
        "captureSnip" => hotkeys.capture_snip = value,
        "toggleVisibility" => hotkeys.toggle_visibility = value,
        "toggleMode" => hotkeys.toggle_mode = value,
        "scrollUp" => hotkeys.scroll_up = value,
        "scrollDown" => hotkeys.scroll_down = value,
        "cancelClear" => hotkeys.cancel_clear = value,
        "toggleTray" => hotkeys.toggle_tray = value,
        "copyAll" => hotkeys.copy_all = value,
        "analyzeClipboard" => hotkeys.analyze_clipboard = value,
        _ => {}
    }
}

fn is_function_vk(vk: u32) -> bool {
    (0x70..=0x87).contains(&vk)
}

fn parse_key_vk(raw_key: &str) -> Option<u32> {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let upper = trimmed.to_ascii_uppercase();
    if upper.len() == 1 {
        let b = upper.as_bytes()[0];
        if b.is_ascii_uppercase() || b.is_ascii_digit() {
            return Some(b as u32);
        }
    }
    if let Some(rest) = upper.strip_prefix("KEY") {
        if rest.len() == 1 && rest.as_bytes()[0].is_ascii_uppercase() {
            return Some(rest.as_bytes()[0] as u32);
        }
    }
    if let Some(rest) = upper.strip_prefix("DIGIT") {
        if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
            return Some(rest.as_bytes()[0] as u32);
        }
    }
    if let Some(rest) = upper.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x6F + n);
            }
        }
    }
    let vk = match upper.as_str() {
        "UP" | "ARROWUP" => 0x26,
        "DOWN" | "ARROWDOWN" => 0x28,
        "LEFT" | "ARROWLEFT" => 0x25,
        "RIGHT" | "ARROWRIGHT" => 0x27,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "HOME" => 0x24,
        "END" => 0x23,
        "INSERT" | "INS" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "BACKSPACE" | "BS" => 0x08,
        "SPACE" => 0x20,
        "ENTER" | "RETURN" => 0x0D,
        "TAB" => 0x09,
        "ESC" | "ESCAPE" => 0x1B,
        "MINUS" | "-" => 0xBD,
        "EQUAL" | "=" => 0xBB,
        "BRACKETLEFT" | "[" => 0xDB,
        "BRACKETRIGHT" | "]" => 0xDD,
        "SEMICOLON" | ";" => 0xBA,
        "QUOTE" | "'" => 0xDE,
        "COMMA" | "," => 0xBC,
        "PERIOD" | "." => 0xBE,
        "SLASH" | "/" => 0xBF,
        "BACKSLASH" | "\\" => 0xDC,
        "BACKQUOTE" | "`" => 0xC0,
        _ => return None,
    };
    Some(vk)
}

pub fn vk_to_key_name(vk: u32) -> Option<String> {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        return Some((vk as u8 as char).to_string());
    }
    if is_function_vk(vk) {
        return Some(format!("F{}", vk - 0x6F));
    }
    let name = match vk {
        0x26 => "Up",
        0x28 => "Down",
        0x25 => "Left",
        0x27 => "Right",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x24 => "Home",
        0x23 => "End",
        0x2D => "Insert",
        0x2E => "Delete",
        0x08 => "Backspace",
        0x20 => "Space",
        0x0D => "Enter",
        0x09 => "Tab",
        0x1B => "Escape",
        0xBD => "Minus",
        0xBB => "Equal",
        0xDB => "BracketLeft",
        0xDD => "BracketRight",
        0xBA => "Semicolon",
        0xDE => "Quote",
        0xBC => "Comma",
        0xBE => "Period",
        0xBF => "Slash",
        0xDC => "Backslash",
        0xC0 => "Backquote",
        _ => return None,
    };
    Some(name.to_string())
}

pub fn combo_from_vk(vk: u32, ctrl: bool, alt: bool, shift: bool, win: bool) -> Option<String> {
    // Ignore standalone modifier key presses.
    if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) {
        return None;
    }
    let key = vk_to_key_name(vk)?;
    let mut parts = Vec::with_capacity(5);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if win {
        parts.push("Super");
    }
    if parts.is_empty() && !is_function_vk(vk) {
        return None;
    }
    parts.push(&key);
    Some(parts.join("+"))
}

pub fn parse_hotkey(raw: &str, label: &str) -> Result<ParsedHotkey, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("invalid shortcut for {label} ('{raw}'): empty"));
    }
    let mut mods = 0u32;
    let mut key_part: Option<&str> = None;
    for part in trimmed.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return Err(format!("invalid shortcut for {label} ('{raw}')"));
        }
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "super" | "win" | "meta" | "os" => mods |= MOD_WIN,
            _ => {
                if key_part.is_some() {
                    return Err(format!(
                        "invalid shortcut for {label} ('{raw}'): multiple keys"
                    ));
                }
                key_part = Some(token);
            }
        }
    }
    let Some(key_str) = key_part else {
        return Err(format!("invalid shortcut for {label} ('{raw}'): missing key"));
    };
    let vk = parse_key_vk(key_str)
        .ok_or_else(|| format!("invalid shortcut for {label} ('{raw}'): unknown key '{key_str}'"))?;
    if mods == 0 && !is_function_vk(vk) {
        return Err(format!(
            "shortcut for {label} ('{raw}') requires a modifier (Ctrl, Alt, Shift, or Super) unless it is F1–F24"
        ));
    }
    Ok(ParsedHotkey { mods, vk })
}

pub fn validate_hotkeys(
    hotkeys: &HotkeyConfig,
) -> Result<Vec<(ShortcutAction, &'static str, ParsedHotkey)>, String> {
    let mut parsed = Vec::with_capacity(10);
    let mut seen: HashMap<ParsedHotkey, &'static str> = HashMap::with_capacity(10);
    for (action, label, raw) in hotkey_entries(hotkeys) {
        let hk = parse_hotkey(raw, label)?;
        if let Some(prev) = seen.insert(hk, label) {
            return Err(format!("duplicate shortcut '{raw}' for {label} and {prev}"));
        }
        parsed.push((action, label, hk));
    }
    Ok(parsed)
}

pub fn format_register_error(label: &str, raw: &str, os_code: u32, raw_err: &str) -> String {
    if os_code == ERROR_HOTKEY_ALREADY_REGISTERED
        || raw_err.to_ascii_lowercase().contains("already registered")
    {
        format!("Shortcut for {label} ({raw}) is already used by another app")
    } else {
        format!("Could not register shortcut for {label} ({raw}): {raw_err}")
    }
}

pub fn fallback_candidates(raw: &str) -> Vec<String> {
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

pub fn resolve_and_register_startup<F>(
    hotkeys: &HotkeyConfig,
    mut try_register: F,
) -> (HotkeyConfig, Option<String>)
where
    F: FnMut(ShortcutAction, &'static str, &str, ParsedHotkey) -> Result<(), (bool, String)>,
{
    let mut active = hotkeys.clone();
    let mut errors = Vec::new();
    let mut reserved = HashSet::with_capacity(10);
    for (_, label, raw) in hotkey_entries(hotkeys) {
        if let Ok(hk) = parse_hotkey(raw, label) {
            reserved.insert(hk);
        }
    }

    let mut seen: HashMap<ParsedHotkey, &'static str> = HashMap::with_capacity(10);
    for (action, label, raw) in hotkey_entries(hotkeys) {
        let hk = match parse_hotkey(raw, label) {
            Ok(hk) => hk,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if let Some(prev) = seen.insert(hk, label) {
            errors.push(format!("duplicate shortcut '{raw}' for {label} and {prev}"));
            continue;
        }
        match try_register(action, label, raw, hk) {
            Ok(()) => {}
            Err((true, first_err)) => {
                let mut resolved = false;
                for cand in fallback_candidates(raw) {
                    let Ok(fb) = parse_hotkey(&cand, label) else {
                        continue;
                    };
                    if reserved.contains(&fb) || seen.contains_key(&fb) {
                        continue;
                    }
                    if try_register(action, label, &cand, fb).is_ok() {
                        reserved.insert(fb);
                        seen.insert(fb, label);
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

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
    };

    pub fn unregister_all(hwnd: HWND) {
        for id in 1..=ShortcutAction::AnalyzeClipboard.id().max(SNIP_ESCAPE_ID) {
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
        }
    }

    fn register_one(
        hwnd: HWND,
        action: ShortcutAction,
        label: &str,
        raw: &str,
        hk: ParsedHotkey,
    ) -> Result<(), (bool, String)> {
        let mods = if action.allows_repeat() {
            hk.mods
        } else {
            hk.mods | MOD_NOREPEAT
        };
        unsafe { RegisterHotKey(Some(hwnd), action.id(), HOT_KEY_MODIFIERS(mods), hk.vk) }.map_err(
            |e| {
                let code = (e.code().0 as u32) & 0xFFFF;
                let msg = e.message();
                let already = code == ERROR_HOTKEY_ALREADY_REGISTERED
                    || msg.to_ascii_lowercase().contains("already registered");
                (already, format_register_error(label, raw, code, &msg))
            },
        )
    }

    pub fn register_shortcuts(hwnd: HWND, hotkeys: &HotkeyConfig) -> Result<(), String> {
        let parsed = validate_hotkeys(hotkeys)?;
        unregister_all(hwnd);
        for (action, label, hk) in parsed {
            let raw = hotkey_entries(hotkeys)
                .into_iter()
                .find(|(a, _, _)| *a == action)
                .map(|(_, _, r)| r)
                .unwrap_or("");
            register_one(hwnd, action, label, raw, hk).map_err(|(_, msg)| msg)?;
        }
        Ok(())
    }

    pub fn register_shortcuts_startup(hwnd: HWND, hotkeys: &HotkeyConfig) -> (HotkeyConfig, Option<String>) {
        unregister_all(hwnd);
        resolve_and_register_startup(hotkeys, |action, label, raw, hk| {
            register_one(hwnd, action, label, raw, hk)
        })
    }

    pub fn register_snip_escape(hwnd: HWND) -> bool {
        unsafe { RegisterHotKey(Some(hwnd), SNIP_ESCAPE_ID, HOT_KEY_MODIFIERS(MOD_NOREPEAT), 0x1B).is_ok() }
    }

    pub fn unregister_snip_escape(hwnd: HWND) {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), SNIP_ESCAPE_ID);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win {
    use super::*;

    pub fn unregister_all(_hwnd: HWND) {}

    pub fn register_shortcuts(_hwnd: HWND, hotkeys: &HotkeyConfig) -> Result<(), String> {
        validate_hotkeys(hotkeys).map(|_| ())
    }

    pub fn register_shortcuts_startup(_hwnd: HWND, hotkeys: &HotkeyConfig) -> (HotkeyConfig, Option<String>) {
        (hotkeys.clone(), None)
    }

    pub fn register_snip_escape(_hwnd: HWND) -> bool {
        false
    }

    pub fn unregister_snip_escape(_hwnd: HWND) {}
}

pub use win::{
    register_shortcuts, register_shortcuts_startup, register_snip_escape, unregister_all,
    unregister_snip_escape,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_hotkeys_parse_cleanly() {
        let mut cfg = HotkeyConfig::default();
        let parsed = validate_hotkeys(&cfg).unwrap();
        assert_eq!(parsed.len(), 10);
        assert!(ShortcutAction::ScrollUp.allows_repeat());
        assert!(ShortcutAction::ScrollDown.allows_repeat());
        assert!(!ShortcutAction::FullCapture.allows_repeat());
        assert_eq!(ShortcutAction::from_id(10), Some(ShortcutAction::CopyAll));
        assert!(!ShortcutAction::CopyAll.allows_repeat());
        assert_eq!(get_hotkey_field(&cfg, "copyAll"), "Ctrl+Alt+C");
        set_hotkey_by_key(&mut cfg, "copyAll", "Ctrl+Shift+C".into());
        assert_eq!(get_hotkey_field(&cfg, "copyAll"), "Ctrl+Shift+C");
        assert_eq!(
            ShortcutAction::from_id(11),
            Some(ShortcutAction::AnalyzeClipboard)
        );
        assert!(!ShortcutAction::AnalyzeClipboard.allows_repeat());
        assert_eq!(get_hotkey_field(&cfg, "analyzeClipboard"), "Ctrl+Alt+V");
        set_hotkey_by_key(&mut cfg, "analyzeClipboard", "Ctrl+Shift+V".into());
        assert_eq!(get_hotkey_field(&cfg, "analyzeClipboard"), "Ctrl+Shift+V");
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
    fn validate_hotkeys_rejects_bare_keys_except_function_keys() {
        for bare in ["A", "Enter", "Space", "Up", "1", "Escape"] {
            let cfg = HotkeyConfig {
                capture_full: bare.into(),
                ..Default::default()
            };
            let err = validate_hotkeys(&cfg)
                .err()
                .unwrap_or_else(|| panic!("expected bare hotkey '{bare}' to be rejected"));
            assert!(err.contains("modifier"));
        }

        for fn_key in ["F1", "F12", "F24"] {
            let cfg = HotkeyConfig {
                capture_full: fn_key.into(),
                ..Default::default()
            };
            assert!(validate_hotkeys(&cfg).is_ok(), "expected {fn_key} accepted");
        }

        for combo in ["Shift+A", "Ctrl+Space", "Alt+Enter", "Super+1"] {
            let cfg = HotkeyConfig {
                capture_full: combo.into(),
                ..Default::default()
            };
            assert!(validate_hotkeys(&cfg).is_ok(), "expected {combo} accepted");
        }
    }

    #[test]
    fn format_register_error_produces_clean_user_message() {
        let occupied = format_register_error(
            "Full Capture",
            "Ctrl+Alt+S",
            ERROR_HOTKEY_ALREADY_REGISTERED,
            "HotKey already registered",
        );
        assert_eq!(
            occupied,
            "Shortcut for Full Capture (Ctrl+Alt+S) is already used by another app"
        );

        let other = format_register_error("Scroll Up", "Ctrl+Alt+Up", 5, "Access denied");
        assert!(other.contains("Could not register shortcut for Scroll Up (Ctrl+Alt+Up): Access denied"));
    }

    #[test]
    fn resolve_startup_shortcuts_falls_back_cleanly_and_avoids_reserved() {
        let cfg = HotkeyConfig::default();
        let (active, err) = resolve_and_register_startup(&cfg, |_action, label, raw, _hk| {
            if matches!(raw, "Ctrl+Alt+S" | "Ctrl+Alt+Up" | "Ctrl+Alt+Down") {
                Err((
                    true,
                    format_register_error(
                        label,
                        raw,
                        ERROR_HOTKEY_ALREADY_REGISTERED,
                        "already registered",
                    ),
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

        let cfg_reserved = HotkeyConfig {
            toggle_tray: "Alt+Shift+S".into(),
            ..Default::default()
        };
        let (active2, err2) =
            resolve_and_register_startup(&cfg_reserved, |_action, label, raw, _hk| {
                if raw == "Ctrl+Alt+S" {
                    Err((
                        true,
                        format_register_error(
                            label,
                            raw,
                            ERROR_HOTKEY_ALREADY_REGISTERED,
                            "already registered",
                        ),
                    ))
                } else {
                    Ok(())
                }
            });
        assert!(err2.is_none());
        assert_eq!(active2.capture_full, "Ctrl+Alt+Shift+S");
        assert_eq!(active2.toggle_tray, "Alt+Shift+S");

        let (active3, err3) = resolve_and_register_startup(&cfg, |_action, label, raw, _hk| {
            if label == "Full Capture" {
                Err((
                    true,
                    format_register_error(
                        label,
                        raw,
                        ERROR_HOTKEY_ALREADY_REGISTERED,
                        "already registered",
                    ),
                ))
            } else {
                Ok(())
            }
        });
        assert_eq!(active3.capture_full, "Ctrl+Alt+S");
        assert_eq!(
            err3.unwrap(),
            "Shortcut for Full Capture (Ctrl+Alt+S) is already used by another app"
        );
    }

    #[test]
    fn combo_from_vk_formats_modified_and_function_keys() {
        assert_eq!(combo_from_vk(0x11, true, false, false, false), None); // VK_CONTROL
        assert_eq!(combo_from_vk(b'S' as u32, false, false, false, false), None);
        assert_eq!(
            combo_from_vk(b'S' as u32, true, true, false, false).as_deref(),
            Some("Ctrl+Alt+S")
        );
        assert_eq!(
            combo_from_vk(0x26, true, true, false, false).as_deref(),
            Some("Ctrl+Alt+Up")
        );
        assert_eq!(
            combo_from_vk(0x74, false, false, false, false).as_deref(),
            Some("F5")
        );
        assert_eq!(
            combo_from_vk(b'S' as u32, false, true, false, false).as_deref(),
            Some("Alt+S")
        );
        assert_eq!(
            combo_from_vk(b'S' as u32, false, true, true, false).as_deref(),
            Some("Alt+Shift+S")
        );
        assert_eq!(
            combo_from_vk(0x79, false, false, false, false).as_deref(),
            Some("F10")
        );
        assert_eq!(
            combo_from_vk(0x73, false, true, false, false).as_deref(),
            Some("Alt+F4")
        );
    }
}
