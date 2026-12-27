pub const SINGLE_INSTANCE_MUTEX: &str = r"Local\MarkOverlaySingleInstance";
const WIN32_ERROR_ACCESS_DENIED: u32 = 5;
const WIN32_ERROR_ALREADY_EXISTS: u32 = 183;

pub fn is_duplicate_instance_error(win32_error: u32) -> bool {
    matches!(
        win32_error,
        WIN32_ERROR_ALREADY_EXISTS | WIN32_ERROR_ACCESS_DENIED
    )
}

pub fn encode_utf16_nul(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn decode_utf16_nul(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end]).replace("\r\n", "\n")
}

#[cfg(target_os = "windows")]
mod win {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, GlobalFree, ERROR_ACCESS_DENIED, HANDLE, HGLOBAL, HWND,
    };
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, IsWindowVisible, SetForegroundWindow, SetWindowDisplayAffinity,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE, HWND_TOPMOST, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE,
        WINDOW_DISPLAY_AFFINITY, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    const WDA_EXCLUDEFROMCAPTURE: WINDOW_DISPLAY_AFFINITY = WINDOW_DISPLAY_AFFINITY(0x0000_0011);
    const CF_UNICODETEXT: u32 = 13;

    pub fn is_window_visible(hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd).as_bool() }
    }

    pub fn apply_capture_exclusion(hwnd: HWND) -> Result<(), String> {
        unsafe { SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) }
            .map_err(|e| format!("SetWindowDisplayAffinity failed: {e}"))
    }

    /// Keep WS_EX_LAYERED set in both modes so UpdateLayeredWindow never loses its alpha surface.
    pub fn apply_mode(hwnd: HWND, interactive: bool) -> Result<(), String> {
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let base = (ex | (WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0) as isize)
                & !(WS_EX_APPWINDOW.0 as isize);
            let stealth_only = (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as isize;
            let next = if interactive {
                base & !stealth_only
            } else {
                base | stealth_only
            };
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOACTIVATE,
            );
        }

        apply_capture_exclusion(hwnd)
    }

    pub fn hide_window(hwnd: HWND) -> Result<(), String> {
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        Ok(())
    }

    pub fn focus_window(hwnd: HWND) -> Result<(), String> {
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let _ = SetForegroundWindow(hwnd);
            }
        }
        Ok(())
    }

    pub fn show_window_no_activate(hwnd: HWND, interactive: bool) -> Result<(), String> {
        // Apply stealth bits and WDA_EXCLUDEFROMCAPTURE before showing so zero unmasked frames appear.
        apply_mode(hwnd, interactive)?;
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        // DWM can reset WDA_EXCLUDEFROMCAPTURE across hide/show transitions, so re-apply immediately.
        apply_mode(hwnd, interactive)
    }

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn open_clipboard_retry() -> Result<ClipboardGuard, String> {
        let mut last_err = String::new();
        for attempt in 0..5 {
            match unsafe { OpenClipboard(None) } {
                Ok(()) => return Ok(ClipboardGuard),
                Err(e) => {
                    last_err = format!("OpenClipboard failed: {e}");
                    if attempt < 4 {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                }
            }
        }
        Err(last_err)
    }

    pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
        let utf16 = super::encode_utf16_nul(text);
        let byte_len = utf16
            .len()
            .checked_mul(std::mem::size_of::<u16>())
            .ok_or_else(|| "clipboard text too large".to_string())?;

        let _guard = open_clipboard_retry()?;

        unsafe { EmptyClipboard() }.map_err(|e| format!("EmptyClipboard failed: {e}"))?;
        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) }
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;

        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            unsafe {
                let _ = GlobalFree(Some(hglobal));
            }
            return Err("GlobalLock failed".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr as *mut u16, utf16.len());
            // GlobalUnlock returns FALSE when lock count reaches 0, which windows-rs surfaces as Err.
            let _ = GlobalUnlock(hglobal);
        }

        if let Err(e) = unsafe { SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hglobal.0))) } {
            unsafe {
                let _ = GlobalFree(Some(hglobal));
            }
            return Err(format!("SetClipboardData failed: {e}"));
        }

        Ok(())
    }

    pub fn read_text_from_clipboard() -> Result<String, String> {
        let _guard = open_clipboard_retry()?;
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) }
            .map_err(|e| format!("GetClipboardData failed: {e}"))?;
        let hglobal = HGLOBAL(handle.0);
        let size_bytes = unsafe { GlobalSize(hglobal) };
        let u16_len = size_bytes / std::mem::size_of::<u16>();
        if u16_len == 0 {
            return Ok(String::new());
        }
        let ptr = unsafe { GlobalLock(hglobal) } as *const u16;
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        let text = unsafe {
            let slice = std::slice::from_raw_parts(ptr, u16_len);
            let s = super::decode_utf16_nul(slice);
            let _ = GlobalUnlock(hglobal);
            s
        };
        Ok(text)
    }

    pub struct SingleInstanceGuard {
        handle: Option<HANDLE>,
    }

    impl SingleInstanceGuard {
        pub(super) fn empty() -> Self {
            Self { handle: None }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if let Some(handle) = self.handle.take() {
                unsafe {
                    let _ = CloseHandle(handle);
                }
            }
        }
    }

    pub fn acquire_named_mutex(name: &str) -> Result<Option<SingleInstanceGuard>, String> {
        if name.is_empty() {
            return Err("mutex name must not be empty".into());
        }
        let wide = super::encode_utf16_nul(name);
        // bInitialOwner=false avoids abandoned-mutex state on crash; closing the last handle releases the mutex.
        match unsafe { CreateMutexW(None, false, PCWSTR(wide.as_ptr())) } {
            Ok(handle) => {
                let last = unsafe { GetLastError() }.0;
                if super::is_duplicate_instance_error(last) {
                    unsafe {
                        let _ = CloseHandle(handle);
                    }
                    Ok(None)
                } else {
                    Ok(Some(SingleInstanceGuard {
                        handle: Some(handle),
                    }))
                }
            }
            Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Ok(None),
            Err(e) => Err(format!("CreateMutexW failed: {e}")),
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win {
    use windows::Win32::Foundation::HWND;

    pub struct SingleInstanceGuard;

    impl SingleInstanceGuard {
        pub(super) fn empty() -> Self {
            Self
        }
    }

    pub fn acquire_named_mutex(name: &str) -> Result<Option<SingleInstanceGuard>, String> {
        if name.is_empty() {
            return Err("mutex name must not be empty".into());
        }
        Ok(Some(SingleInstanceGuard))
    }

    pub fn is_window_visible(_hwnd: HWND) -> bool {
        false
    }

    pub fn apply_capture_exclusion(_hwnd: HWND) -> Result<(), String> {
        Ok(())
    }

    pub fn apply_mode(_hwnd: HWND, _interactive: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn hide_window(_hwnd: HWND) -> Result<(), String> {
        Ok(())
    }

    pub fn focus_window(_hwnd: HWND) -> Result<(), String> {
        Ok(())
    }

    pub fn show_window_no_activate(_hwnd: HWND, _interactive: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn copy_text_to_clipboard(_text: &str) -> Result<(), String> {
        Err("clipboard copy is only supported on Windows".into())
    }

    pub fn read_text_from_clipboard() -> Result<String, String> {
        Err("clipboard paste is only supported on Windows".into())
    }
}

pub use win::{
    apply_capture_exclusion, apply_mode, copy_text_to_clipboard, focus_window, hide_window,
    is_window_visible, read_text_from_clipboard, show_window_no_activate, SingleInstanceGuard,
};

pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    match win::acquire_named_mutex(SINGLE_INSTANCE_MUTEX) {
        Ok(guard) => guard,
        // Fail open on unexpected kernel error rather than blocking launch.
        Err(_) => Some(SingleInstanceGuard::empty()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_utf16_nul_handles_ascii_cyrillic_emoji_and_empty() {
        assert_eq!(encode_utf16_nul(""), vec![0]);
        assert_eq!(
            encode_utf16_nul("abc"),
            vec![b'a' as u16, b'b' as u16, b'c' as u16, 0]
        );
        assert_eq!(encode_utf16_nul("Пр"), vec![0x041F, 0x0440, 0]);
        assert_eq!(encode_utf16_nul("🚀"), vec![0xD83D, 0xDE80, 0]);
    }

    #[test]
    fn decode_utf16_nul_stops_at_nul_and_normalizes_crlf() {
        let mut raw = "a\r\nb".encode_utf16().collect::<Vec<_>>();
        raw.push(0);
        raw.extend("ignored".encode_utf16());
        assert_eq!(decode_utf16_nul(&raw), "a\nb");
        assert_eq!(decode_utf16_nul(&[0]), "");
    }

    #[test]
    fn duplicate_instance_error_and_mutex_name_helpers() {
        assert_eq!(SINGLE_INSTANCE_MUTEX, r"Local\MarkOverlaySingleInstance");
        assert_eq!(encode_utf16_nul(SINGLE_INSTANCE_MUTEX).last(), Some(&0));
        assert!(is_duplicate_instance_error(183));
        assert!(is_duplicate_instance_error(5));
        assert!(!is_duplicate_instance_error(0));
        assert!(!is_duplicate_instance_error(2));
        assert!(win::acquire_named_mutex("").is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn named_mutex_blocks_second_acquire_until_dropped() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!(
            r"Local\MarkSingleInstanceTest_{}_{}",
            std::process::id(),
            nanos
        );

        let g1 = win::acquire_named_mutex(&name).unwrap();
        assert!(g1.is_some());
        assert!(win::acquire_named_mutex(&name).unwrap().is_none());
        drop(g1);
        let g2 = win::acquire_named_mutex(&name).unwrap();
        assert!(g2.is_some());
    }
}
