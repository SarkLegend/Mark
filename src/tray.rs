use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, LoadIconW, PostMessageW,
    SetForegroundWindow, TrackPopupMenu, IDI_APPLICATION, MF_SEPARATOR, MF_STRING, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_NULL,
};

pub const WM_APP_TRAY: u32 = 0x8000 + 2;
pub const TRAY_ICON_ID: u32 = 1;

pub const IDM_SHOW_HIDE: usize = 1001;
pub const IDM_TOGGLE_MODE: usize = 1002;
pub const IDM_HIDE_TRAY: usize = 1003;
pub const IDM_QUIT: usize = 1004;

pub struct TrayIcon {
    hwnd: HWND,
    hinstance: HINSTANCE,
    added: bool,
    visible: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, hinstance: HINSTANCE) -> Self {
        Self {
            hwnd,
            hinstance,
            added: false,
            visible: false,
        }
    }

    fn build_data(&self) -> NOTIFYICONDATAW {
        let icon = unsafe {
            LoadIconW(Some(self.hinstance), PCWSTR(std::ptr::without_provenance(1)))
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))
                .unwrap_or_default()
        };
        let mut tip = [0u16; 128];
        for (dst, src) in tip.iter_mut().zip("Mark".encode_utf16()) {
            *dst = src;
        }
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: icon,
            szTip: tip,
            ..Default::default()
        }
    }

    pub fn show(&mut self) -> Result<(), String> {
        self.visible = true;
        if self.added {
            return Ok(());
        }
        let data = self.build_data();
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() } {
            self.added = true;
            Ok(())
        } else {
            Err("Shell_NotifyIconW(NIM_ADD) failed".into())
        }
    }

    pub fn hide(&mut self) {
        self.visible = false;
        if !self.added {
            return;
        }
        let data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
        self.added = false;
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<bool, String> {
        if visible {
            self.show()?;
        } else {
            self.hide();
        }
        Ok(self.visible)
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn recreate_if_visible(&mut self) {
        if self.visible {
            self.added = false;
            let _ = self.show();
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.hide();
    }
}

pub fn show_context_menu(hwnd: HWND) -> Option<usize> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let _ = AppendMenuW(menu, MF_STRING, IDM_SHOW_HIDE, w!("Show / Hide"));
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            IDM_TOGGLE_MODE,
            w!("Toggle Stealth / Interactive"),
        );
        let _ = AppendMenuW(menu, MF_STRING, IDM_HIDE_TRAY, w!("Hide Tray Icon"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, IDM_QUIT, w!("Quit"));

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        (cmd.0 > 0).then_some(cmd.0 as usize)
    }
}
