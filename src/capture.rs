use base64::{engine::general_purpose::STANDARD, Engine};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{RgbImage, RgbaImage};
use std::io::Cursor;
use xcap::Monitor;

const MAX_SEND_WIDTH: u32 = 1600;
const JPEG_QUALITY: u8 = 85;
const SNIP_COMPACT_JPEG_QUALITY: u8 = 92;
const SNIP_PNG_MAX_PIXELS: u64 = 600_000;
const SNIP_PNG_MAX_BYTES: usize = 256 * 1024;
const SNIP_COMPACT_JPEG_MAX_PIXELS: u64 = 1_000_000;
const MIN_SNIP_PX: f64 = 5.0;

#[derive(Debug)]
pub struct PendingSnip {
    pub image: RgbaImage,
    pub monitor_x: i32,
    pub monitor_y: i32,
    pub scale_factor: f64,
}

impl Drop for PendingSnip {
    fn drop(&mut self) {
        crate::core::zeroize_bytes(&mut self.image);
    }
}

#[cfg(target_os = "windows")]
fn get_cursor_pos() -> Result<(i32, i32), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.map_err(|e| format!("GetCursorPos failed: {e}"))?;
    Ok((pt.x, pt.y))
}

#[cfg(not(target_os = "windows"))]
fn get_cursor_pos() -> Result<(i32, i32), String> {
    Ok((0, 0))
}

pub fn point_in_rect(px: i32, py: i32, rx: i32, ry: i32, rw: u32, rh: u32) -> bool {
    let (px, py) = (px as i64, py as i64);
    let (rx, ry, rw, rh) = (rx as i64, ry as i64, rw as i64, rh as i64);
    rw > 0 && rh > 0 && px >= rx && px < rx + rw && py >= ry && py < ry + rh
}

fn find_active_monitor() -> Result<Monitor, String> {
    let (cx, cy) = get_cursor_pos()?;
    if let Ok(monitor) = Monitor::from_point(cx, cy) {
        return Ok(monitor);
    }

    let monitors = Monitor::all().map_err(|e| format!("Monitor::all failed: {e}"))?;
    if monitors.is_empty() {
        return Err("no monitors detected".into());
    }

    for m in &monitors {
        let mx = m.x().map_err(|e| format!("monitor.x failed: {e}"))?;
        let my = m.y().map_err(|e| format!("monitor.y failed: {e}"))?;
        let mw = m.width().map_err(|e| format!("monitor.width failed: {e}"))?;
        let mh = m.height().map_err(|e| format!("monitor.height failed: {e}"))?;
        if point_in_rect(cx, cy, mx, my, mw, mh) {
            return Ok(m.clone());
        }
    }

    if let Some(primary) = monitors.iter().find(|m| m.is_primary().unwrap_or(false)) {
        return Ok(primary.clone());
    }
    Ok(monitors.into_iter().next().unwrap())
}

pub fn capture_active_monitor_raw() -> Result<PendingSnip, String> {
    let monitor = find_active_monitor()?;
    let mx = monitor.x().map_err(|e| format!("monitor.x failed: {e}"))?;
    let my = monitor.y().map_err(|e| format!("monitor.y failed: {e}"))?;
    let scale = monitor
        .scale_factor()
        .map_err(|e| format!("monitor.scale_factor failed: {e}"))? as f64;
    let img = monitor
        .capture_image()
        .map_err(|e| format!("monitor.capture_image failed: {e}"))?;

    Ok(PendingSnip {
        image: img,
        monitor_x: mx,
        monitor_y: my,
        scale_factor: if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        },
    })
}

