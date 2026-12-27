use crate::markdown::MarkdownDoc;
use crate::settings::{HotkeyConfig, Settings};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::runtime::Handle;
use tokio::task::AbortHandle;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_APP_EVENT: u32 = 0x8000 + 1;
pub const MAX_HISTORY_ENTRIES: usize = 5;

pub struct HistoryEntry {
    pub markdown: Arc<String>,
    pub doc: Arc<MarkdownDoc>,
    pub model: String,
    pub label: String,
}

impl HistoryEntry {
    pub fn zeroize(mut self) -> bool {
        zeroize_string(&mut self.model);
        zeroize_string(&mut self.label);
        zeroize_arc_string(self.markdown)
    }
}

#[derive(Default)]
pub struct HistoryRing {
    entries: VecDeque<HistoryEntry>,
    cursor: Option<usize>,
}

impl HistoryRing {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    pub fn current(&self) -> Option<&HistoryEntry> {
        self.cursor.and_then(|i| self.entries.get(i))
    }

    pub fn push(&mut self, entry: HistoryEntry) -> Option<bool> {
        let mut evicted = None;
        while self.entries.len() >= MAX_HISTORY_ENTRIES {
            if let Some(old) = self.entries.pop_front() {
                evicted = Some(old.zeroize());
            }
        }
        self.entries.push_back(entry);
        self.cursor = Some(self.entries.len() - 1);
        evicted
    }

    pub fn step_prev(&mut self) -> Option<&HistoryEntry> {
        let cur = self.cursor?;
        if cur == 0 {
            return None;
        }
        self.cursor = Some(cur - 1);
        self.entries.get(cur - 1)
    }

    pub fn step_next(&mut self) -> Option<&HistoryEntry> {
        let cur = self.cursor?;
        if cur + 1 >= self.entries.len() {
            return None;
        }
        self.cursor = Some(cur + 1);
        self.entries.get(cur + 1)
    }

    pub fn clear_and_zeroize(&mut self) -> usize {
        let mut count = 0;
        while let Some(old) = self.entries.pop_front() {
            old.zeroize();
            count += 1;
        }
        self.cursor = None;
        count
    }
}

impl Drop for HistoryRing {
    fn drop(&mut self) {
        self.clear_and_zeroize();
    }
}

#[derive(Debug, Clone, Default)]
pub struct ModelPool {
    pub provider: String,
    pub base_url: String,
    pub models: Arc<[String]>,
    pub model_efforts: Arc<HashMap<String, Vec<String>>>,
    pub model_vision: Arc<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncOrigin {
    Active,
    Form,
}

#[derive(Debug, Clone)]
pub struct ModelsSyncResult {
    pub origin: SyncOrigin,
    pub ok: bool,
    pub provider: String,
    pub base_url: String,
    pub models: Vec<String>,
    pub model_efforts: HashMap<String, Vec<String>>,
    pub model_vision: HashMap<String, bool>,
    pub hint: String,
}

pub enum UiEvent {
    ShowIfHidden,
    StreamStarted {
        model: String,
        label: &'static str,
    },
    StreamReasoning(usize),
    StreamDoc {
        full_md: String,
        doc: Arc<MarkdownDoc>,
    },
    StreamFinished,
    StreamCleared,
    Error(String),
    ModelsSynced(ModelsSyncResult),
    SnipEscape(bool),
}

pub struct AppCore {
    hwnd: AtomicIsize,
    pub runtime: Handle,
    events: Mutex<VecDeque<UiEvent>>,
    pub settings: Mutex<Settings>,
    pub active_hotkeys: Mutex<HotkeyConfig>,
    pub interactive: AtomicBool,
    pub active_stream: Mutex<Option<AbortHandle>>,
    pub stream_gen: AtomicU64,
    pub snip_escape_registered: AtomicBool,
    pub shortcuts_suspended: AtomicBool,
    pub tray_visible: AtomicBool,
    pub model_pool: Mutex<ModelPool>,
    pub sync_gen: AtomicU64,
    pub has_api_key: AtomicBool,
    pub last_capture: Mutex<Option<Arc<String>>>,
    pub history: Mutex<HistoryRing>,
}

impl AppCore {
    pub fn new(
        runtime: Handle,
        initial_settings: Settings,
        initial_has_key: bool,
    ) -> Arc<Self> {
        let active_hotkeys = initial_settings.hotkeys.clone();
        Arc::new(Self {
            hwnd: AtomicIsize::new(0),
            runtime,
            events: Mutex::new(VecDeque::with_capacity(16)),
            settings: Mutex::new(initial_settings),
            active_hotkeys: Mutex::new(active_hotkeys),
            interactive: AtomicBool::new(false),
            active_stream: Mutex::new(None),
            stream_gen: AtomicU64::new(0),
            snip_escape_registered: AtomicBool::new(false),
            shortcuts_suspended: AtomicBool::new(false),
            tray_visible: AtomicBool::new(true),
            model_pool: Mutex::new(ModelPool::default()),
            sync_gen: AtomicU64::new(0),
            has_api_key: AtomicBool::new(initial_has_key),
            last_capture: Mutex::new(None),
            history: Mutex::new(HistoryRing::default()),
        })
    }

