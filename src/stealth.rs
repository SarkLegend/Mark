pub const SINGLE_INSTANCE_MUTEX: &str = r"Local\MarkOverlaySingleInstance";
pub const MAX_CLIPBOARD_BYTES: usize = 2 * 1024 * 1024;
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

pub fn utf16_byte_len(u16_len: usize) -> Option<usize> {
    u16_len.checked_mul(std::mem::size_of::<u16>())
}

pub fn check_clipboard_byte_len(size_bytes: usize) -> Result<usize, String> {
    if size_bytes > MAX_CLIPBOARD_BYTES {
        return Err(format!(
            "clipboard text exceeded {} MiB limit",
            MAX_CLIPBOARD_BYTES / (1024 * 1024)
        ));
    }
    Ok(size_bytes / std::mem::size_of::<u16>())
}

fn normalize_crlf(mut decoded: String) -> String {
    if !decoded.contains("\r\n") {
        return decoded;
    }
    let mut normalized = String::with_capacity(decoded.len());
    let mut rest = decoded.as_str();
    while let Some(idx) = rest.find("\r\n") {
        normalized.push_str(&rest[..idx]);
        normalized.push('\n');
        rest = &rest[idx + 2..];
    }
    normalized.push_str(rest);
    crate::core::zeroize_string(&mut decoded);
    normalized
}

pub fn decode_utf16_nul(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    normalize_crlf(String::from_utf16_lossy(&slice[..end]))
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

    pub(super) struct GlobalMemGuard(Option<HGLOBAL>);

    impl GlobalMemGuard {
        pub(super) fn handle(&self) -> HGLOBAL {
            self.0.unwrap_or_default()
        }

        fn disarm(&mut self) {
            self.0 = None;
        }
    }

    impl Drop for GlobalMemGuard {
        fn drop(&mut self) {
            if let Some(h) = self.0.take() {
                unsafe {
                    let _ = GlobalFree(Some(h));
                }
            }
        }
    }

    pub(super) fn alloc_utf16_hglobal(text: &str) -> Result<GlobalMemGuard, String> {
        let utf16 = super::encode_utf16_nul(text);
        let byte_len = super::utf16_byte_len(utf16.len())
            .ok_or_else(|| "clipboard text too large".to_string())?;

        let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) }
            .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let mem = GlobalMemGuard(Some(hglobal));

        let ptr = unsafe { GlobalLock(mem.handle()) };
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr as *mut u16, utf16.len());
            // GlobalUnlock returns FALSE when lock count reaches 0, which windows-rs surfaces as Err.
            let _ = GlobalUnlock(mem.handle());
        }

        Ok(mem)
    }

    pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
        let mut mem = alloc_utf16_hglobal(text)?;
        let _guard = open_clipboard_retry()?;
        unsafe { EmptyClipboard() }.map_err(|e| format!("EmptyClipboard failed: {e}"))?;
        unsafe { SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.handle().0))) }
            .map_err(|e| format!("SetClipboardData failed: {e}"))?;
        mem.disarm();
        Ok(())
    }

    pub fn read_text_from_clipboard() -> Result<String, String> {
        let _guard = open_clipboard_retry()?;
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) }
            .map_err(|e| format!("GetClipboardData failed: {e}"))?;
        let hglobal = HGLOBAL(handle.0);
        let size_bytes = unsafe { GlobalSize(hglobal) };
        let u16_len = super::check_clipboard_byte_len(size_bytes)?;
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
    fn normalize_crlf_avoids_copy_without_crlf_and_normalizes_crlf() {
        for plain in ["sk-plain-secret", "line1\nline2", "standalone\rcr"] {
            let s = String::from(plain);
            let orig_ptr = s.as_ptr();
            let orig_cap = s.capacity();
            let out = normalize_crlf(s);
            assert_eq!(out, plain);
            assert_eq!(out.as_ptr(), orig_ptr, "expected no reallocation for {plain:?}");
            assert_eq!(out.capacity(), orig_cap, "expected same capacity for {plain:?}");
        }

        for (raw, expected) in [
            ("sk-secret\r\n", "sk-secret\n"),
            ("a\r\nb\r\nc", "a\nb\nc"),
            ("\r\n\r\n", "\n\n"),
            ("a\r\r\nb", "a\r\nb"),
        ] {
            let s = String::from(raw);
            let orig_len = s.len();
            let out = normalize_crlf(s);
            assert_eq!(out, expected);
            assert!(
                out.capacity() <= orig_len,
                "expected pre-sized buffer without growth for {raw:?}: len={orig_len}, cap={}",
                out.capacity()
            );
        }

        let nul_before_crlf: Vec<u16> = "sk-ok\0\r\n".encode_utf16().collect();
        assert_eq!(decode_utf16_nul(&nul_before_crlf), "sk-ok");
    }

    #[test]
    fn check_clipboard_byte_len_rejects_oversized_payloads() {
        assert_eq!(check_clipboard_byte_len(0), Ok(0));
        assert_eq!(check_clipboard_byte_len(1), Ok(0));
        assert_eq!(check_clipboard_byte_len(2), Ok(1));
        assert_eq!(
            check_clipboard_byte_len(MAX_CLIPBOARD_BYTES),
            Ok(MAX_CLIPBOARD_BYTES / 2)
        );
        let err = check_clipboard_byte_len(MAX_CLIPBOARD_BYTES + 1).unwrap_err();
        assert!(err.contains("2 MiB"), "unexpected error: {err}");
        assert!(check_clipboard_byte_len(usize::MAX).is_err());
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

    #[test]
    fn utf16_byte_len_checks_overflow_bounds() {
        assert_eq!(utf16_byte_len(0), Some(0));
        assert_eq!(utf16_byte_len(1), Some(2));
        assert_eq!(utf16_byte_len(usize::MAX / 2), Some(usize::MAX - 1));
        assert_eq!(utf16_byte_len(usize::MAX / 2 + 1), None);
        assert_eq!(utf16_byte_len(usize::MAX), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn alloc_utf16_hglobal_populates_unlocked_buffer_without_touching_clipboard() {
        use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

        for sample in ["", "hello", "Пр 🚀"] {
            let expected = encode_utf16_nul(sample);
            let mem = win::alloc_utf16_hglobal(sample).unwrap();
            let size = unsafe { GlobalSize(mem.handle()) };
            assert!(size >= expected.len() * std::mem::size_of::<u16>());
            let ptr = unsafe { GlobalLock(mem.handle()) } as *const u16;
            assert!(!ptr.is_null());
            unsafe {
                let slice = std::slice::from_raw_parts(ptr, expected.len());
                assert_eq!(slice, expected.as_slice());
                let _ = GlobalUnlock(mem.handle());
            }
            drop(mem);
        }
    }
}