pub fn clamp_crop_rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    scale: f64,
    img_w: u32,
    img_h: u32,
) -> Option<(u32, u32, u32, u32)> {
    if img_w == 0
        || img_h == 0
        || !x.is_finite()
        || !y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || !scale.is_finite()
        || w < MIN_SNIP_PX
        || h < MIN_SNIP_PX
    {
        return None;
    }
    let eff_scale = if scale > 0.0 { scale } else { 1.0 };
    let x0 = (x * eff_scale).round().clamp(0.0, img_w as f64) as u32;
    let y0 = (y * eff_scale).round().clamp(0.0, img_h as f64) as u32;
    let x1 = ((x + w) * eff_scale).round().clamp(0.0, img_w as f64) as u32;
    let y1 = ((y + h) * eff_scale).round().clamp(0.0, img_h as f64) as u32;

    let cw = x1.saturating_sub(x0);
    let ch = y1.saturating_sub(y0);
    if cw == 0 || ch == 0 {
        return None;
    }
    Some((x0, y0, cw, ch))
}

#[derive(Clone, Copy)]
struct CropRect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

const SCALE_FP: u64 = 256;

#[inline]
fn span_weights(idx: u32, src_len: u32, dst_len: u32) -> (usize, usize, u64, u64, u64) {
    let f0 = (idx as u64) * (src_len as u64) * SCALE_FP / (dst_len as u64);
    let f1 = ((idx as u64) + 1) * (src_len as u64) * SCALE_FP / (dst_len as u64);
    let s0 = (f0 / SCALE_FP) as usize;
    let s1 = ((f1 - 1) / SCALE_FP) as usize;
    let sum_w = f1 - f0;
    if s0 == s1 {
        (s0, s1, sum_w, 0, sum_w)
    } else {
        let first_w = ((s0 as u64) + 1) * SCALE_FP - f0;
        let last_w = f1 - (s1 as u64) * SCALE_FP;
        (s0, s1, first_w, last_w, sum_w)
    }
}

#[inline]
fn load_rgb_pixel(px: &[u8], bgra: bool) -> (u64, u64, u64) {
    if bgra {
        (px[2] as u64, px[1] as u64, px[0] as u64)
    } else {
        (px[0] as u64, px[1] as u64, px[2] as u64)
    }
}

