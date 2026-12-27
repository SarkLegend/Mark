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
    StreamStarted,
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
    pub last_markdown: Mutex<String>,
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
            last_markdown: Mutex::new(String::new()),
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
        if let Ok(mut md) = self.last_markdown.lock() {
            md.clear();
        }
    }
}

pub fn zeroize_arc_string(buf: Arc<String>) {
    if let Ok(s) = Arc::try_unwrap(buf) {
        let mut bytes = s.into_bytes();
        bytes.fill(0);
        std::hint::black_box(&bytes);
    }
}