    pub fn set_hwnd(&self, hwnd: HWND) {
        self.hwnd.store(hwnd.0 as isize, Ordering::SeqCst);
    }

    pub fn hwnd(&self) -> Option<HWND> {
        let raw = self.hwnd.load(Ordering::SeqCst);
        (raw != 0).then_some(HWND(raw as *mut core::ffi::c_void))
    }

    pub fn post_event(&self, ev: UiEvent) {
        if let Ok(mut q) = self.events.lock() {
            q.push_back(ev);
        }
        if let Some(hwnd) = self.hwnd() {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_APP_EVENT, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn drain_events(&self) -> Vec<UiEvent> {
        self.events
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    pub fn clear_capture_ram(&self) {
        if let Ok(mut cap) = self.last_capture.lock() {
            if let Some(buf) = cap.take() {
                zeroize_arc_string(buf);
            }
        }
        if let Ok(mut h) = self.history.lock() {
            h.clear_and_zeroize();
        }
    }
}

pub fn zeroize_bytes(bytes: &mut [u8]) {
    bytes.fill(0);
    std::hint::black_box(bytes);
}

pub fn zeroize_string(s: &mut String) {
    let mut bytes = std::mem::take(s).into_bytes();
    zeroize_bytes(&mut bytes);
}

#[derive(Default)]
pub struct ZeroizeString(pub String);

impl ZeroizeString {
    pub fn new(s: String) -> Self {
        Self(s)
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Drop for ZeroizeString {
    fn drop(&mut self) {
        zeroize_string(&mut self.0);
    }
}

pub fn zeroize_arc_string(buf: Arc<String>) -> bool {
    if let Ok(s) = Arc::try_unwrap(buf) {
        let mut bytes = s.into_bytes();
        zeroize_bytes(&mut bytes);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(md: &str) -> (HistoryEntry, std::sync::Weak<String>) {
        let arc_md = Arc::new(md.to_string());
        let weak = Arc::downgrade(&arc_md);
        let e = HistoryEntry {
            markdown: arc_md,
            doc: Arc::new(MarkdownDoc { blocks: Vec::new() }),
            model: "m-test".into(),
            label: "Capture".into(),
        };
        (e, weak)
    }

    #[test]
    fn zeroize_helpers_wipe_bytes_and_report_arc_ownership() {
        let mut bytes = vec![0xAAu8, 0x55, 0x11, 0xFF];
        zeroize_bytes(&mut bytes);
        assert!(bytes.iter().all(|&b| b == 0));

        let mut s = String::from("secret-markdown-buffer");
        zeroize_string(&mut s);
        assert!(s.is_empty());
        assert_eq!(s.capacity(), 0);

        let arc = Arc::new("secret-capture".to_string());
        let weak = Arc::downgrade(&arc);
        let shared = Arc::clone(&arc);
        assert!(!zeroize_arc_string(arc));
        assert!(weak.upgrade().is_some());
        assert!(zeroize_arc_string(shared));
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn history_ring_evicts_oldest_beyond_five_and_zeroizes() {
        let mut ring = HistoryRing::default();
        let (e1, w1) = entry("ans-1");
        let (e2, w2) = entry("ans-2");
        assert_eq!(ring.push(e1), None);
        assert_eq!(ring.push(e2), None);
        for i in 3..=5 {
            let (e, _) = entry(&format!("ans-{i}"));
            assert_eq!(ring.push(e), None);
        }
        assert_eq!(ring.len(), 5);
        assert_eq!(ring.cursor(), Some(4));

        let (e6, _) = entry("ans-6");
        assert_eq!(ring.push(e6), Some(true));
        assert_eq!(ring.len(), 5);
        assert!(w1.upgrade().is_none());
        assert!(w2.upgrade().is_some());
        assert_eq!(ring.current().unwrap().markdown.as_str(), "ans-6");
        assert_eq!(ring.entries[0].markdown.as_str(), "ans-2");
    }

    #[test]
    fn history_ring_prev_next_navigation_clamps_bounds() {
        let mut ring = HistoryRing::default();
        for i in 1..=3 {
            let (e, _) = entry(&format!("ans-{i}"));
            ring.push(e);
        }
        assert_eq!(ring.cursor(), Some(2));
        assert_eq!(ring.step_prev().unwrap().markdown.as_str(), "ans-2");
        assert_eq!(ring.cursor(), Some(1));
        assert_eq!(ring.step_prev().unwrap().markdown.as_str(), "ans-1");
        assert_eq!(ring.cursor(), Some(0));
        assert!(ring.step_prev().is_none());
        assert_eq!(ring.cursor(), Some(0));

        assert_eq!(ring.step_next().unwrap().markdown.as_str(), "ans-2");
        assert_eq!(ring.cursor(), Some(1));
        assert_eq!(ring.step_next().unwrap().markdown.as_str(), "ans-3");
        assert_eq!(ring.cursor(), Some(2));
        assert!(ring.step_next().is_none());
        assert_eq!(ring.cursor(), Some(2));
    }

    #[test]
    fn app_core_clear_capture_ram_zeroizes_capture_markdown_and_history() {
        let rt = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let core = AppCore::new(rt.handle().clone(), Settings::default(), false);

        let cap = Arc::new("secret-base64-image".to_string());
        let cap_weak = Arc::downgrade(&cap);
        *core.last_capture.lock().unwrap() = Some(cap);

        let mut h_weaks = Vec::new();
        {
            let mut h = core.history.lock().unwrap();
            for i in 1..=3 {
                let (e, w) = entry(&format!("hist-{i}"));
                h_weaks.push(w);
                h.push(e);
            }
        }

        core.clear_capture_ram();
        assert!(core.last_capture.lock().unwrap().is_none());
        assert!(core.history.lock().unwrap().is_empty());
        assert!(cap_weak.upgrade().is_none());
        assert!(h_weaks.iter().all(|w| w.upgrade().is_none()));
    }

    #[test]
    fn zeroize_string_guard_exposes_str_and_drops_cleanly() {
        let mut z = ZeroizeString::new(String::from("sk-secret-key"));
        assert_eq!(z.as_str(), "sk-secret-key");
        zeroize_string(&mut z.0);
        assert!(z.as_str().is_empty());
        assert_eq!(z.0.capacity(), 0);
        drop(ZeroizeString::new(String::from("dropped-secret")));
    }
}