fn pixels_rect_to_rgb_scaled(
    raw: &[u8],
    img_w: u32,
    img_h: u32,
    rect: CropRect,
    bgra: bool,
    max_w: u32,
) -> RgbImage {
    let expected = (img_w as usize)
        .checked_mul(img_h as usize)
        .and_then(|px| px.checked_mul(4))
        .expect("image dimensions overflow");
    assert!(raw.len() >= expected, "pixel buffer smaller than dimensions");
    assert!(
        rect.x.saturating_add(rect.w) <= img_w && rect.y.saturating_add(rect.h) <= img_h,
        "crop rect out of bounds"
    );

    if rect.w <= max_w {
        let mut rgb_buf = vec![0u8; rect.w as usize * rect.h as usize * 3];
        let copy_row = |src_row: &[u8], dst_row: &mut [u8]| {
            if bgra {
                for (src, dst) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<3>().0.iter_mut())
                {
                    dst[0] = src[2];
                    dst[1] = src[1];
                    dst[2] = src[0];
                }
            } else {
                for (src, dst) in src_row
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(dst_row.as_chunks_mut::<3>().0.iter_mut())
                {
                    dst[0] = src[0];
                    dst[1] = src[1];
                    dst[2] = src[2];
                }
            }
        };
        if rect.x == 0 && rect.y == 0 && rect.w == img_w && rect.h == img_h {
            copy_row(&raw[..expected], &mut rgb_buf);
        } else {
            let stride = img_w as usize * 4;
            let x_off = rect.x as usize * 4;
            let row_bytes = rect.w as usize * 4;
            let rgb_row_bytes = rect.w as usize * 3;
            for (i, row) in (rect.y..(rect.y + rect.h)).enumerate() {
                let start = row as usize * stride + x_off;
                let dst_start = i * rgb_row_bytes;
                copy_row(
                    &raw[start..start + row_bytes],
                    &mut rgb_buf[dst_start..dst_start + rgb_row_bytes],
                );
            }
        }
        return RgbImage::from_raw(rect.w, rect.h, rgb_buf)
            .expect("RGB buffer matches cropped dimensions");
    }

    // Single-pass fixed-point box-area downscale straight from RGBA/BGRA to target RGB.
    let tw = max_w.max(1);
    let th = ((rect.h as u64 * tw as u64) / rect.w as u64).max(1) as u32;
    let x_spans: Vec<(usize, usize, u64, u64, u64)> = (0..tw)
        .map(|ox| span_weights(ox, rect.w, tw))
        .collect();
    let mut row_acc = vec![[0u64; 3]; tw as usize];
    let mut rgb_buf = vec![0u8; tw as usize * th as usize * 3];
    let stride = img_w as usize * 4;
    let x_off = rect.x as usize * 4;
    let row_bytes = rect.w as usize * 4;
    let dst_stride = tw as usize * 3;

    for oy in 0..th {
        let (y0, y1, wy_first, wy_last, sum_wy) = span_weights(oy, rect.h, th);
        row_acc.fill([0u64; 3]);
        for sy in y0..=y1 {
            let wy = if y0 == y1 || sy == y0 {
                wy_first
            } else if sy == y1 {
                wy_last
            } else {
                SCALE_FP
            };
            let start = (rect.y as usize + sy) * stride + x_off;
            let src_pixels = raw[start..start + row_bytes].as_chunks::<4>().0;
            for (acc, &(x0, x1, wx_first, wx_last, _)) in row_acc.iter_mut().zip(x_spans.iter()) {
                let (r0, g0, b0) = load_rgb_pixel(&src_pixels[x0], bgra);
                let (mut sr, mut sg, mut sb) = (r0 * wx_first, g0 * wx_first, b0 * wx_first);
                if x1 > x0 {
                    if x1 > x0 + 1 {
                        let (mut mr, mut mg, mut mb) = (0u64, 0u64, 0u64);
                        for px in &src_pixels[x0 + 1..x1] {
                            let (r, g, b) = load_rgb_pixel(px, bgra);
                            mr += r;
                            mg += g;
                            mb += b;
                        }
                        sr += mr * SCALE_FP;
                        sg += mg * SCALE_FP;
                        sb += mb * SCALE_FP;
                    }
                    let (r1, g1, b1) = load_rgb_pixel(&src_pixels[x1], bgra);
                    sr += r1 * wx_last;
                    sg += g1 * wx_last;
                    sb += b1 * wx_last;
                }
                acc[0] += sr * wy;
                acc[1] += sg * wy;
                acc[2] += sb * wy;
            }
        }
        let dst_row = &mut rgb_buf[oy as usize * dst_stride..(oy as usize + 1) * dst_stride];
        for ((acc, &(_, _, _, _, sum_wx)), dst) in row_acc
            .iter()
            .zip(x_spans.iter())
            .zip(dst_row.as_chunks_mut::<3>().0.iter_mut())
        {
            let total_w = sum_wx * sum_wy;
            let half = total_w / 2;
            dst[0] = ((acc[0] + half) / total_w).min(255) as u8;
            dst[1] = ((acc[1] + half) / total_w).min(255) as u8;
            dst[2] = ((acc[2] + half) / total_w).min(255) as u8;
        }
    }

    RgbImage::from_raw(tw, th, rgb_buf).expect("RGB buffer matches scaled dimensions")
}

#[cfg(test)]
pub fn rgba_rect_to_rgb(img: &RgbaImage, rx: u32, ry: u32, rw: u32, rh: u32) -> RgbImage {
    pixels_rect_to_rgb_scaled(
        img.as_raw(),
        img.width(),
        img.height(),
        CropRect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        },
        false,
        u32::MAX,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn bgra_rect_to_rgb(
    bgra: &[u8],
    img_w: u32,
    img_h: u32,
    rx: u32,
    ry: u32,
    rw: u32,
    rh: u32,
) -> RgbImage {
    pixels_rect_to_rgb_scaled(
        bgra,
        img_w,
        img_h,
        CropRect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        },
        true,
        u32::MAX,
    )
}

pub fn should_try_snip_png(pixels: u64) -> bool {
    pixels > 0 && pixels <= SNIP_PNG_MAX_PIXELS
}

