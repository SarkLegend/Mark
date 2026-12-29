use keyring::{Entry, Error as KeyringError};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const KEYRING_SERVICE: &str = "mark-ai-overlay";
pub const KEYRING_USER_HEXIDE: &str = "hexide-api-key";
pub const KEYRING_USER_EIDE: &str = "eide-api-key";
pub const KEYRING_USER_COARENA: &str = "coarena-api-key";
pub const KEYRING_USER_CUSTOM: &str = "custom-api-key";
pub const DEFAULT_PROVIDER: &str = "hexide";
pub const HEXIDE_BASE_URL: &str = "https://gateway.hexide.fun/v1";
pub const HEXIDE_DEFAULT_MODEL: &str = "deepseek-v4.1-flash-1214";
pub const EIDE_BASE_URL: &str = "https://api.eide.pro/v1";
pub const EIDE_DEFAULT_MODEL: &str = "deepseek-v4.1-flash-1214-uncensored";
pub const COARENA_BASE_URL: &str = "https://coarena.ai/api/v1";
pub const COARENA_DEFAULT_MODEL: &str = "deepseek-v4-1-flash-1017";
pub const DEFAULT_BASE_URL: &str = HEXIDE_BASE_URL;
pub const DEFAULT_MODEL: &str = HEXIDE_DEFAULT_MODEL;
pub const DEFAULT_REASONING_EFFORT: &str = "default";
pub const DEFAULT_SYSTEM_PROMPT: &str = "You are a concise, accurate visual assistant. Analyze the screenshot and provide a direct, well-structured Markdown answer with KaTeX math and fenced code blocks where appropriate.";
pub const DEFAULT_FONT_SCALE: f64 = 1.0;
pub const MIN_FONT_SCALE: f64 = 0.85;
pub const MAX_FONT_SCALE: f64 = 1.30;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub option_label: &'static str,
    pub key_label: &'static str,
    pub base_url: &'static str,
    pub model: &'static str,
    pub key_placeholder: &'static str,
    pub efforts: &'static [&'static str],
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySpec {
    pub key: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EffortOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedEfforts {
    pub options: Vec<EffortOption>,
    pub selected: String,
    pub from_api: bool,
}

const EFFORTS_FULL: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];
const EFFORTS_COARENA: &[&str] = &["none", "low", "medium", "high", "max"];

pub const PROVIDERS: &[ProviderSpec] = &[
    ProviderSpec {
        id: "hexide",
        label: "Hexide",
        option_label: "Hexide",
        key_label: "Hexide API Key",
        base_url: HEXIDE_BASE_URL,
        model: HEXIDE_DEFAULT_MODEL,
        key_placeholder: "sk-hex-...",
        efforts: EFFORTS_FULL,
    },
    ProviderSpec {
        id: "eide",
        label: "eide.pro",
        option_label: "eide.pro",
        key_label: "eide.pro API Key",
        base_url: EIDE_BASE_URL,
        model: EIDE_DEFAULT_MODEL,
        key_placeholder: "prm_...",
        efforts: EFFORTS_FULL,
    },
    ProviderSpec {
        id: "coarena",
        label: "CoArena",
        option_label: "CoArena",
        key_label: "CoArena API Key",
        base_url: COARENA_BASE_URL,
        model: COARENA_DEFAULT_MODEL,
        key_placeholder: "coa_...",
        efforts: EFFORTS_COARENA,
    },
    ProviderSpec {
        id: "custom",
        label: "Custom",
        option_label: "Custom (OpenAI-compatible)",
        key_label: "Custom API Key",
        base_url: "",
        model: "",
        key_placeholder: "sk-...",
        efforts: EFFORTS_FULL,
    },
];

