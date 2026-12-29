use crate::ai;
use crate::capture::{self, PendingSnip};
use crate::core::{AppCore, UiEvent};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) struct SnipGate {
    gen: AtomicU64,
    active: AtomicBool,
}

pub(crate) struct SnipGuard<'a> {
    gate: &'a SnipGate,
    gen: u64,
}

impl SnipGate {
    pub const fn new() -> Self {
        Self {
            gen: AtomicU64::new(0),
            active: AtomicBool::new(false),
        }
    }

    pub fn next_generation(&self) -> u64 {
        self.gen.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn cancel(&self) -> u64 {
        self.gen.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn is_current(&self, gen: u64) -> bool {
        self.gen.load(Ordering::SeqCst) == gen
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn acquire_for_generation(
        &self,
        gen: u64,
        timeout: Duration,
        mut on_wait: impl FnMut(),
    ) -> Option<SnipGuard<'_>> {
        let deadline = Instant::now() + timeout;
        loop {
            if !self.is_current(gen) {
                return None;
            }
            if self
                .active
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                if self.is_current(gen) {
                    return Some(SnipGuard { gate: self, gen });
                }
                self.active.store(false, Ordering::SeqCst);
                return None;
            }
            on_wait();
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl SnipGuard<'_> {
    pub fn is_current(&self) -> bool {
        self.gate.is_current(self.gen)
    }

    pub fn generation(&self) -> u64 {
        self.gen
    }
}

impl Drop for SnipGuard<'_> {
    fn drop(&mut self) {
        self.gate.active.store(false, Ordering::SeqCst);
    }
}

static SNIP_GATE: SnipGate = SnipGate::new();

pub fn begin_snip_session() -> u64 {
    let gen = SNIP_GATE.next_generation();
    win::post_close_active_hwnd();
    gen
}

pub fn is_snip_session_current(gen: u64) -> bool {
    SNIP_GATE.is_current(gen)
}

pub(crate) fn should_crop_snip(
    guard: &SnipGuard<'_>,
    selected: Option<(i32, i32, i32, i32)>,
) -> Option<(i32, i32, i32, i32)> {
    guard.is_current().then_some(selected).flatten()
}

pub(crate) fn take_encoded_snip_if_current(
    gate: &SnipGate,
    gen: u64,
    mut encoded: crate::core::ZeroizeString,
) -> Option<String> {
    if gate.is_current(gen) {
        Some(std::mem::take(&mut encoded.0))
    } else {
        None
    }
}

pub fn cancel_active_snip() {
    SNIP_GATE.cancel();
    win::post_close_active_hwnd();
}

pub fn clamp_drag_point(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    (x.clamp(0, w.max(0)), y.clamp(0, h.max(0)))
}

pub fn normalized_rect(ax: i32, ay: i32, bx: i32, by: i32) -> (i32, i32, i32, i32) {
    (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
}

#[allow(clippy::too_many_arguments)]
pub fn place_badge_origin(
    rx0: i32,
    ry0: i32,
    ry1: i32,
    pill_w: i32,
    pill_h: i32,
    img_w: i32,
    img_h: i32,
    gap: i32,
) -> (i32, i32) {
    let max_x = (img_w - pill_w - gap).max(gap);
    let max_y = (img_h - pill_h - gap).max(gap);
    let x = rx0.clamp(gap, max_x);
    let y = if ry0 - pill_h - gap >= gap {
        ry0 - pill_h - gap
    } else if ry1 + gap + pill_h <= img_h - gap {
        ry1 + gap
    } else {
        (ry0 + gap).clamp(gap, max_y)
    };
    (x, y)
}

pub type PixelRect = (i32, i32, i32, i32);

pub fn clamp_rect(rect: PixelRect, img_w: i32, img_h: i32) -> Option<PixelRect> {
    let w = img_w.max(0);
    let h = img_h.max(0);
    let l = rect.0.clamp(0, w);
    let t = rect.1.clamp(0, h);
    let r = rect.2.clamp(0, w);
    let b = rect.3.clamp(0, h);
    (r > l && b > t).then_some((l, t, r, b))
}

pub fn union_rects(a: Option<PixelRect>, b: Option<PixelRect>) -> Option<PixelRect> {
    match (a, b) {
        (Some(x), Some(y)) => Some((x.0.min(y.0), x.1.min(y.1), x.2.max(y.2), x.3.max(y.3))),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

pub fn intersect_rect(a: PixelRect, b: PixelRect) -> Option<PixelRect> {
    let l = a.0.max(b.0);
    let t = a.1.max(b.1);
    let r = a.2.min(b.2);
    let btm = a.3.min(b.3);
    (r > l && btm > t).then_some((l, t, r, btm))
}

pub fn subtract_rect(outer: PixelRect, hole: PixelRect) -> [Option<PixelRect>; 4] {
    let Some(h) = intersect_rect(outer, hole) else {
        return [Some(outer), None, None, None];
    };
    let top = (h.1 > outer.1).then_some((outer.0, outer.1, outer.2, h.1));
    let bottom = (h.3 < outer.3).then_some((outer.0, h.3, outer.2, outer.3));
    let left = (h.0 > outer.0).then_some((outer.0, h.1, h.0, h.3));
    let right = (h.2 < outer.2).then_some((h.2, h.1, outer.2, h.3));
    [top, bottom, left, right]
}

#[allow(clippy::too_many_arguments)]
pub fn selection_dirty_bounds(
    sel: PixelRect,
    badge_w: i32,
    badge_h: i32,
    img_w: i32,
    img_h: i32,
    gap: i32,
) -> Option<PixelRect> {
    if sel.2 <= sel.0 || sel.3 <= sel.1 {
        return None;
    }
    let (raw_bx, by) = place_badge_origin(sel.0, sel.1, sel.3, badge_w, badge_h, img_w, img_h, gap);
    let bx = raw_bx.clamp(0, (img_w - badge_w).max(0));
    let badge = (bx, by, bx + badge_w, by + badge_h);
    union_rects(Some(sel), Some(badge)).and_then(|r| clamp_rect(r, img_w, img_h))
}

pub fn write_bgra_pair_into(rgba: &[u8], bright: &mut [u8], dim: &mut [u8]) {
    let bytes = rgba.len().min(bright.len()).min(dim.len()) & !3;
    for ((src, b_dst), d_dst) in rgba[..bytes]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bright[..bytes].as_chunks_mut::<4>().0.iter_mut())
        .zip(dim[..bytes].as_chunks_mut::<4>().0.iter_mut())
    {
        let (r, g, b) = (src[0], src[1], src[2]);
        *b_dst = [b, g, r, 255];
        *d_dst = [
            ((b as u16 * 135) >> 8) as u8,
            ((g as u16 * 135) >> 8) as u8,
            ((r as u16 * 135) >> 8) as u8,
            255,
        ];
    }
}

#[cfg(test)]
pub fn rgba_to_bgra_pair(rgba: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut bright = vec![0u8; rgba.len()];
    let mut dim = vec![0u8; rgba.len()];
    write_bgra_pair_into(rgba, &mut bright, &mut dim);
    (bright, dim)
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use core::ffi::c_void;
    use std::mem;
    use std::ptr;
    use std::sync::atomic::AtomicIsize;
    use std::sync::Once;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDIBSection,
        CreateFontW, CreatePen, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint,
        FillRect, FrameRect, GetDC, InvalidateRect, ReleaseDC, RoundRect, SelectObject, SetBkMode,
        SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CALCRECT,
        DT_CENTER, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, FONT_CHARSET, FONT_CLIP_PRECISION,
        FONT_OUTPUT_PRECISION, FONT_QUALITY, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, HPEN,
        PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        GetWindowLongPtrW, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SetCursor,
        SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage,
        CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HCURSOR, HWND_TOPMOST, IDC_ARROW,
        MA_NOACTIVATE, MSG, SWP_FRAMECHANGED, SWP_NOACTIVATE, SW_SHOWNOACTIVATE,
        WINDOW_DISPLAY_AFFINITY, WM_CAPTURECHANGED, WM_CLOSE, WM_DESTROY, WM_DPICHANGED,
        WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_PAINT,
        WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WNDCLASSEXW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    const WDA_EXCLUDEFROMCAPTURE: WINDOW_DISPLAY_AFFINITY = WINDOW_DISPLAY_AFFINITY(0x0000_0011);
    const CLASS_NAME: PCWSTR = w!("MarkNativeSnipOverlay");
    static REGISTER_CLASS: Once = Once::new();
    static SNIP_HWND: AtomicIsize = AtomicIsize::new(0);

    struct SnipState {
        img_w: i32,
        img_h: i32,
        scale: f64,
        dim_dc: HDC,
        dim_bmp: HBITMAP,
        dim_old: HGDIOBJ,
        dim_ptr: *mut u8,
        bright_dc: HDC,
        bright_bmp: HBITMAP,
        bright_old: HGDIOBJ,
        bright_ptr: *mut u8,
        pixel_bytes: usize,
        back_dc: HDC,
        back_bmp: HBITMAP,
        back_old: HGDIOBJ,
        font: HFONT,
        cursor: HCURSOR,
        border_brush: HBRUSH,
        corner_brush: HBRUSH,
        pill_bg_brush: HBRUSH,
        badge_pen: HPEN,
        hint_pen: HPEN,
        hint_pill: MeasuredPill,
        hint_rect: PixelRect,
        max_badge_w: i32,
        max_badge_h: i32,
        last_painted_rect: Option<PixelRect>,
        dragging: bool,
        start_x: i32,
        start_y: i32,
        curr_x: i32,
        curr_y: i32,
        selected: Option<(i32, i32, i32, i32)>,
    }

    impl Drop for SnipState {
        fn drop(&mut self) {
            unsafe {
                if !self.dim_dc.is_invalid() {
                    if !self.dim_ptr.is_null() && self.pixel_bytes > 0 {
                        let slice = std::slice::from_raw_parts_mut(self.dim_ptr, self.pixel_bytes);
                        crate::core::zeroize_bytes(slice);
                        self.dim_ptr = ptr::null_mut();
                    }
                    let _ = SelectObject(self.dim_dc, self.dim_old);
                    if !self.dim_bmp.is_invalid() {
                        let _ = DeleteObject(self.dim_bmp.into());
                    }
                    let _ = DeleteDC(self.dim_dc);
                }
                if !self.bright_dc.is_invalid() {
                    if !self.bright_ptr.is_null() && self.pixel_bytes > 0 {
                        let slice =
                            std::slice::from_raw_parts_mut(self.bright_ptr, self.pixel_bytes);
                        crate::core::zeroize_bytes(slice);
                        self.bright_ptr = ptr::null_mut();
                    }
                    let _ = SelectObject(self.bright_dc, self.bright_old);
                    if !self.bright_bmp.is_invalid() {
                        let _ = DeleteObject(self.bright_bmp.into());
                    }
                    let _ = DeleteDC(self.bright_dc);
                }
                if !self.back_dc.is_invalid() {
                    let _ = SelectObject(self.back_dc, self.back_old);
                    if !self.back_bmp.is_invalid() {
                        let _ = DeleteObject(self.back_bmp.into());
                    }
                    let _ = DeleteDC(self.back_dc);
                }
                if !self.font.is_invalid() {
                    let _ = DeleteObject(self.font.into());
                }
                if !self.border_brush.is_invalid() {
                    let _ = DeleteObject(self.border_brush.into());
                }
                if !self.corner_brush.is_invalid() {
                    let _ = DeleteObject(self.corner_brush.into());
                }
                if !self.pill_bg_brush.is_invalid() {
                    let _ = DeleteObject(self.pill_bg_brush.into());
                }
                if !self.badge_pen.is_invalid() {
                    let _ = DeleteObject(self.badge_pen.into());
                }
                if !self.hint_pen.is_invalid() {
                    let _ = DeleteObject(self.hint_pen.into());
                }
            }
        }
    }

    unsafe fn release_dib(dc: HDC, bmp: HBITMAP, old: HGDIOBJ) {
        if !dc.is_invalid() {
            let _ = SelectObject(dc, old);
            if !bmp.is_invalid() {
                let _ = DeleteObject(bmp.into());
            }
            let _ = DeleteDC(dc);
        }
    }

    unsafe fn create_empty_bgra_dib(
        w: i32,
        h: i32,
    ) -> Result<(HDC, HBITMAP, HGDIOBJ, *mut u8), String> {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err("CreateCompatibleDC failed".into());
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut c_void = ptr::null_mut();
        let bmp = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            .map_err(|e| {
                let _ = DeleteDC(dc);
                format!("CreateDIBSection failed: {e}")
            })?;
        if bits_ptr.is_null() {
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            return Err("CreateDIBSection returned null buffer".into());
        }
        let old = SelectObject(dc, bmp.into());
        Ok((dc, bmp, old, bits_ptr as *mut u8))
    }

    fn loword_i32(lp: LPARAM) -> i32 {
        ((lp.0 as usize) & 0xFFFF) as u16 as i16 as i32
    }

    fn hiword_i32(lp: LPARAM) -> i32 {
        (((lp.0 as usize) >> 16) & 0xFFFF) as u16 as i16 as i32
    }

    struct MeasuredPill {
        wide: Vec<u16>,
        w: i32,
        h: i32,
    }

    unsafe fn measure_pill(hdc: HDC, font: HFONT, text: &str, scale: f64) -> MeasuredPill {
        let old_font = SelectObject(hdc, font.into());
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut text_rc = RECT::default();
        let _ = DrawTextW(
            hdc,
            &mut wide,
            &mut text_rc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = SelectObject(hdc, old_font);
        let pad_x = (10.0 * scale).round() as i32;
        let pad_y = (4.0 * scale).round() as i32;
        MeasuredPill {
            wide,
            w: (text_rc.right - text_rc.left) + pad_x * 2,
            h: (text_rc.bottom - text_rc.top) + pad_y * 2,
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_measured_pill(
        hdc: HDC,
        font: HFONT,
        pill: &mut MeasuredPill,
        x: i32,
        top_y: i32,
        bg_brush: HBRUSH,
        border_pen: HPEN,
        fg: COLORREF,
        scale: f64,
    ) {
        let old_font = SelectObject(hdc, font.into());
        let _ = SetBkMode(hdc, TRANSPARENT);
        let _ = SetTextColor(hdc, fg);

        let old_brush = SelectObject(hdc, bg_brush.into());
        let old_pen = SelectObject(hdc, border_pen.into());
        let radius = (10.0 * scale).round() as i32;
        let _ = RoundRect(hdc, x, top_y, x + pill.w, top_y + pill.h, radius, radius);
        let _ = SelectObject(hdc, old_pen);
        let _ = SelectObject(hdc, old_brush);

        let mut draw_rc = RECT {
            left: x,
            top: top_y,
            right: x + pill.w,
            bottom: top_y + pill.h,
        };
        let _ = DrawTextW(
            hdc,
            &mut pill.wide,
            &mut draw_rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        let _ = SelectObject(hdc, old_font);
    }

    unsafe fn invalidate_pixel_rect(hwnd: HWND, rect: Option<PixelRect>) {
        if let Some((left, top, right, bottom)) = rect {
            let rc = RECT {
                left,
                top,
                right,
                bottom,
            };
            let _ = InvalidateRect(Some(hwnd), Some(&rc), false);
        }
    }

    unsafe fn paint_corner_brackets(
        hdc: HDC,
        rx0: i32,
        ry0: i32,
        rx1: i32,
        ry1: i32,
        scale: f64,
        brush: HBRUSH,
    ) {
        let rw = rx1 - rx0;
        let rh = ry1 - ry0;
        if rw < 16 || rh < 16 {
            return;
        }
        let arm = ((12.0 * scale).round() as i32).min(rw / 3).min(rh / 3).max(4);
        let t = ((2.0 * scale).round() as i32).clamp(2, 3);
        let rects = [
            // Top-left
            RECT { left: rx0, top: ry0, right: rx0 + arm, bottom: ry0 + t },
            RECT { left: rx0, top: ry0, right: rx0 + t, bottom: ry0 + arm },
            // Top-right
            RECT { left: rx1 - arm, top: ry0, right: rx1, bottom: ry0 + t },
            RECT { left: rx1 - t, top: ry0, right: rx1, bottom: ry0 + arm },
            // Bottom-left
            RECT { left: rx0, top: ry1 - t, right: rx0 + arm, bottom: ry1 },
            RECT { left: rx0, top: ry1 - arm, right: rx0 + t, bottom: ry1 },
            // Bottom-right
            RECT { left: rx1 - arm, top: ry1 - t, right: rx1, bottom: ry1 },
            RECT { left: rx1 - t, top: ry1 - arm, right: rx1, bottom: ry1 },
        ];
        for rc in rects {
            let _ = FillRect(hdc, &rc, brush);
        }
    }

    unsafe fn paint_snip(hwnd: HWND, st: &mut SnipState) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() {
            let dirty = clamp_rect(
                (ps.rcPaint.left, ps.rcPaint.top, ps.rcPaint.right, ps.rcPaint.bottom),
                st.img_w,
                st.img_h,
            );
            let Some((px0, py0, px1, py1)) = dirty else {
                let _ = EndPaint(hwnd, &ps);
                return;
            };
            let pw = px1 - px0;
            let ph = py1 - py0;

            if st.dragging {
                let (rx0, ry0, rx1, ry1) =
                    normalized_rect(st.start_x, st.start_y, st.curr_x, st.curr_y);
                let rw = rx1 - rx0;
                let rh = ry1 - ry0;
                if rw > 0 && rh > 0 {
                    if let Some((bx0, by0, bx1, by1)) =
                        intersect_rect((rx0, ry0, rx1, ry1), (px0, py0, px1, py1))
                    {
                        for (dx0, dy0, dx1, dy1) in
                            subtract_rect((px0, py0, px1, py1), (bx0, by0, bx1, by1))
                                .into_iter()
                                .flatten()
                        {
                            let _ = BitBlt(
                                st.back_dc,
                                dx0,
                                dy0,
                                dx1 - dx0,
                                dy1 - dy0,
                                Some(st.dim_dc),
                                dx0,
                                dy0,
                                SRCCOPY,
                            );
                        }
                        let _ = BitBlt(
                            st.back_dc,
                            bx0,
                            by0,
                            bx1 - bx0,
                            by1 - by0,
                            Some(st.bright_dc),
                            bx0,
                            by0,
                            SRCCOPY,
                        );
                    } else {
                        let _ = BitBlt(
                            st.back_dc,
                            px0,
                            py0,
                            pw,
                            ph,
                            Some(st.dim_dc),
                            px0,
                            py0,
                            SRCCOPY,
                        );
                    }

                    let outer = RECT {
                        left: rx0,
                        top: ry0,
                        right: rx1,
                        bottom: ry1,
                    };
                    let _ = FrameRect(st.back_dc, &outer, st.border_brush);
                    paint_corner_brackets(
                        st.back_dc,
                        rx0,
                        ry0,
                        rx1,
                        ry1,
                        st.scale,
                        st.corner_brush,
                    );

                    let label = format!("{rw} \u{00D7} {rh} px");
                    let mut pill = measure_pill(st.back_dc, st.font, &label, st.scale);
                    let gap = (6.0 * st.scale).round() as i32;
                    let (raw_bx, badge_y) = place_badge_origin(
                        rx0,
                        ry0,
                        ry1,
                        pill.w,
                        pill.h,
                        st.img_w,
                        st.img_h,
                        gap,
                    );
                    let badge_x = raw_bx.clamp(0, (st.img_w - pill.w).max(0));
                    let badge_rect = (badge_x, badge_y, badge_x + pill.w, badge_y + pill.h);
                    draw_measured_pill(
                        st.back_dc,
                        st.font,
                        &mut pill,
                        badge_x,
                        badge_y,
                        st.pill_bg_brush,
                        st.badge_pen,
                        COLORREF(0x00FD_D27D),
                        st.scale,
                    );
                    st.last_painted_rect = union_rects(Some((rx0, ry0, rx1, ry1)), Some(badge_rect))
                        .and_then(|r| clamp_rect(r, st.img_w, st.img_h));
                } else {
                    let _ = BitBlt(
                        st.back_dc,
                        px0,
                        py0,
                        pw,
                        ph,
                        Some(st.dim_dc),
                        px0,
                        py0,
                        SRCCOPY,
                    );
                    st.last_painted_rect = None;
                }
            } else {
                let _ = BitBlt(
                    st.back_dc,
                    px0,
                    py0,
                    pw,
                    ph,
                    Some(st.dim_dc),
                    px0,
                    py0,
                    SRCCOPY,
                );
                let back_dc = st.back_dc;
                let font = st.font;
                let bg_brush = st.pill_bg_brush;
                let hint_pen = st.hint_pen;
                let scale = st.scale;
                let (hx, hy, _, _) = st.hint_rect;
                draw_measured_pill(
                    back_dc,
                    font,
                    &mut st.hint_pill,
                    hx,
                    hy,
                    bg_brush,
                    hint_pen,
                    COLORREF(0x00F0_E8E2),
                    scale,
                );
                st.last_painted_rect = Some(st.hint_rect);
            }

            let _ = BitBlt(
                hdc,
                px0,
                py0,
                pw,
                ph,
                Some(st.back_dc),
                px0,
                py0,
                SRCCOPY,
            );
        }
        let _ = EndPaint(hwnd, &ps);
    }

    unsafe extern "system" fn snip_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SnipState;
        if ptr.is_null() {
            return match msg {
                WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
                WM_ERASEBKGND => LRESULT(1),
                WM_CLOSE => {
                    let _ = DestroyWindow(hwnd);
                    LRESULT(0)
                }
                WM_DESTROY => {
                    PostQuitMessage(0);
                    LRESULT(0)
                }
                _ => DefWindowProcW(hwnd, msg, wparam, lparam),
            };
        }

        let st = &mut *ptr;
        match msg {
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_SETCURSOR => {
                if !st.cursor.is_invalid() {
                    let _ = SetCursor(Some(st.cursor));
                }
                LRESULT(1)
            }
            WM_DPICHANGED => {
                // Keep exact physical monitor bounds and re-enforce capture exclusion across DPI messages.
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (cx, cy) =
                    clamp_drag_point(loword_i32(lparam), hiword_i32(lparam), st.img_w, st.img_h);
                st.dragging = true;
                st.start_x = cx;
                st.start_y = cy;
                st.curr_x = cx;
                st.curr_y = cy;
                let _ = SetCapture(hwnd);
                invalidate_pixel_rect(hwnd, st.last_painted_rect);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                if st.dragging {
                    let (cx, cy) = clamp_drag_point(
                        loword_i32(lparam),
                        hiword_i32(lparam),
                        st.img_w,
                        st.img_h,
                    );
                    if cx == st.curr_x && cy == st.curr_y {
                        return LRESULT(0);
                    }
                    let gap = (6.0 * st.scale).round() as i32;
                    let prev_sel = selection_dirty_bounds(
                        normalized_rect(st.start_x, st.start_y, st.curr_x, st.curr_y),
                        st.max_badge_w,
                        st.max_badge_h,
                        st.img_w,
                        st.img_h,
                        gap,
                    );
                    st.curr_x = cx;
                    st.curr_y = cy;
                    let next_sel = selection_dirty_bounds(
                        normalized_rect(st.start_x, st.start_y, st.curr_x, st.curr_y),
                        st.max_badge_w,
                        st.max_badge_h,
                        st.img_w,
                        st.img_h,
                        gap,
                    );
                    let dirty = union_rects(union_rects(st.last_painted_rect, prev_sel), next_sel);
                    invalidate_pixel_rect(hwnd, dirty);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if st.dragging {
                    let (cx, cy) = clamp_drag_point(
                        loword_i32(lparam),
                        hiword_i32(lparam),
                        st.img_w,
                        st.img_h,
                    );
                    st.dragging = false;
                    let _ = ReleaseCapture();
                    let (rx0, ry0, rx1, ry1) = normalized_rect(st.start_x, st.start_y, cx, cy);
                    let rw = rx1 - rx0;
                    let rh = ry1 - ry0;
                    if rw >= 5 && rh >= 5 {
                        st.selected = Some((rx0, ry0, rw, rh));
                        let _ = DestroyWindow(hwnd);
                    } else {
                        invalidate_pixel_rect(
                            hwnd,
                            union_rects(st.last_painted_rect, Some(st.hint_rect)),
                        );
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => {
                if st.dragging {
                    st.dragging = false;
                    let _ = ReleaseCapture();
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                if st.dragging {
                    st.dragging = false;
                    invalidate_pixel_rect(
                        hwnd,
                        union_rects(st.last_painted_rect, Some(st.hint_rect)),
                    );
                }
                LRESULT(0)
            }
            WM_PAINT => {
                paint_snip(hwnd, st);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn post_close_active_hwnd() {
        let raw = SNIP_HWND.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn open_snip_overlay(core: Arc<AppCore>, pending: PendingSnip, gen: u64) -> Result<(), String> {
        let Some(guard) = SNIP_GATE.acquire_for_generation(
            gen,
            Duration::from_millis(500),
            post_close_active_hwnd,
        ) else {
            return Ok(());
        };

        std::thread::Builder::new()
            .name("mark-snip".into())
            .spawn(move || {
                if let Err(err) = run_snip_loop(&core, pending, guard) {
                    core.post_event(UiEvent::Error(err));
                }
            })
            .map_err(|e| format!("failed to spawn snip thread: {e}"))?;

        Ok(())
    }

    fn run_snip_loop(
        core: &Arc<AppCore>,
        pending: PendingSnip,
        guard: SnipGuard<'static>,
    ) -> Result<(), String> {
        if !guard.is_current() {
            return Ok(());
        }
        let monitor_x = pending.monitor_x;
        let monitor_y = pending.monitor_y;
        let img_w = pending.image.width() as i32;
        let img_h = pending.image.height() as i32;
        if img_w <= 0 || img_h <= 0 {
            return Err("captured monitor image is empty".into());
        }

        let pixel_bytes = (img_w as usize)
            .checked_mul(img_h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "snip dimensions overflow".to_string())?;
        if pending.image.as_raw().len() < pixel_bytes {
            return Err("captured monitor buffer smaller than image dimensions".into());
        }
        let scale = if pending.scale_factor.is_finite() && pending.scale_factor > 0.0 {
            pending.scale_factor
        } else {
            1.0
        };

        let hinstance: HINSTANCE = unsafe {
            GetModuleHandleW(PCWSTR::null())
                .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
                .into()
        };

        let cursor = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };

        let mut state_box = unsafe {
            REGISTER_CLASS.call_once(|| {
                let wc = WNDCLASSEXW {
                    cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(snip_wnd_proc),
                    hInstance: hinstance,
                    hCursor: cursor,
                    hbrBackground: HBRUSH::default(),
                    lpszClassName: CLASS_NAME,
                    ..Default::default()
                };
                let _ = RegisterClassExW(&wc);
            });

            let (dim_dc, dim_bmp, dim_old, dim_ptr) = create_empty_bgra_dib(img_w, img_h)?;
            let (bright_dc, bright_bmp, bright_old, bright_ptr) =
                match create_empty_bgra_dib(img_w, img_h) {
                    Ok(res) => res,
                    Err(e) => {
                        release_dib(dim_dc, dim_bmp, dim_old);
                        return Err(e);
                    }
                };

            let dim_slice = std::slice::from_raw_parts_mut(dim_ptr, pixel_bytes);
            let bright_slice = std::slice::from_raw_parts_mut(bright_ptr, pixel_bytes);
            write_bgra_pair_into(&pending.image.as_raw()[..pixel_bytes], bright_slice, dim_slice);
            // Drop the xcap RGBA buffer before allocating back_bmp so 4K snip peaks at 3 buffers instead of 4.
            drop(pending);

            let screen_dc = GetDC(None);
            let back_dc = CreateCompatibleDC(Some(screen_dc));
            let back_bmp = CreateCompatibleBitmap(screen_dc, img_w, img_h);
            let _ = ReleaseDC(None, screen_dc);
            if back_dc.is_invalid() || back_bmp.is_invalid() {
                if !back_bmp.is_invalid() {
                    let _ = DeleteObject(back_bmp.into());
                }
                if !back_dc.is_invalid() {
                    let _ = DeleteDC(back_dc);
                }
                crate::core::zeroize_bytes(dim_slice);
                crate::core::zeroize_bytes(bright_slice);
                release_dib(bright_dc, bright_bmp, bright_old);
                release_dib(dim_dc, dim_bmp, dim_old);
                return Err("failed to create snip back buffer".into());
            }
            let back_old = SelectObject(back_dc, back_bmp.into());

            let font_px = (13.0 * scale).round() as i32;
            let font = CreateFontW(
                -font_px,
                0,
                0,
                0,
                500,
                0,
                0,
                0,
                FONT_CHARSET(1),
                FONT_OUTPUT_PRECISION(0),
                FONT_CLIP_PRECISION(0),
                FONT_QUALITY(5),
                0,
                w!("Segoe UI"),
            );
            // 0x00F8BD38 is #38BDF8 (Tailwind sky-400) in Win32 COLORREF (0x00BBGGRR).
            let border_brush = CreateSolidBrush(COLORREF(0x00F8_BD38));
            let corner_brush = CreateSolidBrush(COLORREF(0x00FF_FFFF));
            let pill_bg_brush = CreateSolidBrush(COLORREF(0x0017_0602));
            let badge_pen = CreatePen(PS_SOLID, 1, COLORREF(0x00F8_BD38));
            let hint_pen = CreatePen(PS_SOLID, 1, COLORREF(0x0045_3528));

            let hint_pill = measure_pill(
                back_dc,
                font,
                "Drag to snip \u{00B7} Esc or Right-click to cancel",
                scale,
            );
            let hint_y = (16.0 * scale).round() as i32;
            let hint_x = (img_w / 2 - hint_pill.w / 2).clamp(0, (img_w - hint_pill.w).max(0));
            let hint_rect = (hint_x, hint_y, hint_x + hint_pill.w, hint_y + hint_pill.h);
            let max_badge = measure_pill(back_dc, font, "88888 \u{00D7} 88888 px", scale);

            Box::new(SnipState {
                img_w,
                img_h,
                scale,
                dim_dc,
                dim_bmp,
                dim_old,
                dim_ptr,
                bright_dc,
                bright_bmp,
                bright_old,
                bright_ptr,
                pixel_bytes,
                back_dc,
                back_bmp,
                back_old,
                font,
                cursor,
                border_brush,
                corner_brush,
                pill_bg_brush,
                badge_pen,
                hint_pen,
                hint_pill,
                hint_rect,
                max_badge_w: max_badge.w + 4,
                max_badge_h: max_badge.h,
                last_painted_rect: None,
                dragging: false,
                start_x: 0,
                start_y: 0,
                curr_x: 0,
                curr_y: 0,
                selected: None,
            })
        };

        if !guard.is_current() {
            return Ok(());
        }

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_NAME,
                w!("Mark Snip"),
                WS_POPUP,
                monitor_x,
                monitor_y,
                img_w,
                img_h,
                None,
                None,
                Some(hinstance),
                None,
            )
            .map_err(|e| format!("CreateWindowExW snip failed: {e}"))?
        };

        let raw_ptr = Box::into_raw(state_box);
        let hwnd_raw = hwnd.0 as isize;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_ptr as isize);
        }
        SNIP_HWND.store(hwnd_raw, Ordering::SeqCst);
        if !guard.is_current() {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                state_box = Box::from_raw(raw_ptr);
            }
            let _ = SNIP_HWND.compare_exchange(hwnd_raw, 0, Ordering::SeqCst, Ordering::SeqCst);
            drop(state_box);
            drop(guard);
            return Ok(());
        }
        core.post_event(UiEvent::SnipEscape(true));

        unsafe {
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            let flags = SWP_FRAMECHANGED | SWP_NOACTIVATE;
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                monitor_x,
                monitor_y,
                img_w,
                img_h,
                flags,
            );
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                monitor_x,
                monitor_y,
                img_w,
                img_h,
                flags,
            );
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            state_box = Box::from_raw(raw_ptr);
        }

        if SNIP_HWND
            .compare_exchange(hwnd_raw, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            core.post_event(UiEvent::SnipEscape(false));
        }

        let gen = guard.generation();
        let selected = should_crop_snip(&guard, state_box.selected.take());
        let maybe_rgb = if let Some((x, y, w, h)) = selected {
            // Crop while bright_bmp is still alive, then release all GDI buffers and the snip gate before JPEG encoding.
            let bright_bgra =
                unsafe { std::slice::from_raw_parts(state_box.bright_ptr, state_box.pixel_bytes) };
            Some(capture::crop_bgra_to_rgb(
                bright_bgra,
                img_w as u32,
                img_h as u32,
                x as f64,
                y as f64,
                w as f64,
                h as f64,
                1.0,
            )?)
        } else {
            None
        };
        drop(state_box);
        drop(guard);

        if let Some(rgb) = maybe_rgb {
            let encoded = match capture::encode_snip_rgb_to_base64(rgb) {
                Ok(b64) => crate::core::ZeroizeString::new(b64),
                Err(err) => {
                    return if is_snip_session_current(gen) {
                        Err(err)
                    } else {
                        Ok(())
                    };
                }
            };
            if let Some(b64) = take_encoded_snip_if_current(&SNIP_GATE, gen, encoded) {
                ai::start_stateless_stream(Arc::clone(core), Arc::new(b64));
            }
        }
        Ok(())
    }
}

#[cfg(not(target_os = "windows"))]
mod win {
    use super::*;

    pub fn post_close_active_hwnd() {}

    pub fn open_snip_overlay(_core: Arc<AppCore>, _pending: PendingSnip, _gen: u64) -> Result<(), String> {
        Err("native region snip is only supported on Windows".into())
    }
}

pub use win::open_snip_overlay;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_and_normalize_handle_negative_and_reverse_drags() {
        assert_eq!(clamp_drag_point(-40, 1200, 1920, 1080), (0, 1080));
        assert_eq!(clamp_drag_point(2500, -10, 1920, 1080), (1920, 0));
        assert_eq!(normalized_rect(400, 300, 100, 50), (100, 50, 400, 300));
    }

    #[test]
    fn rgba_to_bgra_pair_swaps_channels_and_dims() {
        let rgba = [200u8, 100, 40, 128];
        let (bright, dim) = rgba_to_bgra_pair(&rgba);
        assert_eq!(bright, vec![40, 100, 200, 255]);
        assert!(dim[0] < bright[0] && dim[1] < bright[1] && dim[2] < bright[2]);
        assert_eq!(dim[3], 255);
    }

    #[test]
    fn write_bgra_pair_into_matches_rgba_to_bgra_pair() {
        let rgba = [12u8, 34, 56, 78, 90, 110, 130, 255];
        let (exp_bright, exp_dim) = rgba_to_bgra_pair(&rgba);
        let mut bright = vec![0u8; rgba.len()];
        let mut dim = vec![0u8; rgba.len()];
        write_bgra_pair_into(&rgba, &mut bright, &mut dim);
        assert_eq!(bright, exp_bright);
        assert_eq!(dim, exp_dim);
    }

    #[test]
    fn place_badge_origin_clamps_edges_and_flips_vertically() {
        // Normal: placed directly above top-left corner.
        assert_eq!(
            place_badge_origin(100, 200, 400, 90, 24, 1920, 1080, 6),
            (100, 170)
        );
        // Near top edge: flips below selection.
        assert_eq!(
            place_badge_origin(100, 10, 200, 90, 24, 1920, 1080, 6),
            (100, 206)
        );
        // Full height selection: falls back inside top-left.
        assert_eq!(
            place_badge_origin(0, 0, 1080, 90, 24, 1920, 1080, 6),
            (6, 6)
        );
        // Near right edge: clamps horizontally inside monitor.
        assert_eq!(
            place_badge_origin(1890, 200, 400, 90, 24, 1920, 1080, 6),
            (1824, 170)
        );
    }

    #[test]
    fn dirty_rect_helpers_clamp_intersect_and_union_selection_with_badge() {
        assert_eq!(clamp_rect((-10, -5, 2000, 1200), 1920, 1080), Some((0, 0, 1920, 1080)));
        assert_eq!(clamp_rect((10, 10, 10, 50), 1920, 1080), None);
        assert_eq!(
            intersect_rect((10, 10, 100, 100), (50, 60, 150, 120)),
            Some((50, 60, 100, 100))
        );
        assert_eq!(intersect_rect((0, 0, 10, 10), (10, 0, 20, 10)), None);
        assert_eq!(union_rects(None, None), None);
        assert_eq!(
            union_rects(Some((10, 20, 30, 40)), Some((5, 25, 50, 35))),
            Some((5, 20, 50, 40))
        );

        // Empty selection produces no dirty bounds.
        assert_eq!(selection_dirty_bounds((100, 100, 100, 200), 90, 24, 1920, 1080, 6), None);

        // Normal: badge sits above top-left corner (y = 170..194).
        let normal = selection_dirty_bounds((100, 200, 400, 350), 90, 24, 1920, 1080, 6);
        assert_eq!(normal, Some((100, 170, 400, 350)));

        // Top-edge flip: badge moves below selection (y = 206..230).
        let top_flip = selection_dirty_bounds((100, 10, 300, 200), 90, 24, 1920, 1080, 6);
        assert_eq!(top_flip, Some((100, 10, 300, 230)));

        // Right-edge clamp: badge shifts left to stay inside monitor width (1824 + 90 = 1914).
        let right_edge = selection_dirty_bounds((1890, 200, 1910, 300), 90, 24, 1920, 1080, 6);
        assert_eq!(right_edge, Some((1824, 170, 1914, 300)));

        // Union of previous and current drag rects covers both.
        assert_eq!(union_rects(normal, top_flip), Some((100, 10, 400, 350)));
    }

    #[test]
    fn snip_gate_serializes_concurrent_sessions_and_drops_stale_generations() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Arc;

        let gate = Arc::new(SnipGate::new());
        let g1 = gate.next_generation();
        let guard1 = gate
            .acquire_for_generation(g1, Duration::from_millis(50), || {})
            .expect("first generation acquires");
        assert!(guard1.is_current());
        assert!(gate.is_active());

        // Timeout while active returns None without clearing active flag.
        let g2 = gate.next_generation();
        assert!(!guard1.is_current());
        assert!(gate
            .acquire_for_generation(g2, Duration::from_millis(20), || {})
            .is_none());
        assert!(gate.is_active());

        // Superseded generation aborts immediately without waiting.
        let g3 = gate.next_generation();
        let mut waited = false;
        assert!(gate
            .acquire_for_generation(g2, Duration::from_millis(50), || waited = true)
            .is_none());
        assert!(!waited);

        // Dropping guard1 allows g3 to acquire.
        drop(guard1);
        assert!(!gate.is_active());
        let guard3 = gate
            .acquire_for_generation(g3, Duration::from_millis(50), || {})
            .expect("latest generation acquires after drop");
        assert!(guard3.is_current());

        // cancel() marks the active guard non-current.
        gate.cancel();
        assert!(!guard3.is_current());
        drop(guard3);

        // Concurrent threads racing on fresh generations never overlap.
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let gate = Arc::clone(&gate);
            let in_flight = Arc::clone(&in_flight);
            let max_in_flight = Arc::clone(&max_in_flight);
            handles.push(std::thread::spawn(move || {
                let g = gate.next_generation();
                if let Some(_guard) =
                    gate.acquire_for_generation(g, Duration::from_millis(200), || {})
                {
                    let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    max_in_flight.fetch_max(cur, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(10));
                    in_flight.fetch_sub(1, Ordering::SeqCst);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert!(max_in_flight.load(Ordering::SeqCst) <= 1);
        assert!(!gate.is_active());
    }

    #[test]
    fn write_bgra_pair_into_roundtrips_through_bgra_rect_to_rgb() {
        let mut rgba = image::RgbaImage::new(4, 3);
        for y in 0..3 {
            for x in 0..4 {
                rgba.put_pixel(
                    x,
                    y,
                    image::Rgba([(x * 50) as u8, (y * 80 + 15) as u8, (250 - x * 40) as u8, 255]),
                );
            }
        }
        let (bright, _dim) = rgba_to_bgra_pair(rgba.as_raw());
        let roundtrip = capture::bgra_rect_to_rgb(&bright, 4, 3, 1, 1, 2, 2);
        let expected = capture::rgba_rect_to_rgb(&rgba, 1, 1, 2, 2);
        assert_eq!(roundtrip, expected);
    }

    #[test]
    fn subtract_rect_partitions_outer_without_overlap() {
        let area = |r: PixelRect| (r.2 - r.0) as i64 * (r.3 - r.1) as i64;

        let outer = (10, 20, 110, 120);
        let hole = (30, 40, 80, 90);
        let strips: Vec<_> = subtract_rect(outer, hole).into_iter().flatten().collect();
        assert_eq!(strips.len(), 4);
        assert_eq!(
            strips.iter().copied().map(area).sum::<i64>(),
            area(outer) - area(hole)
        );
        for (i, &a) in strips.iter().enumerate() {
            assert_eq!(intersect_rect(a, hole), None);
            for &b in &strips[i + 1..] {
                assert_eq!(intersect_rect(a, b), None);
            }
        }

        // Edge-touching hole yields 2 strips.
        let edge_strips: Vec<_> = subtract_rect(outer, (10, 20, 60, 70))
            .into_iter()
            .flatten()
            .collect();
        assert_eq!(edge_strips.len(), 2);
        assert_eq!(
            edge_strips.iter().copied().map(area).sum::<i64>(),
            area(outer) - area((10, 20, 60, 70))
        );

        // Full-cover hole yields zero strips; disjoint hole returns outer unchanged.
        assert!(subtract_rect(outer, outer).into_iter().all(|r| r.is_none()));
        assert_eq!(subtract_rect(outer, (200, 200, 250, 250)), [Some(outer), None, None, None]);
    }

    #[test]
    fn snip_guard_generation_and_completion_helpers_reject_stale_sessions() {
        let gate = SnipGate::new();
        let g1 = gate.next_generation();
        let guard = gate
            .acquire_for_generation(g1, Duration::from_millis(50), || {})
            .expect("acquires g1");
        assert_eq!(guard.generation(), g1);

        assert_eq!(
            should_crop_snip(&guard, Some((10, 20, 100, 80))),
            Some((10, 20, 100, 80))
        );
        assert_eq!(should_crop_snip(&guard, None), None);

        let encoded = crate::core::ZeroizeString::new(String::from("data:image/png;base64,AAA"));
        assert_eq!(
            take_encoded_snip_if_current(&gate, g1, encoded),
            Some(String::from("data:image/png;base64,AAA"))
        );

        gate.cancel();
        assert_eq!(should_crop_snip(&guard, Some((10, 20, 100, 80))), None);
        let stale_cancel = crate::core::ZeroizeString::new(String::from("data:image/png;base64,BBB"));
        assert_eq!(take_encoded_snip_if_current(&gate, g1, stale_cancel), None);
        drop(guard);

        let g2 = gate.next_generation();
        let guard2 = gate
            .acquire_for_generation(g2, Duration::from_millis(50), || {})
            .expect("acquires g2");
        assert_eq!(guard2.generation(), g2);
        let _g3 = gate.next_generation();
        assert_eq!(should_crop_snip(&guard2, Some((0, 0, 50, 50))), None);
        let stale_next = crate::core::ZeroizeString::new(String::from("data:image/png;base64,CCC"));
        assert_eq!(take_encoded_snip_if_current(&gate, g2, stale_next), None);
    }
}