pub fn snip_jpeg_quality(pixels: u64) -> u8 {
    if pixels <= SNIP_COMPACT_JPEG_MAX_PIXELS {
        SNIP_COMPACT_JPEG_QUALITY
    } else {
        JPEG_QUALITY
    }
}

fn zeroize_rgb_image(rgb: RgbImage) {
    let mut raw = rgb.into_raw();
    crate::core::zeroize_bytes(&mut raw);
}

fn encode_bytes_to_base64_zeroizing(mut bytes: Vec<u8>) -> String {
    let b64 = STANDARD.encode(&bytes);
    crate::core::zeroize_bytes(&mut bytes);
    b64
}

fn encode_rgb_to_jpeg_bytes(rgb: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::with_capacity(128 * 1024));
    let encoder = JpegEncoder::new_with_quality(&mut out, quality);
    rgb.write_with_encoder(encoder)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(out.into_inner())
}

fn encode_rgb_to_png_bytes(rgb: &RgbImage) -> Result<Vec<u8>, String> {
    let mut out = Cursor::new(Vec::with_capacity(128 * 1024));
    let encoder = PngEncoder::new(&mut out);
    rgb.write_with_encoder(encoder)
        .map_err(|e| format!("PNG encode failed: {e}"))?;
    Ok(out.into_inner())
}

fn encode_rgb_to_jpeg_base64_with_quality(rgb: RgbImage, quality: u8) -> Result<String, String> {
    let res = encode_rgb_to_jpeg_bytes(&rgb, quality);
    zeroize_rgb_image(rgb);
    Ok(encode_bytes_to_base64_zeroizing(res?))
}

pub fn encode_rgb_to_jpeg_base64(rgb: RgbImage) -> Result<String, String> {
    encode_rgb_to_jpeg_base64_with_quality(rgb, JPEG_QUALITY)
}

pub fn encode_snip_rgb_to_base64(rgb: RgbImage) -> Result<String, String> {
    let pixels = (rgb.width() as u64).saturating_mul(rgb.height() as u64);
    if should_try_snip_png(pixels) {
        match encode_rgb_to_png_bytes(&rgb) {
            Ok(png_bytes) if png_bytes.len() <= SNIP_PNG_MAX_BYTES => {
                zeroize_rgb_image(rgb);
                return Ok(encode_bytes_to_base64_zeroizing(png_bytes));
            }
            Ok(mut png_bytes) => {
                crate::core::zeroize_bytes(&mut png_bytes);
            }
            Err(err) => {
                zeroize_rgb_image(rgb);
                return Err(err);
            }
        }
    }
    encode_rgb_to_jpeg_base64_with_quality(rgb, snip_jpeg_quality(pixels))
}

pub fn encode_rgba_to_jpeg_base64(img: RgbaImage) -> Result<String, String> {
    let w = img.width();
    let h = img.height();
    let rgb = pixels_rect_to_rgb_scaled(
        img.as_raw(),
        w,
        h,
        CropRect { x: 0, y: 0, w, h },
        false,
        MAX_SEND_WIDTH,
    );
    let mut raw = img.into_raw();
    crate::core::zeroize_bytes(&mut raw);
    encode_rgb_to_jpeg_base64(rgb)
}

pub fn capture_full_active_monitor_base64() -> Result<String, String> {
    let monitor = find_active_monitor()?;
    let img = monitor
        .capture_image()
        .map_err(|e| format!("monitor.capture_image failed: {e}"))?;
    encode_rgba_to_jpeg_base64(img)
}