pub const HOTKEY_SPECS: &[HotkeySpec] = &[
    HotkeySpec {
        key: "captureFull",
        label: "Full Monitor Capture",
    },
    HotkeySpec {
        key: "captureSnip",
        label: "Region Snip",
    },
    HotkeySpec {
        key: "toggleVisibility",
        label: "Show / Hide",
    },
    HotkeySpec {
        key: "toggleMode",
        label: "Toggle Mode",
    },
    HotkeySpec {
        key: "scrollUp",
        label: "Scroll Up",
    },
    HotkeySpec {
        key: "scrollDown",
        label: "Scroll Down",
    },
    HotkeySpec {
        key: "cancelClear",
        label: "Cancel / Clear",
    },
    HotkeySpec {
        key: "toggleTray",
        label: "Show / Hide Tray",
    },
    HotkeySpec {
        key: "copyAll",
        label: "Copy Last Answer",
    },
    HotkeySpec {
        key: "analyzeClipboard",
        label: "Analyze Clipboard",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct HotkeyConfig {
    pub capture_full: String,
    pub capture_snip: String,
    pub toggle_visibility: String,
    pub toggle_mode: String,
    pub scroll_up: String,
    pub scroll_down: String,
    pub cancel_clear: String,
    pub toggle_tray: String,
    pub copy_all: String,
    pub analyze_clipboard: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            capture_full: "Ctrl+Alt+S".into(),
            capture_snip: "Ctrl+Alt+A".into(),
            toggle_visibility: "Ctrl+Alt+H".into(),
            toggle_mode: "Ctrl+Alt+I".into(),
            scroll_up: "Ctrl+Alt+Up".into(),
            scroll_down: "Ctrl+Alt+Down".into(),
            cancel_clear: "Ctrl+Alt+X".into(),
            toggle_tray: "Ctrl+Alt+T".into(),
            copy_all: "Ctrl+Alt+C".into(),
            analyze_clipboard: "Ctrl+Alt+V".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptPreset {
    pub name: String,
    pub prompt: String,
}

pub const DEFAULT_PRESETS: &[(&str, &str)] = &[
    (
        "Concise",
        "Answer as briefly as possible: the direct answer first, then at most a few short bullet points. Use Markdown.",
    ),
    (
        "Code / Solve",
        "Solve the problem shown. Give the final answer or working code first (fenced code blocks, KaTeX for math), then a short explanation.",
    ),
    (
        "Translate",
        "Translate the content into English; if it is already English, translate it into Russian. Output only the translation, preserving formatting.",
    ),
    (
        "Explain Error",
        "Explain the error or stack trace: the root cause first, then the exact fix as concrete steps or a code patch. Be concise.",
    ),
];

pub fn default_prompt_presets() -> Vec<PromptPreset> {
    DEFAULT_PRESETS
        .iter()
        .map(|(name, prompt)| PromptPreset {
            name: (*name).into(),
            prompt: (*prompt).into(),
        })
        .collect()
}

pub fn next_preset_index(cur: Option<usize>, count: usize) -> Option<usize> {
    match cur {
        None if count > 0 => Some(0),
        Some(i) if i + 1 < count => Some(i + 1),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ProviderProfile {
    pub model: String,
    pub reasoning_effort: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub reasoning_effort: String,
    pub system_prompt: String,
    pub opacity: f64,
    pub font_scale: f64,
    pub hotkeys: HotkeyConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowBounds>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub provider_profiles: HashMap<String, ProviderProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt_presets: Vec<PromptPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_preset: Option<usize>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: DEFAULT_PROVIDER.into(),
            base_url: DEFAULT_BASE_URL.into(),
            model: DEFAULT_MODEL.into(),
            reasoning_effort: DEFAULT_REASONING_EFFORT.into(),
            system_prompt: DEFAULT_SYSTEM_PROMPT.into(),
            opacity: 0.82,
            font_scale: DEFAULT_FONT_SCALE,
            hotkeys: HotkeyConfig::default(),
            window: None,
            provider_profiles: HashMap::new(),
            prompt_presets: Vec::new(),
            active_preset: None,
        }
    }
}

impl Settings {
    pub fn preset_count(&self) -> usize {
        if self.prompt_presets.is_empty() {
            DEFAULT_PRESETS.len()
        } else {
            self.prompt_presets.len()
        }
    }

    pub fn preset_at(&self, i: usize) -> Option<(&str, &str)> {
        if self.prompt_presets.is_empty() {
            DEFAULT_PRESETS.get(i).copied()
        } else {
            self.prompt_presets
                .get(i)
                .map(|p| (p.name.as_str(), p.prompt.as_str()))
        }
    }

    pub fn active_preset_name(&self) -> &str {
        self.active_preset
            .and_then(|i| self.preset_at(i))
            .map_or("Default", |(name, _)| name)
    }

    pub fn active_system_prompt(&self) -> &str {
        self.active_preset
            .and_then(|i| self.preset_at(i))
            .map_or(self.system_prompt.as_str(), |(_, prompt)| prompt)
    }
}

fn normalize_prompt_presets(s: &mut Settings) {
    if s.prompt_presets.is_empty() {
        if s.active_preset.is_some_and(|i| i >= s.preset_count()) {
            s.active_preset = None;
        }
        return;
    }
    let old_active = s.active_preset;
    let mut new_active = None;
    let mut old_idx = 0usize;
    let mut new_idx = 0usize;
    s.prompt_presets.retain_mut(|p| {
        let idx = old_idx;
        old_idx += 1;
        let name = p.name.trim();
        if name.is_empty() || p.prompt.trim().is_empty() {
            return false;
        }
        if name.len() != p.name.len() {
            p.name = name.to_string();
        }
        if old_active == Some(idx) {
            new_active = Some(new_idx);
        }
        new_idx += 1;
        true
    });
    s.active_preset = new_active;
}

pub fn clamp_window_bounds(
    bounds: WindowBounds,
    work_areas: &[WindowBounds],
    min_w: i32,
    min_h: i32,
) -> Option<WindowBounds> {
    if bounds.width <= 0 || bounds.height <= 0 || work_areas.is_empty() {
        return None;
    }
    let bx0 = bounds.x as i64;
    let by0 = bounds.y as i64;
    let bx1 = bx0 + bounds.width as i64;
    let by1 = by0 + bounds.height as i64;

    let mut best: Option<(i64, WindowBounds)> = None;
    for &wa in work_areas {
        if wa.width <= 0 || wa.height <= 0 {
            continue;
        }
        let wx0 = wa.x as i64;
        let wy0 = wa.y as i64;
        let wx1 = wx0 + wa.width as i64;
        let wy1 = wy0 + wa.height as i64;
        let ix = bx1.min(wx1) - bx0.max(wx0);
        let iy = by1.min(wy1) - by0.max(wy0);
        if ix >= 32 && iy >= 32 {
            let area = ix * iy;
            if best.is_none_or(|(best_area, _)| area > best_area) {
                best = Some((area, wa));
            }
        }
    }

    let (_, wa) = best?;
    let wx0 = wa.x as i64;
    let wy0 = wa.y as i64;
    let wa_w = wa.width as i64;
    let wa_h = wa.height as i64;
    let eff_min_w = (min_w.max(1) as i64).min(wa_w);
    let eff_min_h = (min_h.max(1) as i64).min(wa_h);
    let w = (bounds.width as i64).clamp(eff_min_w, wa_w);
    let h = (bounds.height as i64).clamp(eff_min_h, wa_h);
    let x = bx0.clamp(wx0, wx0 + wa_w - w);
    let y = by0.clamp(wy0, wy0 + wa_h - h);
    Some(WindowBounds {
        x: x as i32,
        y: y as i32,
        width: w as i32,
        height: h as i32,
    })
}

fn normalize_provider_profiles(
    map: HashMap<String, ProviderProfile>,
) -> HashMap<String, ProviderProfile> {
    let mut out = HashMap::with_capacity(map.len());
    for (k, p) in map {
        let key = k.trim().to_ascii_lowercase();
        if !matches!(key.as_str(), "hexide" | "eide" | "coarena" | "custom") {
            continue;
        }
        let model = p.model.trim();
        if model.is_empty() {
            continue;
        }
        out.insert(
            key,
            ProviderProfile {
                model: model.to_string(),
                reasoning_effort: normalize_reasoning_effort(&p.reasoning_effort),
            },
        );
    }
    out
}

pub fn record_provider_profile(
    profiles: &mut HashMap<String, ProviderProfile>,
    provider: &str,
    model: &str,
    reasoning_effort: &str,
) {
    let trimmed = model.trim();
    if trimmed.is_empty() {
        return;
    }
    profiles.insert(
        normalize_provider(provider),
        ProviderProfile {
            model: trimmed.to_string(),
            reasoning_effort: normalize_reasoning_effort(reasoning_effort),
        },
    );
}

pub fn normalize_provider(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "hexide" => "hexide".into(),
        "eide" => "eide".into(),
        "coarena" => "coarena".into(),
        "custom" => "custom".into(),
        _ => DEFAULT_PROVIDER.into(),
    }
}

pub fn infer_provider_from_url(base_url: &str) -> String {
    let lower = base_url.trim().to_ascii_lowercase();
    if lower.contains("hexide.fun") {
        "hexide".into()
    } else if lower.contains("coarena.ai") {
        "coarena".into()
    } else if lower.contains("eide.pro") {
        "eide".into()
    } else if !lower.is_empty() {
        "custom".into()
    } else {
        DEFAULT_PROVIDER.into()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSwitchPlan {
    pub provider: String,
    pub base_url: Option<String>,
    pub model: Option<String>,
    pub effective_url: String,
    pub effective_model: String,
    pub should_sync: bool,
}

pub fn plan_provider_switch(
    provider: &str,
    current_base_url: &str,
    current_model: &str,
) -> ProviderSwitchPlan {
    let next_provider = normalize_provider(provider);
    if next_provider != "custom" {
        let spec = provider_spec(&next_provider);
        return ProviderSwitchPlan {
            provider: next_provider,
            base_url: Some(spec.base_url.to_string()),
            model: Some(spec.model.to_string()),
            effective_url: spec.base_url.to_string(),
            effective_model: spec.model.to_string(),
            should_sync: true,
        };
    }

    let trimmed_url = current_base_url.trim();
    let trimmed_model = current_model.trim();
    let from_builtin = trimmed_url.is_empty() || infer_provider_from_url(trimmed_url) != "custom";
    if from_builtin {
        ProviderSwitchPlan {
            provider: next_provider,
            base_url: Some(String::new()),
            model: Some(String::new()),
            effective_url: String::new(),
            effective_model: String::new(),
            should_sync: false,
        }
    } else {
        ProviderSwitchPlan {
            provider: next_provider,
            base_url: None,
            model: None,
            effective_url: trimmed_url.to_string(),
            effective_model: trimmed_model.to_string(),
            should_sync: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSwitchWithProfile {
    pub plan: ProviderSwitchPlan,
    pub reasoning_effort: String,
    pub restored_from_profile: bool,
}

pub fn plan_provider_switch_with_profiles(
    provider: &str,
    current_base_url: &str,
    current_model: &str,
    profiles: &HashMap<String, ProviderProfile>,
) -> ProviderSwitchWithProfile {
    let mut plan = plan_provider_switch(provider, current_base_url, current_model);
    if let Some(profile) = profiles.get(&plan.provider) {
        let model = profile.model.trim();
        if !model.is_empty() {
            plan.model = Some(model.to_string());
            plan.effective_model = model.to_string();
            return ProviderSwitchWithProfile {
                plan,
                reasoning_effort: normalize_reasoning_effort(&profile.reasoning_effort),
                restored_from_profile: true,
            };
        }
    }
    ProviderSwitchWithProfile {
        plan,
        reasoning_effort: DEFAULT_REASONING_EFFORT.into(),
        restored_from_profile: false,
    }
}

pub fn provider_defaults(provider: &str) -> (&'static str, &'static str) {
    let spec = provider_spec(provider);
    (spec.base_url, spec.model)
}

pub fn provider_display_name(provider: &str) -> &'static str {
    match provider {
        "hexide" => "Hexide",
        "eide" => "eide.pro",
        "coarena" => "CoArena",
        _ => "Custom provider",
    }
}

pub fn provider_spec(provider: &str) -> &'static ProviderSpec {
    PROVIDERS
        .iter()
        .find(|p| p.id == provider)
        .unwrap_or(&PROVIDERS[0])
}

pub fn effort_label(value: &str) -> &str {
    match value {
        "default" => "Default (server/model default)",
        "none" => "None (no thinking)",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra High (xhigh)",
        "max" => "Max",
        "ultra" => "Ultra",
        _ => value,
    }
}

pub fn pick_model_from_pool(
    current: &str,
    pool: &[String],
    model_vision: &HashMap<String, bool>,
    user_edited: bool,
) -> Option<String> {
    if pool.is_empty() {
        return None;
    }
    let cur = current.trim();
    if !cur.is_empty() && (user_edited || pool.iter().any(|m| m == cur)) {
        return None;
    }
    let best = pool
        .iter()
        .find(|m| model_vision.get(m.as_str()) != Some(&false))
        .or_else(|| pool.first())?;
    Some(best.clone())
}

pub fn reconcile_effort_for_model(
    model: &str,
    current_effort: &str,
    discovered: &HashMap<String, Vec<String>>,
) -> String {
    let cur = current_effort.trim();
    if cur.is_empty() || cur == DEFAULT_REASONING_EFFORT {
        return DEFAULT_REASONING_EFFORT.into();
    }
    if let Some(effs) = discovered.get(model.trim()).filter(|v| !v.is_empty()) {
        if effs.iter().any(|e| e == cur) {
            cur.to_string()
        } else {
            DEFAULT_REASONING_EFFORT.into()
        }
    } else {
        cur.to_string()
    }
}

pub fn resolve_effort_options(
    provider: &str,
    model: &str,
    preferred: &str,
    discovered: &HashMap<String, Vec<String>>,
) -> ResolvedEfforts {
    let trimmed_model = model.trim();
    let api_efforts = if trimmed_model.is_empty() {
        None
    } else {
        discovered.get(trimmed_model).filter(|v| !v.is_empty())
    };
    let from_api = api_efforts.is_some();

    let mut values = vec![DEFAULT_REASONING_EFFORT.to_string()];
    if let Some(efforts) = api_efforts {
        for effort in efforts {
            if !effort.is_empty()
                && effort != DEFAULT_REASONING_EFFORT
                && !values.contains(effort)
            {
                values.push(effort.clone());
            }
        }
    } else {
        for &effort in provider_spec(provider).efforts {
            if !effort.is_empty()
                && effort != DEFAULT_REASONING_EFFORT
                && !values.iter().any(|v| v == effort)
            {
                values.push(effort.to_string());
            }
        }
    }

    let pref = preferred.trim();
    if !pref.is_empty()
        && pref != DEFAULT_REASONING_EFFORT
        && !values.iter().any(|v| v == pref)
    {
        values.push(pref.to_string());
    }

    let selected = if !pref.is_empty() && values.iter().any(|v| v == pref) {
        pref.to_string()
    } else {
        DEFAULT_REASONING_EFFORT.to_string()
    };

    let options = values
        .into_iter()
        .map(|value| {
            let label = effort_label(&value).to_string();
            EffortOption { value, label }
        })
        .collect();

    ResolvedEfforts {
        options,
        selected,
        from_api,
    }
}

pub fn keyring_user_for_provider(provider: &str) -> &'static str {
    match provider {
        "hexide" => KEYRING_USER_HEXIDE,
        "eide" => KEYRING_USER_EIDE,
        "coarena" => KEYRING_USER_COARENA,
        _ => KEYRING_USER_CUSTOM,
    }
}

pub fn normalize_reasoning_effort(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" => "none".into(),
        "minimal" => "minimal".into(),
        "low" => "low".into(),
        "medium" => "medium".into(),
        "high" => "high".into(),
        "xhigh" => "xhigh".into(),
        "max" => "max".into(),
        "ultra" => "ultra".into(),
        _ => DEFAULT_REASONING_EFFORT.into(),
    }
}

pub fn clamp_opacity(value: f64) -> f64 {
    if value.is_nan() {
        return 0.82;
    }
    value.clamp(0.40, 0.95)
}

pub fn clamp_font_scale(value: f64) -> f64 {
    if !value.is_finite() {
        return DEFAULT_FONT_SCALE;
    }
    value.clamp(MIN_FONT_SCALE, MAX_FONT_SCALE)
}

pub fn settings_path() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let parent = exe
        .parent()
        .ok_or_else(|| "executable has no parent directory".to_string())?;
    Ok(parent.join("settings.json"))
}

pub fn load_from_path(path: &Path) -> Settings {
    let Ok(raw) = fs::read_to_string(path) else {
        return Settings::default();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Settings::default();
    };
    let obj = val.as_object();
    let has_provider = obj.map(|o| o.contains_key("provider")).unwrap_or(false);
    let has_base_url = obj.map(|o| o.contains_key("baseUrl")).unwrap_or(false);
    let has_model = obj.map(|o| o.contains_key("model")).unwrap_or(false);
    let Ok(mut parsed) = serde_json::from_value::<Settings>(val) else {
        return Settings::default();
    };
    parsed.provider = if has_provider {
        normalize_provider(&parsed.provider)
    } else {
        infer_provider_from_url(&parsed.base_url)
    };
    let (def_url, def_model) = provider_defaults(&parsed.provider);
    parsed.base_url = if has_base_url {
        let trimmed = parsed.base_url.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            def_url.into()
        } else {
            trimmed.to_string()
        }
    } else {
        def_url.into()
    };
    parsed.model = if has_model {
        let trimmed = parsed.model.trim();
        if trimmed.is_empty() {
            def_model.into()
        } else {
            trimmed.to_string()
        }
    } else {
        def_model.into()
    };
    parsed.opacity = clamp_opacity(parsed.opacity);
    parsed.font_scale = clamp_font_scale(parsed.font_scale);
    parsed.reasoning_effort = normalize_reasoning_effort(&parsed.reasoning_effort);
    parsed.provider_profiles = normalize_provider_profiles(parsed.provider_profiles);
    normalize_prompt_presets(&mut parsed);
    parsed
}

pub fn temp_settings_path(path: &Path) -> PathBuf {
    match path.file_name() {
        Some(file_name) => {
            let mut name = OsString::from(file_name);
            name.push(".tmp");
            match path.parent() {
                Some(parent) => parent.join(name),
                None => PathBuf::from(name),
            }
        }
        None => path.join("settings.json.tmp"),
    }
}

pub fn save_to_path(path: &Path, settings: &Settings) -> Result<Settings, String> {
    let mut normalized = settings.clone();
    normalized.provider = normalize_provider(&normalized.provider);
    let (def_url, def_model) = provider_defaults(&normalized.provider);
    normalized.opacity = clamp_opacity(normalized.opacity);
    normalized.font_scale = clamp_font_scale(normalized.font_scale);
    normalized.reasoning_effort = normalize_reasoning_effort(&normalized.reasoning_effort);
    normalized.provider_profiles = normalize_provider_profiles(normalized.provider_profiles);
    normalize_prompt_presets(&mut normalized);
    normalized.base_url = normalized.base_url.trim().trim_end_matches('/').to_string();
    if normalized.base_url.is_empty() {
        if def_url.is_empty() {
            return Err("Base URL is required for Custom provider".into());
        }
        normalized.base_url = def_url.into();
    }
    if normalized.model.trim().is_empty() {
        if def_model.is_empty() {
            return Err("Model is required for Custom provider".into());
        }
        normalized.model = def_model.into();
    } else {
        normalized.model = normalized.model.trim().to_string();
    }

    if path.parent().is_none() {
        return Err("settings path has no parent".to_string());
    }
    let tmp_path = temp_settings_path(path);
    let json = serde_json::to_string_pretty(&normalized)
        .map_err(|e| format!("serialize settings failed: {e}"))?;

    let write_res = (|| -> Result<(), String> {
        let mut file =
            File::create(&tmp_path).map_err(|e| format!("create tmp settings failed: {e}"))?;
        file.write_all(json.as_bytes())
            .map_err(|e| format!("write tmp settings failed: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("sync tmp settings failed: {e}"))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("atomic rename settings failed: {err}"));
    }

    Ok(normalized)
}

pub fn load_settings_disk() -> Settings {
    match settings_path() {
        Ok(path) => load_from_path(&path),
        Err(_) => Settings::default(),
    }
}

pub fn save_settings_disk(settings: &Settings) -> Result<Settings, String> {
    let path = settings_path()?;
    save_to_path(&path, settings)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiKeyAction<'a> {
    Keep,
    Set(&'a str),
    Delete,
}

pub fn plan_api_key_update<'a>(input: Option<&'a str>, read_failed: bool) -> ApiKeyAction<'a> {
    let Some(raw) = input else {
        return ApiKeyAction::Keep;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        if read_failed {
            ApiKeyAction::Keep
        } else {
            ApiKeyAction::Delete
        }
    } else {
        ApiKeyAction::Set(trimmed)
    }
}

pub fn get_api_key_for_provider(provider: &str) -> Result<String, String> {
    let entry = Entry::new(KEYRING_SERVICE, keyring_user_for_provider(provider))
        .map_err(|e| format!("keyring init failed: {e}"))?;
    match entry.get_password() {
        Ok(secret) => Ok(secret),
        Err(KeyringError::NoEntry) => Ok(String::new()),
        Err(e) => Err(format!("keyring read failed: {e}")),
    }
}

pub fn save_api_key_for_provider(provider: &str, key: &str) -> Result<(), String> {
    let entry = Entry::new(KEYRING_SERVICE, keyring_user_for_provider(provider))
        .map_err(|e| format!("keyring init failed: {e}"))?;
    let trimmed = key.trim();
    if trimmed.is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(KeyringError::NoEntry) => Ok(()),
            Err(e) => Err(format!("keyring delete failed: {e}")),
        }
    } else {
        entry
            .set_password(trimmed)
            .map_err(|e| format!("keyring save failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mark_settings_test_{tag}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_roundtrip_and_opacity_clamp() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("settings.json");

        let input = Settings {
            provider: "eide".into(),
            base_url: "https://api.eide.pro/v1/".into(),
            model: "deepseek-v4.1-flash-1214-uncensored".into(),
            reasoning_effort: "XHIGH".into(),
            system_prompt: "Short".into(),
            opacity: 0.1,
            font_scale: 0.5,
            hotkeys: HotkeyConfig::default(),
            window: Some(WindowBounds {
                x: -100,
                y: 50,
                width: 480,
                height: 620,
            }),
            provider_profiles: HashMap::new(),
            prompt_presets: Vec::new(),
            active_preset: None,
        };
        let saved = save_to_path(&path, &input).unwrap();
        assert_eq!(saved.provider, "eide");
        assert_eq!(saved.opacity, 0.40);
        assert_eq!(saved.font_scale, MIN_FONT_SCALE);
        assert_eq!(saved.base_url, "https://api.eide.pro/v1");
        assert_eq!(saved.reasoning_effort, "xhigh");
        assert_eq!(saved.hotkeys.toggle_tray, "Ctrl+Alt+T");
        assert_eq!(saved.hotkeys.copy_all, "Ctrl+Alt+C");
        assert_eq!(saved.hotkeys.analyze_clipboard, "Ctrl+Alt+V");
        assert_eq!(
            saved.window,
            Some(WindowBounds {
                x: -100,
                y: 50,
                width: 480,
                height: 620,
            })
        );
        assert!(!dir.join("settings.json.tmp").exists());

        let loaded = load_from_path(&path);
        assert_eq!(loaded, saved);

        let mut custom_hk = saved.hotkeys.clone();
        custom_hk.toggle_tray = "Ctrl+Alt+Y".into();
        let custom_saved = save_to_path(
            &path,
            &Settings {
                hotkeys: custom_hk,
                ..saved.clone()
            },
        )
        .unwrap();
        assert_eq!(custom_saved.hotkeys.toggle_tray, "Ctrl+Alt+Y");
        assert_eq!(load_from_path(&path).hotkeys.toggle_tray, "Ctrl+Alt+Y");

        for effort in ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"] {
            assert_eq!(normalize_reasoning_effort(&effort.to_ascii_uppercase()), effort);
        }

        let coarena = save_to_path(
            &path,
            &Settings {
                provider: "coarena".into(),
                base_url: String::new(),
                model: String::new(),
                opacity: 1.5,
                font_scale: 2.0,
                reasoning_effort: "invalid".into(),
                ..saved
            },
        )
        .unwrap();
        assert_eq!(coarena.provider, "coarena");
        assert_eq!(coarena.base_url, COARENA_BASE_URL);
        assert_eq!(coarena.model, COARENA_DEFAULT_MODEL);
        assert_eq!(coarena.opacity, 0.95);
        assert_eq!(coarena.font_scale, MAX_FONT_SCALE);
        assert_eq!(coarena.reasoning_effort, "default");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn partial_json_falls_back_to_defaults() {
        let dir = temp_dir("partial");
        let path = dir.join("settings.json");
        fs::write(&path, r#"{"opacity": 0.65}"#).unwrap();
        let loaded = load_from_path(&path);
        assert_eq!(loaded.opacity, 0.65);
        assert_eq!(loaded.font_scale, DEFAULT_FONT_SCALE);
        assert_eq!(loaded.provider, "hexide");
        assert_eq!(loaded.base_url, "https://gateway.hexide.fun/v1");
        assert_eq!(loaded.model, "deepseek-v4.1-flash-1214");
        assert_eq!(loaded.reasoning_effort, "default");
        assert_eq!(loaded.hotkeys.capture_full, "Ctrl+Alt+S");
        assert_eq!(loaded.hotkeys.toggle_tray, "Ctrl+Alt+T");
        assert_eq!(loaded.hotkeys.copy_all, "Ctrl+Alt+C");
        assert_eq!(loaded.window, None);
        assert!(loaded.provider_profiles.is_empty());

        let legacy_hk_path = dir.join("legacy_hk.json");
        fs::write(
            &legacy_hk_path,
            r#"{"hotkeys": {"captureFull": "Ctrl+Alt+S", "cancelClear": "Ctrl+Alt+X"}}"#,
        )
        .unwrap();
        let legacy_hk = load_from_path(&legacy_hk_path);
        assert_eq!(legacy_hk.hotkeys.capture_full, "Ctrl+Alt+S");
        assert_eq!(legacy_hk.hotkeys.cancel_clear, "Ctrl+Alt+X");
        assert_eq!(legacy_hk.hotkeys.toggle_tray, "Ctrl+Alt+T");
        assert_eq!(legacy_hk.hotkeys.copy_all, "Ctrl+Alt+C");

        let legacy_path = dir.join("legacy.json");
        fs::write(&legacy_path, r#"{"baseUrl": "https://coarena.ai/api/v1"}"#).unwrap();
        let legacy = load_from_path(&legacy_path);
        assert_eq!(legacy.provider, "coarena");

        let eide_path = dir.join("eide.json");
        fs::write(&eide_path, r#"{"baseUrl": "https://api.eide.pro/v1"}"#).unwrap();
        let eide = load_from_path(&eide_path);
        assert_eq!(eide.provider, "eide");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_effort_options_prefers_api_preserves_custom_and_falls_back() {
        let discovered = HashMap::from([(
            "custom-model".to_string(),
            vec!["low".into(), "low".into(), "ultra".into(), "default".into()],
        )]);

        let coarena = resolve_effort_options("coarena", "any", "high", &discovered);
        assert!(!coarena.from_api);
        assert_eq!(coarena.selected, "high");
        let coarena_vals: Vec<&str> = coarena.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(coarena_vals, vec!["default", "none", "low", "medium", "high", "max"]);

        let from_api = resolve_effort_options("hexide", " custom-model ", "turbo", &discovered);
        assert!(from_api.from_api);
        assert_eq!(from_api.selected, "turbo");
        let api_vals: Vec<&str> = from_api.options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(api_vals, vec!["default", "low", "ultra", "turbo"]);
        assert_eq!(from_api.options[2].label, "Ultra");
        assert_eq!(from_api.options[3].label, "turbo");

        let empty_pref = resolve_effort_options("hexide", "", "", &discovered);
        assert!(!empty_pref.from_api);
        assert_eq!(empty_pref.selected, "default");
        assert_eq!(PROVIDERS.len(), 4);
        assert_eq!(HOTKEY_SPECS.len(), 10);
        assert_eq!(provider_display_name("custom"), "Custom provider");
        assert_eq!(provider_spec("custom").label, "Custom");
    }

    #[test]
    fn custom_provider_rejects_blank_base_url_and_never_falls_back_to_hexide() {
        assert_eq!(provider_defaults("custom"), ("", ""));
        assert_eq!(provider_defaults("hexide"), (HEXIDE_BASE_URL, HEXIDE_DEFAULT_MODEL));
        assert_eq!(provider_defaults("eide"), (EIDE_BASE_URL, EIDE_DEFAULT_MODEL));
        assert_eq!(provider_defaults("coarena"), (COARENA_BASE_URL, COARENA_DEFAULT_MODEL));

        let dir = temp_dir("custom_blank");
        let path = dir.join("settings.json");

        for blank in ["", "   ", "///"] {
            let err = save_to_path(
                &path,
                &Settings {
                    provider: "custom".into(),
                    base_url: blank.into(),
                    model: "local-model".into(),
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(err.contains("Base URL"), "unexpected error: {err}");
            assert!(err.contains("Custom"), "unexpected error: {err}");
            assert!(!path.exists());
            assert!(!dir.join("settings.json.tmp").exists());
        }

        for blank in ["", "   ", "\t\n"] {
            let err = save_to_path(
                &path,
                &Settings {
                    provider: "custom".into(),
                    base_url: "https://my.local/v1/".into(),
                    model: blank.into(),
                    ..Default::default()
                },
            )
            .unwrap_err();
            assert!(err.contains("Model"), "unexpected error: {err}");
            assert!(err.contains("Custom"), "unexpected error: {err}");
            assert!(!path.exists());
            assert!(!dir.join("settings.json.tmp").exists());
        }

        let saved = save_to_path(
            &path,
            &Settings {
                provider: "custom".into(),
                base_url: "https://my.local/v1/".into(),
                model: " local-vlm ".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(saved.provider, "custom");
        assert_eq!(saved.base_url, "https://my.local/v1");
        assert_eq!(saved.model, "local-vlm");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_from_path_never_injects_hexide_defaults_for_custom_or_other_providers() {
        let dir = temp_dir("load_custom_defaults");

        let cases = [
            ("only_custom.json", r#"{"provider":"custom"}"#, "custom", "", ""),
            (
                "custom_url_only.json",
                r#"{"provider":"custom","baseUrl":"https://my.local/v1/"}"#,
                "custom",
                "https://my.local/v1",
                "",
            ),
            (
                "custom_model_only.json",
                r#"{"provider":"custom","model":" local-vlm "}"#,
                "custom",
                "",
                "local-vlm",
            ),
            (
                "custom_blanks.json",
                r#"{"provider":"custom","baseUrl":"   ","model":"  "}"#,
                "custom",
                "",
                "",
            ),
            (
                "infer_custom_no_model.json",
                r#"{"baseUrl":"https://my.local/v1"}"#,
                "custom",
                "https://my.local/v1",
                "",
            ),
            (
                "only_eide.json",
                r#"{"provider":"eide"}"#,
                "eide",
                EIDE_BASE_URL,
                EIDE_DEFAULT_MODEL,
            ),
            (
                "only_coarena.json",
                r#"{"provider":"coarena"}"#,
                "coarena",
                COARENA_BASE_URL,
                COARENA_DEFAULT_MODEL,
            ),
        ];

        for (file, json, exp_provider, exp_url, exp_model) in cases {
            let p = dir.join(file);
            fs::write(&p, json).unwrap();
            let loaded = load_from_path(&p);
            assert_eq!(loaded.provider, exp_provider, "case {file}");
            assert_eq!(loaded.base_url, exp_url, "case {file}");
            assert_eq!(loaded.model, exp_model, "case {file}");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_provider_switch_clears_builtin_fields_and_skips_sync_for_custom() {
        for url in [
            HEXIDE_BASE_URL,
            EIDE_BASE_URL,
            COARENA_BASE_URL,
            " HTTPS://GATEWAY.HEXIDE.FUN/v1/ ",
            "",
            "   ",
        ] {
            let plan = plan_provider_switch("custom", url, "some-model");
            assert_eq!(plan.provider, "custom");
            assert_eq!(plan.base_url.as_deref(), Some(""));
            assert_eq!(plan.model.as_deref(), Some(""));
            assert_eq!(plan.effective_url, "");
            assert_eq!(plan.effective_model, "");
            assert!(!plan.should_sync, "custom switch from '{url}' must not sync");
        }

        let keep = plan_provider_switch("custom", " https://my.local/v1 ", " my-model ");
        assert_eq!(keep.provider, "custom");
        assert_eq!(keep.base_url, None);
        assert_eq!(keep.model, None);
        assert_eq!(keep.effective_url, "https://my.local/v1");
        assert_eq!(keep.effective_model, "my-model");
        assert!(!keep.should_sync);

        for id in ["hexide", "eide", "coarena"] {
            let spec = provider_spec(id);
            let plan = plan_provider_switch(id, "https://my.local/v1", "my-model");
            assert_eq!(plan.provider, id);
            assert_eq!(plan.base_url.as_deref(), Some(spec.base_url));
            assert_eq!(plan.model.as_deref(), Some(spec.model));
            assert_eq!(plan.effective_url, spec.base_url);
            assert_eq!(plan.effective_model, spec.model);
            assert!(plan.should_sync);
        }
    }

    #[test]
    fn plan_api_key_update_preserves_key_when_untouched_or_read_failed() {
        assert_eq!(plan_api_key_update(None, false), ApiKeyAction::Keep);
        assert_eq!(plan_api_key_update(None, true), ApiKeyAction::Keep);
        assert_eq!(plan_api_key_update(Some(""), true), ApiKeyAction::Keep);
        assert_eq!(plan_api_key_update(Some("   \t"), true), ApiKeyAction::Keep);
        assert_eq!(plan_api_key_update(Some(""), false), ApiKeyAction::Delete);
        assert_eq!(plan_api_key_update(Some("   "), false), ApiKeyAction::Delete);
        assert_eq!(
            plan_api_key_update(Some(" sk-1 "), false),
            ApiKeyAction::Set("sk-1")
        );
        assert_eq!(
            plan_api_key_update(Some(" sk-1 "), true),
            ApiKeyAction::Set("sk-1")
        );
    }

    #[test]
    fn pick_model_from_pool_and_reconcile_effort_handle_edge_cases() {
        let pool = vec!["gpt-6-1-sol".to_string(), "gpt-6-luna".to_string()];
        let no_vision = HashMap::new();

        assert_eq!(pick_model_from_pool("", &[], &no_vision, false), None);
        assert_eq!(pick_model_from_pool("old", &[], &no_vision, false), None);
        assert_eq!(
            pick_model_from_pool("  ", &pool, &no_vision, true),
            Some("gpt-6-1-sol".into())
        );
        assert_eq!(pick_model_from_pool("gpt-6-luna", &pool, &no_vision, false), None);
        assert_eq!(pick_model_from_pool("gpt-6-luna", &pool, &no_vision, true), None);
        assert_eq!(
            pick_model_from_pool("stale-default", &pool, &no_vision, false),
            Some("gpt-6-1-sol".into())
        );
        assert_eq!(pick_model_from_pool("my-custom-model", &pool, &no_vision, true), None);

        // Vision preference skips explicitly false models and falls back to pool[0] if all false.
        let pool3 = vec![
            "text-only".to_string(),
            "unknown-cap".to_string(),
            "vision-ok".to_string(),
        ];
        let mixed_vis = HashMap::from([
            ("text-only".to_string(), false),
            ("vision-ok".to_string(), true),
        ]);
        assert_eq!(
            pick_model_from_pool("", &pool3, &mixed_vis, false),
            Some("unknown-cap".into())
        );
        let first_false_second_true = HashMap::from([
            ("gpt-6-1-sol".to_string(), false),
            ("gpt-6-luna".to_string(), true),
        ]);
        assert_eq!(
            pick_model_from_pool("stale", &pool, &first_false_second_true, false),
            Some("gpt-6-luna".into())
        );
        let all_false = HashMap::from([
            ("gpt-6-1-sol".to_string(), false),
            ("gpt-6-luna".to_string(), false),
        ]);
        assert_eq!(
            pick_model_from_pool("", &pool, &all_false, false),
            Some("gpt-6-1-sol".into())
        );

        let discovered = HashMap::from([(
            "gpt-6-1-sol".to_string(),
            vec!["low".into(), "medium".into(), "high".into()],
        )]);
        assert_eq!(reconcile_effort_for_model("gpt-6-1-sol", "", &discovered), "default");
        assert_eq!(reconcile_effort_for_model("gpt-6-1-sol", "default", &discovered), "default");
        assert_eq!(reconcile_effort_for_model("gpt-6-1-sol", "high", &discovered), "high");
        assert_eq!(reconcile_effort_for_model("gpt-6-1-sol", "xhigh", &discovered), "default");
        assert_eq!(reconcile_effort_for_model("unknown-model", "xhigh", &discovered), "xhigh");
    }

    #[test]
    fn clamp_window_bounds_handles_multimonitor_overhang_and_offscreen() {
        let areas = vec![
            WindowBounds {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            },
            WindowBounds {
                x: -1920,
                y: 0,
                width: 1920,
                height: 1040,
            },
        ];

        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: -1200,
                    y: 120,
                    width: 440,
                    height: 560,
                },
                &areas,
                340,
                320
            ),
            Some(WindowBounds {
                x: -1200,
                y: 120,
                width: 440,
                height: 560,
            })
        );
        // Partial overhang clamps back inside the monitor.
        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: 1800,
                    y: 800,
                    width: 440,
                    height: 560,
                },
                &areas,
                340,
                320
            ),
            Some(WindowBounds {
                x: 1480,
                y: 480,
                width: 440,
                height: 560,
            })
        );
        // Undersized rect grows to min; oversized shrinks to work area.
        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: 10,
                    y: 10,
                    width: 100,
                    height: 100,
                },
                &areas,
                340,
                320
            ),
            Some(WindowBounds {
                x: 10,
                y: 10,
                width: 340,
                height: 320,
            })
        );
        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: -50,
                    y: -50,
                    width: 3000,
                    height: 2000,
                },
                &areas,
                340,
                320
            ),
            Some(WindowBounds {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            })
        );
        // Disconnected monitor, sliver < 32px, and invalid sizes return None.
        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: 5000,
                    y: 5000,
                    width: 440,
                    height: 560,
                },
                &areas,
                340,
                320
            ),
            None
        );
        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: 1900,
                    y: 100,
                    width: 440,
                    height: 560,
                },
                &areas,
                340,
                320
            ),
            None
        );
        assert_eq!(
            clamp_window_bounds(
                WindowBounds {
                    x: 10,
                    y: 10,
                    width: 0,
                    height: 560,
                },
                &areas,
                340,
                320
            ),
            None
        );
    }

    #[test]
    fn provider_profiles_roundtrip_and_restore_on_switch() {
        let mut profiles = HashMap::new();
        record_provider_profile(&mut profiles, "CoArena", " gpt-6-luna ", "HIGH");
        record_provider_profile(&mut profiles, "Custom", " local-vlm ", "low");

        let sw = plan_provider_switch_with_profiles("coarena", HEXIDE_BASE_URL, "x", &profiles);
        assert!(sw.restored_from_profile);
        assert_eq!(sw.plan.base_url.as_deref(), Some(COARENA_BASE_URL));
        assert_eq!(sw.plan.model.as_deref(), Some("gpt-6-luna"));
        assert_eq!(sw.plan.effective_model, "gpt-6-luna");
        assert_eq!(sw.reasoning_effort, "high");

        // Built-in -> custom still clears built-in base_url while restoring saved custom model.
        let sw_custom = plan_provider_switch_with_profiles("custom", HEXIDE_BASE_URL, "x", &profiles);
        assert!(sw_custom.restored_from_profile);
        assert_eq!(sw_custom.plan.base_url.as_deref(), Some(""));
        assert_eq!(sw_custom.plan.model.as_deref(), Some("local-vlm"));
        assert_eq!(sw_custom.reasoning_effort, "low");

        // Empty custom profile keeps clearing both fields.
        let sw_custom_empty =
            plan_provider_switch_with_profiles("custom", HEXIDE_BASE_URL, "x", &HashMap::new());
        assert!(!sw_custom_empty.restored_from_profile);
        assert_eq!(sw_custom_empty.plan.base_url.as_deref(), Some(""));
        assert_eq!(sw_custom_empty.plan.model.as_deref(), Some(""));

        let dir = temp_dir("profiles");
        let path = dir.join("settings.json");
        let s = Settings {
            provider_profiles: HashMap::from([
                (
                    " COARENA ".to_string(),
                    ProviderProfile {
                        model: " my-model ".into(),
                        reasoning_effort: "MAX".into(),
                    },
                ),
                (
                    "bogus".to_string(),
                    ProviderProfile {
                        model: "ignored".into(),
                        reasoning_effort: "low".into(),
                    },
                ),
            ]),
            ..Default::default()
        };
        let saved = save_to_path(&path, &s).unwrap();
        assert_eq!(saved.provider_profiles.len(), 1);
        assert_eq!(
            saved.provider_profiles.get("coarena"),
            Some(&ProviderProfile {
                model: "my-model".into(),
                reasoning_effort: "max".into(),
            })
        );
        assert_eq!(load_from_path(&path).provider_profiles, saved.provider_profiles);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_presets_fall_back_and_cycle() {
        let dir = temp_dir("presets-fallback");
        let path = dir.join("settings.json");
        fs::write(&path, r#"{"systemPrompt":"legacy base"}"#).unwrap();

        let mut loaded = load_from_path(&path);
        assert!(loaded.prompt_presets.is_empty());
        assert_eq!(loaded.active_preset, None);
        assert_eq!(loaded.preset_count(), 4);
        assert_eq!(loaded.active_preset_name(), "Default");
        assert_eq!(loaded.active_system_prompt(), "legacy base");

        loaded.active_preset = Some(1);
        assert_eq!(loaded.active_preset_name(), DEFAULT_PRESETS[1].0);
        assert_eq!(loaded.active_system_prompt(), DEFAULT_PRESETS[1].1);

        let mut cur = None;
        let mut seq = Vec::new();
        for _ in 0..5 {
            cur = next_preset_index(cur, loaded.preset_count());
            seq.push(cur);
        }
        assert_eq!(seq, vec![Some(0), Some(1), Some(2), Some(3), None]);
        assert_eq!(next_preset_index(None, 0), None);
        assert_eq!(next_preset_index(Some(0), 0), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prompt_presets_roundtrip_normalize_and_stay_out_of_json_when_default() {
        let dir = temp_dir("presets-roundtrip");
        let path = dir.join("settings.json");

        let s1 = Settings {
            prompt_presets: vec![
                PromptPreset {
                    name: " A ".into(),
                    prompt: "pa".into(),
                },
                PromptPreset {
                    name: "   ".into(),
                    prompt: "x".into(),
                },
                PromptPreset {
                    name: "B".into(),
                    prompt: "  ".into(),
                },
            ],
            active_preset: Some(5),
            ..Default::default()
        };
        let saved1 = save_to_path(&path, &s1).unwrap();
        assert_eq!(
            saved1.prompt_presets,
            vec![PromptPreset {
                name: "A".into(),
                prompt: "pa".into(),
            }]
        );
        assert_eq!(saved1.active_preset, None);

        let s2 = Settings {
            prompt_presets: vec![
                PromptPreset {
                    name: "A".into(),
                    prompt: "pa".into(),
                },
                PromptPreset {
                    name: "B".into(),
                    prompt: "pb".into(),
                },
            ],
            active_preset: Some(1),
            ..Default::default()
        };
        save_to_path(&path, &s2).unwrap();
        let loaded2 = load_from_path(&path);
        assert_eq!(loaded2.active_preset, Some(1));
        assert_eq!(loaded2.active_system_prompt(), "pb");

        save_to_path(&path, &Settings::default()).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("promptPresets"));
        assert!(!raw.contains("activePreset"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_prompt_presets_remaps_and_clears_active_index() {
        let dir = temp_dir("presets-remap");
        let path = dir.join("settings.json");

        // Deleting an earlier blank-name preset shifts active_preset down.
        let shifted = Settings {
            prompt_presets: vec![
                PromptPreset {
                    name: "   ".into(),
                    prompt: "drop".into(),
                },
                PromptPreset {
                    name: "A".into(),
                    prompt: "pa".into(),
                },
                PromptPreset {
                    name: "B".into(),
                    prompt: "pb".into(),
                },
            ],
            active_preset: Some(2),
            ..Default::default()
        };
        let saved_shifted = save_to_path(&path, &shifted).unwrap();
        assert_eq!(saved_shifted.prompt_presets.len(), 2);
        assert_eq!(saved_shifted.active_preset, Some(1));
        assert_eq!(saved_shifted.active_system_prompt(), "pb");
        let loaded_shifted = load_from_path(&path);
        assert_eq!(loaded_shifted.active_preset, Some(1));
        assert_eq!(loaded_shifted.active_system_prompt(), "pb");

        // Deleting active preset at index 0 clears to None instead of switching to next.
        let drop_first = Settings {
            prompt_presets: vec![
                PromptPreset {
                    name: "A".into(),
                    prompt: "   ".into(),
                },
                PromptPreset {
                    name: "B".into(),
                    prompt: "pb".into(),
                },
            ],
            active_preset: Some(0),
            ..Default::default()
        };
        let saved_drop_first = save_to_path(&path, &drop_first).unwrap();
        assert_eq!(saved_drop_first.prompt_presets.len(), 1);
        assert_eq!(saved_drop_first.active_preset, None);
        assert_eq!(saved_drop_first.active_system_prompt(), DEFAULT_SYSTEM_PROMPT);

        // Deleting active preset in the middle clears to None.
        let drop_mid = Settings {
            prompt_presets: vec![
                PromptPreset {
                    name: "A".into(),
                    prompt: "pa".into(),
                },
                PromptPreset {
                    name: "Mid".into(),
                    prompt: "".into(),
                },
                PromptPreset {
                    name: "B".into(),
                    prompt: "pb".into(),
                },
            ],
            active_preset: Some(1),
            ..Default::default()
        };
        let saved_drop_mid = save_to_path(&path, &drop_mid).unwrap();
        assert_eq!(saved_drop_mid.prompt_presets.len(), 2);
        assert_eq!(saved_drop_mid.active_preset, None);

        // Deleting all custom presets clears active_preset instead of activating DEFAULT_PRESETS[0].
        let drop_all = Settings {
            prompt_presets: vec![
                PromptPreset {
                    name: "  ".into(),
                    prompt: "pa".into(),
                },
                PromptPreset {
                    name: "B".into(),
                    prompt: "  ".into(),
                },
            ],
            active_preset: Some(0),
            ..Default::default()
        };
        let saved_drop_all = save_to_path(&path, &drop_all).unwrap();
        assert!(saved_drop_all.prompt_presets.is_empty());
        assert_eq!(saved_drop_all.active_preset, None);
        assert_eq!(saved_drop_all.active_system_prompt(), DEFAULT_SYSTEM_PROMPT);

        // Already-empty prompt_presets preserves valid built-in preset index, clears out-of-range.
        let builtin = Settings {
            prompt_presets: Vec::new(),
            active_preset: Some(1),
            ..Default::default()
        };
        let saved_builtin = save_to_path(&path, &builtin).unwrap();
        assert_eq!(saved_builtin.active_preset, Some(1));
        assert_eq!(saved_builtin.active_system_prompt(), DEFAULT_PRESETS[1].1);
        assert_eq!(load_from_path(&path).active_preset, Some(1));

        let oob_builtin = Settings {
            prompt_presets: Vec::new(),
            active_preset: Some(DEFAULT_PRESETS.len()),
            ..Default::default()
        };
        assert_eq!(save_to_path(&path, &oob_builtin).unwrap().active_preset, None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn font_scale_clamp_and_roundtrip() {
        assert_eq!(clamp_font_scale(f64::NAN), DEFAULT_FONT_SCALE);
        assert_eq!(clamp_font_scale(f64::INFINITY), DEFAULT_FONT_SCALE);
        assert_eq!(clamp_font_scale(f64::NEG_INFINITY), DEFAULT_FONT_SCALE);
        assert_eq!(clamp_font_scale(0.1), MIN_FONT_SCALE);
        assert_eq!(clamp_font_scale(2.5), MAX_FONT_SCALE);
        assert_eq!(clamp_font_scale(1.15), 1.15);

        let dir = temp_dir("font-scale");
        let path = dir.join("settings.json");
        let saved = save_to_path(
            &path,
            &Settings {
                font_scale: 1.15,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(saved.font_scale, 1.15);
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("\"fontScale\": 1.15"));
        assert_eq!(load_from_path(&path).font_scale, 1.15);

        fs::write(&path, r#"{"fontScale": 9.9}"#).unwrap();
        assert_eq!(load_from_path(&path).font_scale, MAX_FONT_SCALE);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_to_path_uses_path_specific_tmp_and_preserves_unrelated_settings_tmp() {
        let dir = temp_dir("tmp-path-isolation");
        let sentinel_tmp = dir.join("settings.json.tmp");
        fs::write(&sentinel_tmp, "in-flight").unwrap();

        let alt = dir.join("alt.json");
        save_to_path(&alt, &Settings::default()).unwrap();
        assert!(alt.exists());
        assert!(!dir.join("alt.json.tmp").exists());
        assert_eq!(fs::read_to_string(&sentinel_tmp).unwrap(), "in-flight");

        let blocked = dir.join("blocked.json");
        fs::create_dir(&blocked).unwrap();
        assert!(save_to_path(&blocked, &Settings::default()).is_err());
        assert!(!dir.join("blocked.json.tmp").exists());
        assert_eq!(fs::read_to_string(&sentinel_tmp).unwrap(), "in-flight");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn temp_settings_path_derives_distinct_names_and_handles_missing_file_name() {
        let dir = Path::new("cfg");
        let names = [
            ("settings.json", "settings.json.tmp"),
            ("alt.json", "alt.json.tmp"),
            ("a.json", "a.json.tmp"),
            ("a.bak", "a.bak.tmp"),
            ("a", "a.tmp"),
        ];
        for (src, want) in names {
            assert_eq!(temp_settings_path(&dir.join(src)), dir.join(want));
        }
        assert_eq!(
            temp_settings_path(Path::new("profile.json")),
            PathBuf::from("profile.json.tmp")
        );
        assert_eq!(
            temp_settings_path(Path::new("")),
            PathBuf::from("settings.json.tmp")
        );
        assert_eq!(
            temp_settings_path(Path::new("..")),
            PathBuf::from("..").join("settings.json.tmp")
        );
    }
}
