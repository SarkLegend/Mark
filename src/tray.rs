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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct TrayState {
    wanted: bool,
    added: bool,
}

impl TrayState {
    fn show_with(&mut self, add: impl FnOnce() -> bool) -> Result<(), String> {
        self.wanted = true;
        if self.added {
            return Ok(());
        }
        if add() {
            self.added = true;
            Ok(())
        } else {
            self.added = false;
            Err("Shell_NotifyIconW(NIM_ADD) failed".into())
        }
    }

    fn hide_with(&mut self, delete: impl FnOnce()) {
        self.wanted = false;
        if !self.added {
            return;
        }
        delete();
        self.added = false;
    }

    fn set_visible_with(
        &mut self,
        visible: bool,
        add: impl FnOnce() -> bool,
        delete: impl FnOnce(),
    ) -> Result<bool, String> {
        if visible {
            self.show_with(add)?;
        } else {
            self.hide_with(delete);
        }
        Ok(self.added)
    }

    fn is_visible(&self) -> bool {
        self.added
    }

    fn recreate_if_visible_with(&mut self, add: impl FnOnce() -> bool) -> Result<(), String> {
        if self.wanted {
            self.added = false;
            self.show_with(add)?;
        }
        Ok(())
    }
}

pub struct TrayIcon {
    hwnd: HWND,
    hinstance: HINSTANCE,
    state: TrayState,
}

impl TrayIcon {
    pub fn new(hwnd: HWND, hinstance: HINSTANCE) -> Self {
        Self {
            hwnd,
            hinstance,
            state: TrayState::default(),
        }
    }

    fn build_data(hwnd: HWND, hinstance: HINSTANCE) -> NOTIFYICONDATAW {
        let icon = unsafe {
            LoadIconW(Some(hinstance), PCWSTR(std::ptr::without_provenance(1)))
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))
                .unwrap_or_default()
        };
        let mut tip = [0u16; 128];
        for (dst, src) in tip.iter_mut().zip("Mark".encode_utf16()) {
            *dst = src;
        }
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: icon,
            szTip: tip,
            ..Default::default()
        }
    }

    fn delete_icon(hwnd: HWND) {
        let data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    pub fn show(&mut self) -> Result<(), String> {
        let (hwnd, hinstance) = (self.hwnd, self.hinstance);
        self.state.show_with(|| {
            let data = Self::build_data(hwnd, hinstance);
            unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() }
        })
    }

    pub fn hide(&mut self) {
        let hwnd = self.hwnd;
        self.state.hide_with(|| Self::delete_icon(hwnd));
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<bool, String> {
        let (hwnd, hinstance) = (self.hwnd, self.hinstance);
        self.state.set_visible_with(
            visible,
            || {
                let data = Self::build_data(hwnd, hinstance);
                unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() }
            },
            || Self::delete_icon(hwnd),
        )
    }

    pub fn is_visible(&self) -> bool {
        self.state.is_visible()
    }

    pub fn recreate_if_visible(&mut self) {
        let (hwnd, hinstance) = (self.hwnd, self.hinstance);
        let _ = self.state.recreate_if_visible_with(|| {
            let data = Self::build_data(hwnd, hinstance);
            unsafe { Shell_NotifyIconW(NIM_ADD, &data).as_bool() }
        });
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn tray_state_show_failure_leaves_invisible_and_allows_retry() {
        let mut st = TrayState::default();
        assert!(!st.is_visible());

        let calls = Cell::new(0);
        let err = st.show_with(|| {
            calls.set(calls.get() + 1);
            false
        });
        assert!(err.is_err());
        assert_eq!(calls.get(), 1);
        assert!(!st.is_visible());

        // Next ToggleTray computes !is_visible() == true and retries show().
        let next = !st.is_visible();
        assert!(next);
        let ok = st.set_visible_with(
            next,
            || {
                calls.set(calls.get() + 1);
                true
            },
            || panic!("hide must not be called when retrying show"),
        );
        assert_eq!(ok, Ok(true));
        assert_eq!(calls.get(), 2);
        assert!(st.is_visible());
    }

    #[test]
    fn tray_state_show_when_visible_is_noop() {
        let mut st = TrayState::default();
        assert_eq!(st.show_with(|| true), Ok(()));
        assert!(st.is_visible());
        assert_eq!(st.show_with(|| panic!("already added")), Ok(()));
        assert!(st.is_visible());
    }

    #[test]
    fn tray_state_recreate_if_visible_retries_failed_startup_and_respects_hide() {
        let mut st = TrayState::default();
        assert!(st.show_with(|| false).is_err());
        assert!(!st.is_visible());

        // TaskbarCreated after failed startup show retries because wanted is still true.
        assert_eq!(st.recreate_if_visible_with(|| true), Ok(()));
        assert!(st.is_visible());

        // Failed recreate resets visible/added to false while keeping wanted true.
        assert!(st.recreate_if_visible_with(|| false).is_err());
        assert!(!st.is_visible());

        // Explicit hide clears wanted so TaskbarCreated does not re-add.
        st.hide_with(|| panic!("delete must not run when not added"));
        assert!(!st.is_visible());
        assert_eq!(
            st.recreate_if_visible_with(|| panic!("must not recreate after hide")),
            Ok(())
        );
    }

    #[test]
    fn tray_state_hide_deletes_only_when_added() {
        let mut st = TrayState::default();
        let deletes = Cell::new(0);
        st.hide_with(|| deletes.set(deletes.get() + 1));
        assert_eq!(deletes.get(), 0);

        assert_eq!(st.show_with(|| true), Ok(()));
        st.hide_with(|| deletes.set(deletes.get() + 1));
        assert_eq!(deletes.get(), 1);
        assert!(!st.is_visible());

        st.hide_with(|| deletes.set(deletes.get() + 1));
        assert_eq!(deletes.get(), 1);
    }
}