#[allow(clippy::too_many_arguments)]
pub fn crop_bgra_to_rgb(
    bgra: &[u8],
    img_w: u32,
    img_h: u32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
) -> Result<RgbImage, String> {
    let expected = (img_w as usize)
        .checked_mul(img_h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "snip dimensions overflow".to_string())?;
    if bgra.len() < expected {
        return Err("BGRA buffer smaller than image dimensions".into());
    }
    let (cx, cy, cw, ch) = clamp_crop_rect(x, y, width, height, scale, img_w, img_h)
        .ok_or_else(|| "snip region too small (< 5px)".to_string())?;
    Ok(pixels_rect_to_rgb_scaled(
        bgra,
        img_w,
        img_h,
        CropRect {
            x: cx,
            y: cy,
            w: cw,
            h: ch,
        },
        true,
        MAX_SEND_WIDTH,
    ))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn crop_bgra_to_base64(
    bgra: &[u8],
    img_w: u32,
    img_h: u32,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
) -> Result<String, String> {
    let rgb = crop_bgra_to_rgb(bgra, img_w, img_h, x, y, width, height, scale)?;
    encode_rgb_to_jpeg_base64(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

    #[test]
    fn clamp_crop_handles_micro_click_dpi_and_bounds() {
        assert_eq!(clamp_crop_rect(10.0, 10.0, 4.9, 20.0, 1.0, 1920, 1080), None);
        assert_eq!(clamp_crop_rect(10.0, 10.0, 20.0, 4.0, 1.5, 1920, 1080), None);

        assert_eq!(
            clamp_crop_rect(100.0, 200.0, 300.0, 400.0, 1.5, 2880, 1620),
            Some((150, 300, 450, 600))
        );

        assert_eq!(
            clamp_crop_rect(-20.0, 900.0, 500.0, 300.0, 1.0, 1000, 1000),
            Some((0, 900, 480, 100))
        );

        assert_eq!(
            clamp_crop_rect(80.0, 160.0, 400.0, 200.0, 1.25, 1920, 1080),
            Some((100, 200, 500, 250))
        );

        // Edge drags reaching past right/bottom bounds clamp cleanly without underflow.
        assert_eq!(
            clamp_crop_rect(950.0, 950.0, 200.0, 200.0, 1.0, 1000, 1000),
            Some((950, 950, 50, 50))
        );

        // Completely off-screen or non-finite inputs return None instead of 1px garbage.
        assert_eq!(clamp_crop_rect(1200.0, 100.0, 100.0, 100.0, 1.0, 1000, 1000), None);
        assert_eq!(clamp_crop_rect(-200.0, 100.0, 100.0, 100.0, 1.0, 1000, 1000), None);
        assert_eq!(clamp_crop_rect(100.0, -200.0, 100.0, 100.0, 1.0, 1000, 1000), None);
        assert_eq!(clamp_crop_rect(100.0, 1200.0, 100.0, 100.0, 1.0, 1000, 1000), None);
        assert_eq!(clamp_crop_rect(f64::NAN, 10.0, 50.0, 50.0, 1.0, 1000, 1000), None);
        assert_eq!(clamp_crop_rect(10.0, 10.0, 50.0, 50.0, f64::INFINITY, 1000, 1000), None);
    }

    #[test]
    fn point_in_rect_handles_negative_and_exact_edges() {
        assert!(point_in_rect(-1920, -1080, -1920, -1080, 1920, 1080));
        assert!(point_in_rect(-1, -1, -1920, -1080, 1920, 1080));
        assert!(!point_in_rect(0, -1, -1920, -1080, 1920, 1080));
        assert!(!point_in_rect(-1, 0, -1920, -1080, 1920, 1080));
        assert!(!point_in_rect(0, 0, -1920, -1080, 1920, 1080));
    }

    #[test]
    fn encode_resizes_wide_image_to_1600px_jpeg() {
        let wide = RgbaImage::from_pixel(2000, 1000, Rgba([20, 40, 80, 255]));
        let b64 = encode_rgba_to_jpeg_base64(wide).unwrap();
        let bytes = STANDARD.decode(b64).unwrap();
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded.width(), 1600);
        assert_eq!(decoded.height(), 800);

        let small = RgbaImage::from_pixel(800, 600, Rgba([20, 40, 80, 255]));
        let b64_small = encode_rgba_to_jpeg_base64(small).unwrap();
        let bytes_small = STANDARD.decode(b64_small).unwrap();
        let decoded_small =
            image::load_from_memory_with_format(&bytes_small, ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded_small.width(), 800);
        assert_eq!(decoded_small.height(), 600);
    }

    #[test]
    fn rgba_rect_to_rgb_extracts_subrect_accurately() {
        let mut img = RgbaImage::new(4, 3);
        for y in 0..3 {
            for x in 0..4 {
                img.put_pixel(x, y, Rgba([(x * 10 + y) as u8, 50, 99, 123]));
            }
        }
        let sub = rgba_rect_to_rgb(&img, 1, 1, 2, 2);
        assert_eq!(sub.dimensions(), (2, 2));
        assert_eq!(sub.get_pixel(0, 0).0, [11, 50, 99]);
        assert_eq!(sub.get_pixel(1, 0).0, [21, 50, 99]);
        assert_eq!(sub.get_pixel(0, 1).0, [12, 50, 99]);
        assert_eq!(sub.get_pixel(1, 1).0, [22, 50, 99]);
    }

    #[test]
    fn bgra_rect_to_rgb_swaps_channels_and_matches_rgba_crop() {
        let mut rgba = RgbaImage::new(4, 3);
        let mut bgra = Vec::with_capacity(4 * 3 * 4);
        for y in 0..3 {
            for x in 0..4 {
                let (r, g, b, a) = ((x * 20 + y * 5) as u8, (100 + y * 10) as u8, (200 - x * 15) as u8, 255u8);
                rgba.put_pixel(x, y, Rgba([r, g, b, a]));
                bgra.extend_from_slice(&[b, g, r, a]);
            }
        }
        assert_eq!(
            bgra_rect_to_rgb(&bgra, 4, 3, 0, 0, 4, 3),
            rgba_rect_to_rgb(&rgba, 0, 0, 4, 3)
        );
        assert_eq!(
            bgra_rect_to_rgb(&bgra, 4, 3, 1, 1, 2, 2),
            rgba_rect_to_rgb(&rgba, 1, 1, 2, 2)
        );
    }

    #[test]
    fn crop_bgra_to_base64_rejects_micro_snip_and_encodes_valid_crop() {
        let mut bgra = Vec::with_capacity(16 * 12 * 4);
        for _ in 0..(16 * 12) {
            // B=10, G=120, R=240, A=255
            bgra.extend_from_slice(&[10, 120, 240, 255]);
        }
        assert!(crop_bgra_to_base64(&bgra, 16, 12, 2.0, 2.0, 4.0, 8.0, 1.0).is_err());

        let b64 = crop_bgra_to_base64(&bgra, 16, 12, 2.0, 2.0, 8.0, 6.0, 1.0).unwrap();
        let bytes = STANDARD.decode(b64).unwrap();
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg)
            .unwrap()
            .to_rgb8();
        assert_eq!(decoded.dimensions(), (8, 6));
        let px = decoded.get_pixel(4, 3).0;
        assert!(px[0] > 210 && px[1] > 100 && px[1] < 140 && px[2] < 35, "unexpected RGB {px:?}");
    }

    #[test]
    fn fused_downscale_preserves_colors_and_scales_4k_accurately() {
        let rgba_4k = RgbaImage::from_pixel(3840, 2160, Rgba([30, 120, 210, 255]));
        let t0 = std::time::Instant::now();
        let b64_4k = encode_rgba_to_jpeg_base64(rgba_4k).unwrap();
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        eprintln!("4K fused downscale+jpeg+b64 (debug): {elapsed_ms:.2} ms");
        let decoded_4k = image::load_from_memory_with_format(
            &STANDARD.decode(b64_4k).unwrap(),
            ImageFormat::Jpeg,
        )
        .unwrap()
        .to_rgb8();
        assert_eq!(decoded_4k.dimensions(), (1600, 900));
        let p = decoded_4k.get_pixel(800, 450).0;
        assert!(
            p[0].abs_diff(30) <= 10 && p[1].abs_diff(120) <= 10 && p[2].abs_diff(210) <= 10,
            "unexpected 4K RGB {p:?}"
        );

        let mut bgra_wide = Vec::with_capacity(2000 * 1000 * 4);
        for _ in 0..(2000 * 1000) {
            bgra_wide.extend_from_slice(&[200, 90, 40, 255]);
        }
        let rgb_scaled = pixels_rect_to_rgb_scaled(
            &bgra_wide,
            2000,
            1000,
            CropRect {
                x: 0,
                y: 0,
                w: 2000,
                h: 1000,
            },
            true,
            MAX_SEND_WIDTH,
        );
        assert_eq!(rgb_scaled.dimensions(), (1600, 800));
        assert_eq!(rgb_scaled.get_pixel(0, 0).0, [40, 90, 200]);
        assert_eq!(rgb_scaled.get_pixel(1599, 799).0, [40, 90, 200]);
    }

    #[test]
    fn snip_encoding_thresholds_select_png_and_jpeg_quality() {
        assert!(!should_try_snip_png(0));
        assert!(should_try_snip_png(1));
        assert!(should_try_snip_png(SNIP_PNG_MAX_PIXELS));
        assert!(!should_try_snip_png(SNIP_PNG_MAX_PIXELS + 1));

        assert_eq!(snip_jpeg_quality(1), SNIP_COMPACT_JPEG_QUALITY);
        assert_eq!(snip_jpeg_quality(SNIP_PNG_MAX_PIXELS), SNIP_COMPACT_JPEG_QUALITY);
        assert_eq!(
            snip_jpeg_quality(SNIP_COMPACT_JPEG_MAX_PIXELS),
            SNIP_COMPACT_JPEG_QUALITY
        );
        assert_eq!(snip_jpeg_quality(SNIP_COMPACT_JPEG_MAX_PIXELS + 1), JPEG_QUALITY);
    }

    #[test]
    fn encode_snip_uses_lossless_png_for_small_crisp_snip() {
        let mut src = RgbImage::new(240, 120);
        for y in 0..src.height() {
            for x in 0..src.width() {
                let on = (x % 8 == 0) || (y % 12 == 0) || ((x + y) % 17 == 0);
                let px = if on { [230, 240, 255] } else { [18, 22, 28] };
                src.put_pixel(x, y, image::Rgb(px));
            }
        }
        let expected = src.clone();
        let b64 = encode_snip_rgb_to_base64(src).unwrap();
        assert!(b64.starts_with("iVBORw0KGgo"));
        let bytes = STANDARD.decode(b64).unwrap();
        assert!(bytes.len() <= SNIP_PNG_MAX_BYTES);
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Png);
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Png)
            .unwrap()
            .to_rgb8();
        assert_eq!(decoded, expected);
    }

    #[test]
    fn encode_snip_falls_back_to_jpeg_when_png_exceeds_byte_cap() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next_byte = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 32) as u8
        };
        let (w, h) = (700u32, 600u32);
        let mut raw = vec![0u8; (w * h * 3) as usize];
        for b in &mut raw {
            *b = next_byte();
        }
        let img = RgbImage::from_raw(w, h, raw).unwrap();
        let b64 = encode_snip_rgb_to_base64(img).unwrap();
        assert!(!b64.starts_with("iVBORw0KGgo"));
        let bytes = STANDARD.decode(b64).unwrap();
        assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Jpeg);
        let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).unwrap();
        assert_eq!(decoded.width(), w);
        assert_eq!(decoded.height(), h);
    }

    #[test]
    fn encode_snip_uses_jpeg_above_pixel_threshold() {
        for (w, h) in [(900u32, 700u32), (1200u32, 900u32)] {
            let img = RgbImage::from_pixel(w, h, image::Rgb([24, 32, 48]));
            let b64 = encode_snip_rgb_to_base64(img).unwrap();
            assert!(!b64.starts_with("iVBORw0KGgo"));
            let bytes = STANDARD.decode(b64).unwrap();
            assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Jpeg);
            let decoded = image::load_from_memory_with_format(&bytes, ImageFormat::Jpeg).unwrap();
            assert_eq!(decoded.width(), w);
            assert_eq!(decoded.height(), h);
        }
    }
}
