use crate::hotkeys::get_hotkey_field;
use crate::markdown::{
    self, Block, CodeSpan, InlineRun, MarkdownDoc, TableAlign,
};
use crate::settings::{self, HotkeyConfig, Settings};
use crate::ui_state::{
    filter_model_pool, format_model_chip, format_model_option_label, format_opacity_pct,
    DropdownKind, FocusTarget, HitId, HitRegion, RectF, ScrollState, SettingsFormState,
    TextFieldState, UiState, ViewKind, MAX_DROPDOWN_VISIBLE,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::f32::consts::PI;
use std::mem;
use std::ptr;
use std::sync::Arc;
use windows::core::{w, Interface, IUnknown};
use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows_numerics::Vector2 as D2D_POINT_2F;
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_NONE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_HIT_TEST_METRICS, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP,
    HDC, HGDIOBJ,
};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

// Design tokens matching Mark v0.2.3
const C_BRAND: u32 = rgba(0x38, 0xbd, 0xf8, 0xff);
const C_BRAND_STRONG: u32 = rgba(0x0e, 0xa5, 0xe9, 0xff);
const C_BRAND_SOFT: u32 = rgba(0x7d, 0xd3, 0xfc, 0xff);
const C_STEALTH_SOFT: u32 = rgba(0x6e, 0xe7, 0xb7, 0xff);
const C_DANGER: u32 = rgba(0xfb, 0x71, 0x85, 0xff);
const C_DANGER_SOFT: u32 = rgba(0xfe, 0xcd, 0xd3, 0xff);
const C_WARN: u32 = rgba(0xfb, 0xbf, 0x24, 0xff);
const C_WARN_SOFT: u32 = rgba(0xfd, 0xe6, 0x8a, 0xff);
const C_TEXT_PRIMARY: u32 = rgba(0xf1, 0xf5, 0xf9, 0xff);
const C_TEXT_HEAD: u32 = rgba(0xf8, 0xfa, 0xfc, 0xff);
const C_TEXT_BODY: u32 = rgba(0xe2, 0xe8, 0xf0, 0xff);
const C_TEXT_MUTED: u32 = rgba(0xb8, 0xc5, 0xd6, 0xff);
const C_TEXT_PLACEHOLDER: u32 = rgba(0x94, 0xa3, 0xb8, 0xff);
const C_SURFACE_CONTROL: u32 = rgba(0x02, 0x06, 0x17, 0xc7);
const C_SURFACE_CARD: u32 = rgba(0x0f, 0x17, 0x2a, 0x9e);
const C_SURFACE_ELEVATED: u32 = rgba(0x0f, 0x17, 0x2a, 0xfa);
const C_CODE_BG: u32 = rgba(0x02, 0x06, 0x17, 0xeb);
const C_CODE_HDR: u32 = rgba(0x1e, 0x29, 0x3b, 0x94);
const C_BORDER_SUBTLE: u32 = rgba(0x94, 0xa3, 0xb8, 0x42);
const C_BORDER_HAIRLINE: u32 = rgba(0xff, 0xff, 0xff, 0x18);
const C_BORDER_CONTROL: u32 = rgba(0x94, 0xa3, 0xb8, 0x85);
const C_BORDER_INTERACTIVE: u32 = rgba(0x38, 0xbd, 0xf8, 0x88);
const C_SCROLLBAR_THUMB: u32 = rgba(0x94, 0xa3, 0xb8, 0x8c);
const C_WHITE: u32 = rgba(0xff, 0xff, 0xff, 0xff);
const C_DARK_INK: u32 = rgba(0x02, 0x06, 0x17, 0xff);

pub const HEADER_H: f32 = 42.0;
pub const FOOTER_H: f32 = 42.0;
const PAD_X: f32 = 14.0;
const PAD_Y: f32 = 12.0;
const SCROLLBAR_W: f32 = 8.0;
const FEEDBACK_SECS: f32 = 2.0;

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> u32 {
    ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | (a as u32)
}

fn color_f(packed: u32) -> D2D1_COLOR_F {
    let r = ((packed >> 24) & 0xff) as f32 / 255.0;
    let g = ((packed >> 16) & 0xff) as f32 / 255.0;
    let b = ((packed >> 8) & 0xff) as f32 / 255.0;
    let a = (packed & 0xff) as f32 / 255.0;
    D2D1_COLOR_F { r, g, b, a }
}

fn pack_rgba_f(c: [f32; 4]) -> u32 {
    let r = (c[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (c[3].clamp(0.0, 1.0) * 255.0).round() as u8;
    rgba(r, g, b, a)
}

fn with_alpha(packed: u32, a: u8) -> u32 {
    (packed & 0xFFFF_FF00) | (a as u32)
}

fn d2d_pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { X: x, Y: y }
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x,
        top: r.y,
        right: r.x + r.w,
        bottom: r.y + r.h,
    }
}

fn d2d_round(r: RectF, rad: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(r),
        radiusX: rad,
        radiusY: rad,
    }
}

pub struct FieldHit {
    pub target: FocusTarget,
    pub layout: IDWriteTextLayout,
    pub origin_x: f32,
    pub origin_y: f32,
    pub rect: RectF,
}

pub struct PaintFrameOutput {
    pub hits: Vec<HitRegion>,
    pub fields: Vec<FieldHit>,
    pub thumb_rect: Option<RectF>,
    pub track_rect: Option<RectF>,
    pub content_h: f32,
    pub viewport_h: f32,
    pub header_height: f32,
    pub slider_rect: Option<RectF>,
    pub output_origin: Option<(f32, f32)>,
    pub output_vp: RectF,
}

#[derive(Clone, Copy)]
enum FmtId {
    Ui10,
    Ui11,
    Ui11Semi,
    Ui12,
    Ui12Semi,
    Ui13Semi,
    Ui14,
    Ui15Semi,
    H1,
    H2,
    H3,
    Mono10,
    Mono11,
    Mono12,
    Math15,
}

pub struct Formats {
    pub ui_10: IDWriteTextFormat,
    pub ui_11: IDWriteTextFormat,
    pub ui_11_semi: IDWriteTextFormat,
    pub ui_12: IDWriteTextFormat,
    pub ui_12_semi: IDWriteTextFormat,
    pub ui_13_semi: IDWriteTextFormat,
    pub ui_14: IDWriteTextFormat,
    pub ui_15_semi: IDWriteTextFormat,
    pub h1: IDWriteTextFormat,
    pub h2: IDWriteTextFormat,
    pub h3: IDWriteTextFormat,
    pub mono_10: IDWriteTextFormat,
    pub mono_11: IDWriteTextFormat,
    pub mono_12: IDWriteTextFormat,
    pub math_15: IDWriteTextFormat,
}

impl Formats {
    fn get(&self, id: FmtId) -> &IDWriteTextFormat {
        match id {
            FmtId::Ui10 => &self.ui_10,
            FmtId::Ui11 => &self.ui_11,
            FmtId::Ui11Semi => &self.ui_11_semi,
            FmtId::Ui12 => &self.ui_12,
            FmtId::Ui12Semi => &self.ui_12_semi,
            FmtId::Ui13Semi => &self.ui_13_semi,
            FmtId::Ui14 => &self.ui_14,
            FmtId::Ui15Semi => &self.ui_15_semi,
            FmtId::H1 => &self.h1,
            FmtId::H2 => &self.h2,
            FmtId::H3 => &self.h3,
            FmtId::Mono10 => &self.mono_10,
            FmtId::Mono11 => &self.mono_11,
            FmtId::Mono12 => &self.mono_12,
            FmtId::Math15 => &self.math_15,
        }
    }
}

enum CachedOutputItem {
    RichText {
        rel_x: f32,
        rel_y: f32,
        w: f32,
        h: f32,
        color: u32,
        layout: IDWriteTextLayout,
        links: Vec<(u32, u32, String)>,
    },
    SimpleText {
        text: String,
        fmt: FmtId,
        rect: RectF,
        color: u32,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        color: u32,
        width: f32,
    },
    MathFraction {
        box_r: RectF,
        nl: IDWriteTextLayout,
        dl: IDWriteTextLayout,
        nh: f32,
        line_w: f32,
    },
    MathBlock {
        box_r: RectF,
        layout: IDWriteTextLayout,
    },
    BlockQuoteOverlay {
        rect: RectF,
    },
    CodeBlock {
        box_r: RectF,
        idx: usize,
        lang_lower: String,
        layout: IDWriteTextLayout,
    },
    Table {
        box_r: RectF,
        ncols: usize,
        col_w: f32,
        h_row_h: f32,
        headers: Vec<IDWriteTextLayout>,
        rows: Vec<(f32, f32, Vec<IDWriteTextLayout>)>,
    },
}

struct CachedOutputLayout {
    doc: Arc<MarkdownDoc>,
    inner_w_bits: u32,
    dpi_bits: u32,
    content_h: f32,
    items: Vec<CachedOutputItem>,
}

enum FieldCacheKey {
    Masked { char_count: usize },
    Plain(String),
}

struct CachedFieldLayout {
    key: FieldCacheKey,
    inner_w_bits: u32,
    dpi_bits: u32,
    multiline: bool,
    layout: IDWriteTextLayout,
}

fn field_slot(target: FocusTarget) -> Option<usize> {
    match target {
        FocusTarget::ApiKey => Some(0),
        FocusTarget::BaseUrl => Some(1),
        FocusTarget::Model => Some(2),
        FocusTarget::SystemPrompt => Some(3),
        FocusTarget::Hotkey(_) => None,
    }
}

fn get_brush<'a>(
    rt: &ID2D1DCRenderTarget,
    brushes: &'a mut HashMap<u32, ID2D1SolidColorBrush>,
    packed: u32,
) -> &'a ID2D1SolidColorBrush {
    use std::collections::hash_map::Entry;
    if brushes.len() > 256 && !brushes.contains_key(&packed) {
        brushes.clear();
    }
    match brushes.entry(packed) {
        Entry::Occupied(e) => e.into_mut(),
        Entry::Vacant(e) => {
            let col = color_f(packed);
            let b = unsafe { rt.CreateSolidColorBrush(&col, None) }.expect("brush");
            e.insert(b)
        }
    }
}

fn layout_from_scratch(
    dw: &IDWriteFactory,
    scratch: &mut Vec<u16>,
    text: &str,
    fmt: &IDWriteTextFormat,
    max_w: f32,
    max_h: f32,
    wrap: bool,
) -> IDWriteTextLayout {
    scratch.clear();
    scratch.extend(text.encode_utf16());
    let layout = unsafe {
        dw.CreateTextLayout(scratch, fmt, max_w.max(1.0), max_h.max(1.0))
            .expect("CreateTextLayout")
    };
    if scratch.capacity() > 64 * 1024 {
        *scratch = Vec::with_capacity(256);
    }
    unsafe {
        let _ = layout.SetWordWrapping(if wrap {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        });
    }
    layout
}

pub struct Renderer {
    _d2d: ID2D1Factory,
    dw: IDWriteFactory,
    rt: ID2D1DCRenderTarget,
    fmt: Formats,
    brushes: HashMap<u32, ID2D1SolidColorBrush>,
    u16_scratch: Vec<u16>,
    output_cache: Option<CachedOutputLayout>,
    field_cache: [Option<CachedFieldLayout>; 4],
    mem_dc: HDC,
    dib_bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    phys_w: i32,
    phys_h: i32,
    pub last_frame: PaintFrameOutput,
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.output_cache = None;
        self.field_cache = [None, None, None, None];
        self.brushes.clear();
        unsafe {
            if !self.mem_dc.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old_bmp);
                if !self.dib_bmp.is_invalid() {
                    let _ = DeleteObject(self.dib_bmp.into());
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

fn make_fmt(
    dw: &IDWriteFactory,
    family: windows::core::PCWSTR,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    style: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_STYLE,
    size: f32,
) -> Result<IDWriteTextFormat, String> {
    let f = unsafe {
        dw.CreateTextFormat(
            family,
            None,
            weight,
            style,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!("en-us"),
        )
        .map_err(|e| format!("CreateTextFormat failed: {e}"))?
    };
    Ok(f)
}

impl Renderer {
    pub fn new() -> Result<Self, String> {
        let d2d: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
            .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_NONE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let rt = unsafe { d2d.CreateDCRenderTarget(&props) }
            .map_err(|e| format!("CreateDCRenderTarget failed: {e}"))?;
        unsafe {
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            rt.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        let fmt = Formats {
            ui_10: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 10.0)?,
            ui_11: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 11.0)?,
            ui_11_semi: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 11.0)?,
            ui_12: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 12.0)?,
            ui_12_semi: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 12.0)?,
            ui_13_semi: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 13.0)?,
            ui_14: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 14.0)?,
            ui_15_semi: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 15.0)?,
            h1: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 18.0)?,
            h2: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 16.0)?,
            h3: make_fmt(&dw, w!("Segoe UI"), DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, 14.5)?,
            mono_10: make_fmt(&dw, w!("Consolas"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 10.0)?,
            mono_11: make_fmt(&dw, w!("Consolas"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 11.0)?,
            mono_12: make_fmt(&dw, w!("Consolas"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, 12.0)?,
            math_15: make_fmt(&dw, w!("Cambria Math"), DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_ITALIC, 15.5)?,
        };

        let mem_dc = unsafe { CreateCompatibleDC(None) };
        if mem_dc.is_invalid() {
            return Err("CreateCompatibleDC failed".into());
        }

        Ok(Self {
            _d2d: d2d,
            dw,
            rt,
            fmt,
            brushes: HashMap::with_capacity(32),
            u16_scratch: Vec::with_capacity(256),
            output_cache: None,
            field_cache: [None, None, None, None],
            mem_dc,
            dib_bmp: HBITMAP::default(),
            old_bmp: HGDIOBJ::default(),
            phys_w: 0,
            phys_h: 0,
            last_frame: PaintFrameOutput {
                hits: Vec::new(),
                fields: Vec::new(),
                thumb_rect: None,
                track_rect: None,
                content_h: 0.0,
                viewport_h: 0.0,
                header_height: HEADER_H,
                slider_rect: None,
                output_origin: None,
                output_vp: RectF::default(),
            },
        })
    }

    fn ensure_surface(&mut self, w: i32, h: i32) -> Result<(), String> {
        let w = w.max(1);
        let h = h.max(1);
        if self.phys_w == w && self.phys_h == h && !self.dib_bmp.is_invalid() {
            return Ok(());
        }
        unsafe {
            if !self.dib_bmp.is_invalid() {
                let _ = SelectObject(self.mem_dc, self.old_bmp);
                let _ = DeleteObject(self.dib_bmp.into());
                self.dib_bmp = HBITMAP::default();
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
            let mut bits: *mut core::ffi::c_void = ptr::null_mut();
            let bmp = CreateDIBSection(Some(self.mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("CreateDIBSection failed: {e}"))?;
            self.old_bmp = SelectObject(self.mem_dc, bmp.into());
            self.dib_bmp = bmp;
            self.phys_w = w;
            self.phys_h = h;
        }
        Ok(())
    }

    fn fill_round(&mut self, r: RectF, rad: f32, col: u32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        unsafe { self.rt.FillRoundedRectangle(&d2d_round(r, rad), b) };
    }

    fn stroke_round(&mut self, r: RectF, rad: f32, col: u32, width: f32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        unsafe { self.rt.DrawRoundedRectangle(&d2d_round(r, rad), b, width, None) };
    }

    fn fill_rect(&mut self, r: RectF, col: u32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        unsafe { self.rt.FillRectangle(&d2d_rect(r), b) };
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, col: u32, width: f32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        unsafe {
            self.rt
                .DrawLine(d2d_pt(x0, y0), d2d_pt(x1, y1), b, width, None)
        };
    }

    fn draw_circle_fill(&mut self, cx: f32, cy: f32, r: f32, col: u32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        let el = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: d2d_pt(cx, cy),
            radiusX: r,
            radiusY: r,
        };
        unsafe { self.rt.FillEllipse(&el, b) };
    }

    fn draw_circle_stroke(&mut self, cx: f32, cy: f32, r: f32, col: u32, width: f32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        let el = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
            point: d2d_pt(cx, cy),
            radiusX: r,
            radiusY: r,
        };
        unsafe { self.rt.DrawEllipse(&el, b, width, None) };
    }

    fn layout_text(&mut self, text: &str, fmt: FmtId, max_w: f32, max_h: f32, wrap: bool) -> IDWriteTextLayout {
        layout_from_scratch(&self.dw, &mut self.u16_scratch, text, self.fmt.get(fmt), max_w, max_h, wrap)
    }

    fn measure_layout(layout: &IDWriteTextLayout) -> (f32, f32) {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = layout.GetMetrics(&mut m);
        }
        (m.widthIncludingTrailingWhitespace, m.height)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_simple(&mut self, text: &str, fmt: FmtId, r: RectF, col: u32, center_h: bool, center_v: bool, clip: bool) {
        let layout = self.layout_text(text, fmt, r.w, r.h, false);
        unsafe {
            let _ = layout.SetTextAlignment(if center_h {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let _ = layout.SetParagraphAlignment(if center_v {
                DWRITE_PARAGRAPH_ALIGNMENT_CENTER
            } else {
                DWRITE_PARAGRAPH_ALIGNMENT_NEAR
            });
        }
        let b = get_brush(&self.rt, &mut self.brushes, col);
        let opts = if clip {
            D2D1_DRAW_TEXT_OPTIONS_CLIP
        } else {
            D2D1_DRAW_TEXT_OPTIONS_NONE
        };
        unsafe {
            self.rt
                .DrawTextLayout(d2d_pt(r.x, r.y), &layout, b, opts);
        }
    }

    fn draw_layout(&mut self, layout: &IDWriteTextLayout, x: f32, y: f32, col: u32) {
        let b = get_brush(&self.rt, &mut self.brushes, col);
        unsafe {
            self.rt.DrawTextLayout(
                d2d_pt(x, y),
                layout,
                b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn paint(
        &mut self,
        hwnd: HWND,
        phys_w: i32,
        phys_h: i32,
        dpi: f32,
        ui: &UiState,
        settings: &Settings,
        pool_models: &[String],
        pool_vision: &HashMap<String, bool>,
        active_hotkeys: &HotkeyConfig,
        form: Option<&SettingsFormState>,
        scroll: &mut ScrollState,
        hover: Option<&HitId>,
        caret_visible: bool,
    ) -> Result<(), String> {
        self.ensure_surface(phys_w, phys_h)?;
        let w = phys_w as f32 * 96.0 / dpi;
        let h = phys_h as f32 * 96.0 / dpi;

        let bind_rc = RECT {
            left: 0,
            top: 0,
            right: phys_w,
            bottom: phys_h,
        };
        let mut hits: Vec<HitRegion> = Vec::with_capacity(48);
        let mut fields: Vec<FieldHit> = Vec::new();
        let mut slider_rect: Option<RectF> = None;
        let mut output_origin: Option<(f32, f32)> = None;

        unsafe {
            self.rt
                .BindDC(self.mem_dc, &bind_rc)
                .map_err(|e| format!("BindDC failed: {e}"))?;
            self.rt.SetDpi(dpi, dpi);
            self.rt.BeginDraw();
            let clear = D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            self.rt.Clear(Some(&clear));
        }

        let opacity = if let Some(f) = form.filter(|_| ui.view() == ViewKind::Settings) {
            settings::clamp_opacity(f.opacity)
        } else {
            settings::clamp_opacity(settings.opacity)
        };
        let shell_alpha = (opacity * 255.0).round().clamp(102.0, 243.0) as u8;
        let shell_rect = RectF::new(0.5, 0.5, (w - 1.0).max(1.0), (h - 1.0).max(1.0));
        self.fill_round(shell_rect, 12.0, rgba(11, 15, 24, shell_alpha));
        // Subtle top highlight sheen matching v0.2.3 gradient.
        self.fill_round(
            RectF::new(1.0, 1.0, (w - 2.0).max(1.0), 42.0),
            11.0,
            rgba(255, 255, 255, 11),
        );
        self.stroke_round(
            shell_rect,
            12.0,
            if ui.interactive {
                C_BORDER_INTERACTIVE
            } else {
                C_BORDER_SUBTLE
            },
            1.0,
        );

        // Header
        self.draw_header(w, ui, settings, pool_models, hover, &mut hits);

        // Footer
        self.draw_footer(w, h, active_hotkeys);

        // Main clipped viewport (shorten clip in Settings so scrolled fields stay above Cancel/Save bar)
        let vp_rect = RectF::new(0.0, HEADER_H, w, (h - HEADER_H - FOOTER_H).max(1.0));
        let inner_w = (w - PAD_X * 2.0 - SCROLLBAR_W).max(80.0);
        let view = ui.view();
        let content_vp = if view == ViewKind::Settings {
            RectF::new(
                vp_rect.x,
                vp_rect.y,
                vp_rect.w,
                (vp_rect.h - Self::SETTINGS_BAR_H).max(1.0),
            )
        } else {
            vp_rect
        };

        if ui.doc.is_none() {
            self.output_cache = None;
        }
        if view != ViewKind::Settings {
            self.field_cache = [None, None, None, None];
        }

        unsafe {
            self.rt.PushAxisAlignedClip(
                &d2d_rect(content_vp),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        scroll.viewport_h = content_vp.h;
        match view {
            ViewKind::Empty => {
                scroll.content_h = content_vp.h;
                scroll.sync_after_layout(false);
                self.draw_empty_view(content_vp, ui, settings, active_hotkeys, hover, &mut hits);
            }
            ViewKind::Loading => {
                scroll.content_h = content_vp.h;
                scroll.sync_after_layout(false);
                self.draw_loading_view(content_vp, ui, settings);
            }
            ViewKind::Error => {
                let err = ui.error.as_deref().unwrap_or("Unknown error");
                let err_lay = self.layout_text(err, FmtId::Ui12, inner_w - 28.0, 4000.0, true);
                let (_, th) = Self::measure_layout(&err_lay);
                let box_h = 34.0 + th + 48.0;
                scroll.content_h = box_h + PAD_Y * 2.0;
                scroll.sync_after_layout(false);
                self.draw_error_view(
                    content_vp,
                    inner_w,
                    scroll.offset_y,
                    &err_lay,
                    th,
                    box_h,
                    ui,
                    hover,
                    &mut hits,
                );
            }
            ViewKind::Output => {
                if let Some(doc) = ui.doc.as_ref() {
                    self.ensure_output_layout(doc, inner_w, dpi);
                    let ch = self.output_cache.as_ref().map_or(0.0, |c| c.content_h);
                    scroll.content_h = ch;
                    scroll.sync_after_layout(ui.streaming);
                    let origin_x = content_vp.x + PAD_X;
                    let origin_y = content_vp.y + PAD_Y - scroll.offset_y;
                    output_origin = Some((origin_x, origin_y));
                    self.draw_output_cached(
                        origin_x,
                        origin_y,
                        content_vp,
                        ui,
                        hover,
                        &mut hits,
                    );
                } else {
                    scroll.content_h = content_vp.h;
                    scroll.sync_after_layout(false);
                }
            }
            ViewKind::Settings => {
                if let Some(f) = form {
                    let (ch, err_lay) = self.measure_settings_height(inner_w, f);
                    scroll.content_h = ch;
                    scroll.sync_after_layout(false);
                    slider_rect = self.draw_settings_view(
                        content_vp,
                        inner_w,
                        scroll.offset_y,
                        dpi,
                        f,
                        err_lay.as_ref(),
                        hover,
                        caret_visible,
                        &mut hits,
                        &mut fields,
                    );
                } else {
                    scroll.content_h = content_vp.h;
                    scroll.sync_after_layout(false);
                }
            }
        }
        let content_h = scroll.content_h;

        // Scrollbar inside content clip
        let (track_rect, thumb_rect) = self.draw_scrollbar(content_vp, scroll, hover, &mut hits);

        unsafe {
            self.rt.PopAxisAlignedClip();
        }

        // Full viewport clip for overlays (Settings action bar, Latest pill, dropdown popups)
        unsafe {
            self.rt.PushAxisAlignedClip(
                &d2d_rect(vp_rect),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }

        if view == ViewKind::Settings {
            self.draw_settings_actions_bar(vp_rect, hover, &mut hits);
        }

        // Floating "Latest" pill when scrolled up during Output
        if view == ViewKind::Output && !scroll.pinned && scroll.max_offset() > 4.0 {
            let pill = RectF::new(w - 84.0, vp_rect.bottom() - 36.0, 68.0, 26.0);
            let is_hov = hover == Some(&HitId::JumpBottom);
            self.fill_round(
                pill,
                13.0,
                if is_hov {
                    rgba(14, 165, 233, 96)
                } else {
                    rgba(11, 15, 24, 235)
                },
            );
            self.stroke_round(pill, 13.0, C_BRAND, 1.0);
            self.draw_text_simple("↓ Latest", FmtId::Ui11Semi, pill, C_BRAND_SOFT, true, true, false);
            hits.push(HitRegion {
                rect: pill,
                id: HitId::JumpBottom,
            });
        }

        // Floating dropdown popup drawn last on top of main view with winning hit precedence.
        if view == ViewKind::Settings {
            if let Some(f) = form {
                if let Some(kind) = f.open_dropdown {
                    let popup_hits = self.draw_dropdown_popup(vp_rect, f, kind, &hits, hover);
                    hits.extend(popup_hits);
                }
            }
        } else if ui.header_models_open {
            let popup_hits = self.draw_header_models_popup(w, vp_rect, settings, ui, pool_models, pool_vision, &hits, hover);
            hits.extend(popup_hits);
        }

        unsafe {
            self.rt.PopAxisAlignedClip();
        }

        let end_res = unsafe { self.rt.EndDraw(None, None) };
        if let Err(e) = end_res {
            return Err(format!("EndDraw failed: {e}"));
        }

        // Present layered DIB with per-pixel premultiplied alpha.
        let size = SIZE {
            cx: phys_w,
            cy: phys_h,
        };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                None,
                Some(&size),
                Some(self.mem_dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow failed: {e}"))?;
        }

        self.last_frame = PaintFrameOutput {
            hits,
            fields,
            thumb_rect,
            track_rect,
            content_h,
            viewport_h: vp_rect.h,
            header_height: HEADER_H,
            slider_rect,
            output_origin,
            output_vp: content_vp,
        };
        Ok(())
    }

    fn draw_header(
        &mut self,
        w: f32,
        ui: &UiState,
        settings: &Settings,
        pool_models: &[String],
        hover: Option<&HitId>,
        hits: &mut Vec<HitRegion>,
    ) {
        self.draw_line(1.0, HEADER_H - 0.5, w - 1.0, HEADER_H - 0.5, C_BORDER_HAIRLINE, 1.0);

        // Streaming sweep accent bar along bottom of header.
        if ui.streaming {
            let sweep_w = (w * 0.42).max(90.0);
            let t = (ui.spinner_phase * 0.55) % 1.0;
            let sx = -sweep_w + t * (w + sweep_w);
            let x0 = sx.max(1.0);
            let x1 = (sx + sweep_w).min(w - 1.0);
            if x1 > x0 {
                self.fill_rect(RectF::new(x0, HEADER_H - 2.0, x1 - x0, 2.0), C_BRAND);
            }
        }

        // Right-side action buttons laid out right-to-left.
        let mut rx = w - 10.0;
        let btn_s = 24.0;
        let by = (HEADER_H - btn_s) * 0.5;

        let in_settings = ui.view() == ViewKind::Settings;
        let settings_r = RectF::new(rx - btn_s, by, btn_s, btn_s);
        self.draw_icon_btn(settings_r, hover == Some(&HitId::SettingsToggle), false, false, false);
        if in_settings {
            self.draw_x_icon(settings_r, C_TEXT_PRIMARY);
        } else {
            self.draw_gear_icon(settings_r, C_TEXT_MUTED);
        }
        hits.push(HitRegion { rect: settings_r, id: HitId::SettingsToggle });
        rx = settings_r.x - 4.0;

        if ui.show_clear() {
            let r = RectF::new(rx - btn_s, by, btn_s, btn_s);
            self.draw_icon_btn(r, hover == Some(&HitId::Clear), false, false, false);
            self.draw_trash_icon(r, C_TEXT_MUTED);
            hits.push(HitRegion { rect: r, id: HitId::Clear });
            rx = r.x - 4.0;
        }

        if ui.show_copy_all() {
            let r = RectF::new(rx - btn_s, by, btn_s, btn_s);
            let fb = ui
                .copy_all_feedback
                .filter(|(_, t)| t.elapsed().as_secs_f32() < FEEDBACK_SECS)
                .map(|(ok, _)| ok);
            self.draw_icon_btn(
                r,
                hover == Some(&HitId::CopyAll),
                false,
                fb == Some(true),
                fb == Some(false),
            );
            if fb == Some(true) {
                self.draw_check_icon(r, C_STEALTH_SOFT);
            } else {
                self.draw_copy_icon(r, if fb == Some(false) { C_DANGER_SOFT } else { C_TEXT_MUTED });
            }
            hits.push(HitRegion { rect: r, id: HitId::CopyAll });
            rx = r.x - 4.0;
        }

        if ui.show_retry() {
            let r = RectF::new(rx - btn_s, by, btn_s, btn_s);
            self.draw_icon_btn(r, hover == Some(&HitId::Retry), false, false, false);
            self.draw_retry_icon(r, C_TEXT_MUTED);
            hits.push(HitRegion { rect: r, id: HitId::Retry });
            rx = r.x - 4.0;
        }

        if ui.show_stop() {
            let r = RectF::new(rx - btn_s, by, btn_s, btn_s);
            self.draw_icon_btn(r, hover == Some(&HitId::Stop), true, false, false);
            self.fill_round(
                RectF::new(r.x + 7.5, r.y + 7.5, 9.0, 9.0),
                1.8,
                C_DANGER_SOFT,
            );
            hits.push(HitRegion { rect: r, id: HitId::Stop });
            rx = r.x - 6.0;
        }

        if ui.streaming {
            let live_r = RectF::new(rx - 36.0, by, 34.0, btn_s);
            let pulse_a = ((0.5 + 0.5 * (ui.spinner_phase * 2.5).sin()) * 170.0 + 85.0) as u8;
            self.draw_circle_fill(live_r.x + 4.0, HEADER_H * 0.5, 3.0, with_alpha(C_BRAND, pulse_a));
            self.draw_text_simple("Live", FmtId::Ui11Semi, RectF::new(live_r.x + 10.0, live_r.y, 26.0, live_r.h), C_BRAND_SOFT, false, true, false);
            rx = live_r.x - 6.0;
        }

        // Left side: logo + Mark + Mode pill + optional model chip.
        let mark_r = RectF::new(11.0, (HEADER_H - 15.0) * 0.5, 15.0, 15.0);
        self.stroke_round(mark_r, 3.5, with_alpha(C_BRAND_SOFT, 145), 1.4);
        self.draw_line(mark_r.x + 4.5, mark_r.y + 7.5, mark_r.x + 10.5, mark_r.y + 7.5, C_BRAND_SOFT, 1.4);
        self.draw_line(mark_r.x + 7.5, mark_r.y + 4.5, mark_r.x + 7.5, mark_r.y + 10.5, C_BRAND_SOFT, 1.4);

        self.draw_text_simple("Mark", FmtId::Ui12Semi, RectF::new(32.0, 0.0, 36.0, HEADER_H), C_TEXT_PRIMARY, false, true, false);

        let pill_text = if ui.interactive { "Interactive" } else { "Stealth" };
        let pill_w = if ui.interactive { 80.0 } else { 60.0 };
        let pill_r = RectF::new(70.0, (HEADER_H - 22.0) * 0.5, pill_w, 22.0);
        let pill_hov = hover == Some(&HitId::ModeToggle);
        let (p_bg, p_bd, p_fg) = if ui.interactive {
            (
                rgba(14, 165, 233, if pill_hov { 74 } else { 46 }),
                rgba(56, 189, 248, if pill_hov { 220 } else { 158 }),
                C_BRAND_SOFT,
            )
        } else {
            (
                rgba(16, 185, 129, if pill_hov { 58 } else { 36 }),
                rgba(52, 211, 153, if pill_hov { 205 } else { 140 }),
                C_STEALTH_SOFT,
            )
        };
        self.fill_round(pill_r, 11.0, p_bg);
        self.stroke_round(pill_r, 11.0, p_bd, 1.0);
        self.draw_circle_fill(pill_r.x + 10.0, HEADER_H * 0.5, 3.0, p_fg);
        self.draw_text_simple(
            pill_text,
            FmtId::Ui11Semi,
            RectF::new(pill_r.x + 16.0, pill_r.y, pill_r.w - 19.0, pill_r.h),
            p_fg,
            false,
            true,
            false,
        );
        hits.push(HitRegion { rect: pill_r, id: HitId::ModeToggle });

        // Model chip if header has enough room.
        let chip_x = pill_r.right() + 7.0;
        let chip_avail = rx - chip_x - 4.0;
        if w >= 384.0 && chip_avail > 48.0 {
            let chip = format_model_chip(&settings.model, &settings.reasoning_effort);
            if !chip.is_empty() {
                let clickable = !in_settings && ui.interactive;
                let show_chev = clickable && !pool_models.is_empty();
                let text_pad_r = if show_chev { 20.0 } else { 10.0 };
                let lay = self.layout_text(&chip, FmtId::Mono10, (chip_avail - text_pad_r).max(12.0), 18.0, false);
                let (tw, _) = Self::measure_layout(&lay);
                let cw = (tw + if show_chev { 22.0 } else { 12.0 }).min(chip_avail);
                let cr = RectF::new(chip_x, (HEADER_H - 19.0) * 0.5, cw, 19.0);
                let active = clickable && (hover == Some(&HitId::ModelChip) || ui.header_models_open);
                self.fill_round(cr, 4.0, if active { rgba(56, 189, 248, 36) } else { rgba(255, 255, 255, 14) });
                self.stroke_round(cr, 4.0, if active { rgba(56, 189, 248, 120) } else { rgba(255, 255, 255, 18) }, 1.0);
                let text_w = (cr.w - text_pad_r).max(8.0);
                self.draw_text_simple(&chip, FmtId::Mono10, RectF::new(cr.x + 6.0, cr.y, text_w, cr.h), if active { C_TEXT_PRIMARY } else { C_TEXT_MUTED }, false, true, true);
                if show_chev {
                    self.draw_text_simple(if ui.header_models_open { "▴" } else { "▾" }, FmtId::Ui10, RectF::new(cr.right() - 14.0, cr.y, 12.0, cr.h), if active { C_BRAND_SOFT } else { C_TEXT_MUTED }, true, true, false);
                }
                if clickable {
                    hits.push(HitRegion { rect: cr, id: HitId::ModelChip });
                }
            }
        }
        // Header drag region sits underneath interactive buttons (lower precedence when hit-testing in reverse).
        hits.insert(0, HitRegion {
            rect: RectF::new(0.0, 0.0, w, HEADER_H),
            id: HitId::HeaderDrag,
        });
    }

    fn draw_footer(&mut self, w: f32, h: f32, hk: &HotkeyConfig) {
        let fy = h - FOOTER_H;
        self.fill_rect(RectF::new(1.0, fy, w - 2.0, FOOTER_H - 1.0), rgba(2, 6, 23, 82));
        self.draw_line(1.0, fy + 0.5, w - 1.0, fy + 0.5, C_BORDER_HAIRLINE, 1.0);

        let cols = if w < 344.0 { 2 } else { 3 };
        let col_w = (w - 20.0) / cols as f32;
        let items = [
            (hk.capture_full.as_str(), "Full"),
            (hk.capture_snip.as_str(), "Snip"),
            (hk.toggle_mode.as_str(), "Mode"),
            (hk.toggle_visibility.as_str(), "Hide"),
            (hk.toggle_tray.as_str(), "Tray"),
            (hk.cancel_clear.as_str(), "Clear"),
        ];
        for (idx, (key, label)) in items.iter().enumerate() {
            let col = (idx % cols) as f32;
            let row = (idx / cols) as f32;
            let x = 10.0 + col * col_w;
            let y = fy + 5.0 + row * 17.0;
            let kw = self.draw_kbd_chip(key, x, y, 14.0);
            self.draw_text_simple(
                label,
                FmtId::Ui10,
                RectF::new(x + kw + 4.0, y, col_w - kw - 6.0, 14.0),
                C_TEXT_MUTED,
                false,
                true,
                true,
            );
        }
    }

    fn draw_kbd_chip(&mut self, text: &str, x: f32, y: f32, h: f32) -> f32 {
        let lay = self.layout_text(text, FmtId::Mono10, 120.0, h, false);
        let (tw, _) = Self::measure_layout(&lay);
        let w = (tw + 8.0).clamp(18.0, 88.0);
        let r = RectF::new(x, y, w, h);
        self.fill_round(r, 3.0, rgba(255, 255, 255, 20));
        self.stroke_round(r, 3.0, rgba(148, 163, 184, 66), 1.0);
        self.draw_text_simple(text, FmtId::Mono10, r, C_TEXT_PRIMARY, true, true, true);
        w
    }

    fn draw_icon_btn(&mut self, r: RectF, hovered: bool, stop: bool, copied: bool, failed: bool) {
        let (bg, bd) = if copied {
            (rgba(16, 185, 129, 44), rgba(52, 211, 153, 185))
        } else if failed {
            (rgba(244, 63, 94, 44), rgba(251, 113, 133, 185))
        } else if stop {
            (rgba(244, 63, 94, if hovered { 72 } else { 42 }), rgba(251, 113, 133, if hovered { 230 } else { 158 }))
        } else if hovered {
            (rgba(255, 255, 255, 30), C_BORDER_CONTROL)
        } else {
            (rgba(255, 255, 255, 13), rgba(148, 163, 184, 86))
        };
        self.fill_round(r, 6.0, bg);
        self.stroke_round(r, 6.0, bd, 1.0);
    }

    fn draw_copy_icon(&mut self, r: RectF, col: u32) {
        self.stroke_round(RectF::new(r.x + 9.0, r.y + 9.0, 9.0, 9.0), 1.5, col, 1.4);
        self.draw_line(r.x + 6.0, r.y + 6.0, r.x + 14.0, r.y + 6.0, col, 1.4);
        self.draw_line(r.x + 6.0, r.y + 6.0, r.x + 6.0, r.y + 14.0, col, 1.4);
    }

    fn draw_check_icon(&mut self, r: RectF, col: u32) {
        self.draw_line(r.x + 6.5, r.y + 12.5, r.x + 10.5, r.y + 16.0, col, 1.8);
        self.draw_line(r.x + 10.5, r.y + 16.0, r.x + 17.5, r.y + 8.0, col, 1.8);
    }

    fn draw_x_icon(&mut self, r: RectF, col: u32) {
        self.draw_line(r.x + 7.5, r.y + 7.5, r.x + 16.5, r.y + 16.5, col, 1.6);
        self.draw_line(r.x + 16.5, r.y + 7.5, r.x + 7.5, r.y + 16.5, col, 1.6);
    }

    fn draw_gear_icon(&mut self, r: RectF, col: u32) {
        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        self.draw_circle_stroke(cx, cy, 4.2, col, 1.5);
        self.draw_circle_fill(cx, cy, 1.5, col);
        for i in 0..8 {
            let ang = i as f32 * PI * 0.25;
            self.draw_line(
                cx + ang.cos() * 4.9,
                cy + ang.sin() * 4.9,
                cx + ang.cos() * 6.8,
                cy + ang.sin() * 6.8,
                col,
                1.5,
            );
        }
    }

    fn draw_trash_icon(&mut self, r: RectF, col: u32) {
        self.draw_line(r.x + 6.5, r.y + 7.5, r.x + 17.5, r.y + 7.5, col, 1.4);
        self.draw_line(r.x + 9.5, r.y + 5.5, r.x + 14.5, r.y + 5.5, col, 1.4);
        self.stroke_round(RectF::new(r.x + 7.5, r.y + 8.0, 9.0, 9.5), 1.2, col, 1.4);
    }

    fn draw_retry_icon(&mut self, r: RectF, col: u32) {
        let cx = r.x + r.w * 0.5;
        let cy = r.y + r.h * 0.5;
        self.draw_arc_segments(cx, cy, 5.2, -0.4, 4.6, col, 1.5);
        self.draw_line(cx + 4.8, cy - 2.0, cx + 6.2, cy - 5.5, col, 1.4);
        self.draw_line(cx + 4.8, cy - 2.0, cx + 1.8, cy - 3.6, col, 1.4);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_arc_segments(&mut self, cx: f32, cy: f32, rad: f32, start: f32, end: f32, col: u32, w: f32) {
        let steps = 20;
        let mut px = cx + start.cos() * rad;
        let mut py = cy + start.sin() * rad;
        for i in 1..=steps {
            let a = start + (end - start) * (i as f32 / steps as f32);
            let nx = cx + a.cos() * rad;
            let ny = cy + a.sin() * rad;
            self.draw_line(px, py, nx, ny, col, w);
            px = nx;
            py = ny;
        }
    }

    fn draw_empty_view(
        &mut self,
        vp: RectF,
        ui: &UiState,
        settings: &Settings,
        hk: &HotkeyConfig,
        hover: Option<&HitId>,
        hits: &mut Vec<HitRegion>,
    ) {
        let card_w = (vp.w - 40.0).clamp(240.0, 340.0);
        let cx = vp.x + vp.w * 0.5;
        let has_warn = !ui.has_api_key;
        let total_h = 44.0 + 14.0 + 24.0 + 14.0 + if has_warn { 42.0 } else { 0.0 } + 68.0 + 14.0 + 36.0;
        let mut y = vp.y + ((vp.h - total_h) * 0.5).max(16.0);

        // Emblem
        let emb = RectF::new(cx - 22.0, y, 44.0, 44.0);
        self.fill_round(emb, 12.0, rgba(56, 189, 248, 36));
        self.stroke_round(emb, 12.0, rgba(56, 189, 248, 82), 1.0);
        self.draw_circle_stroke(cx, y + 22.0, 4.5, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.x + 12.0, emb.y + 12.0, emb.x + 17.0, emb.y + 12.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.x + 12.0, emb.y + 12.0, emb.x + 12.0, emb.y + 17.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.right() - 12.0, emb.y + 12.0, emb.right() - 17.0, emb.y + 12.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.right() - 12.0, emb.y + 12.0, emb.right() - 12.0, emb.y + 17.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.x + 12.0, emb.bottom() - 12.0, emb.x + 17.0, emb.bottom() - 12.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.x + 12.0, emb.bottom() - 12.0, emb.x + 12.0, emb.bottom() - 17.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.right() - 12.0, emb.bottom() - 12.0, emb.right() - 17.0, emb.bottom() - 12.0, C_BRAND_SOFT, 1.6);
        self.draw_line(emb.right() - 12.0, emb.bottom() - 12.0, emb.right() - 12.0, emb.bottom() - 17.0, C_BRAND_SOFT, 1.6);
        y += 58.0;

        self.draw_text_simple("Ready to capture", FmtId::Ui15Semi, RectF::new(vp.x + 16.0, y, vp.w - 32.0, 24.0), C_TEXT_HEAD, true, true, false);
        y += 36.0;

        let x0 = cx - card_w * 0.5;
        if has_warn {
            let banner = RectF::new(x0, y, card_w, 34.0);
            self.fill_round(banner, 8.0, rgba(120, 53, 15, 92));
            self.stroke_round(banner, 8.0, rgba(251, 191, 36, 110), 1.0);
            let warn_txt = format!(
                "No API key saved for {}",
                settings::provider_spec(&settings.provider).label
            );
            self.draw_text_simple(&warn_txt, FmtId::Ui11, RectF::new(banner.x + 12.0, banner.y, banner.w - 86.0, banner.h), C_WARN_SOFT, false, true, true);
            let btn = RectF::new(banner.right() - 68.0, banner.y + 6.0, 60.0, 22.0);
            let hov = hover == Some(&HitId::OpenSettings);
            self.fill_round(btn, 5.0, rgba(251, 191, 36, if hov { 72 } else { 42 }));
            self.stroke_round(btn, 5.0, if hov { C_WARN } else { rgba(251, 191, 36, 140) }, 1.0);
            self.draw_text_simple("Add key", FmtId::Ui11Semi, btn, rgba(0xfe, 0xf3, 0xc7, 0xff), true, true, false);
            hits.push(HitRegion { rect: btn, id: HitId::OpenSettings });
            y += 46.0;
        }

        // Quick action cards
        let gap = 10.0;
        let qw = (card_w - gap) * 0.5;
        let q1 = RectF::new(x0, y, qw, 68.0);
        let q2 = RectF::new(x0 + qw + gap, y, qw, 68.0);
        for (rect, title, key, id) in [
            (q1, "Full Monitor", hk.capture_full.as_str(), HitId::ActionFull),
            (q2, "Region Snip", hk.capture_snip.as_str(), HitId::ActionSnip),
        ] {
            let hov = hover == Some(&id);
            self.fill_round(rect, 10.0, if hov { rgba(30, 41, 59, 190) } else { C_SURFACE_CARD });
            self.stroke_round(rect, 10.0, if hov { rgba(56, 189, 248, 145) } else { C_BORDER_SUBTLE }, 1.0);
            self.draw_text_simple(title, FmtId::Ui12Semi, RectF::new(rect.x + 12.0, rect.y + 12.0, rect.w - 24.0, 20.0), C_TEXT_PRIMARY, false, true, false);
            self.draw_kbd_chip(key, rect.x + 12.0, rect.y + 39.0, 17.0);
            hits.push(HitRegion { rect, id });
        }
        y += 82.0;

        let hint = if ui.interactive {
            "Interactive mode active · Drag header or click an action above.".to_string()
        } else {
            format!("Press {} for Interactive mode to drag, copy, or open Settings.", hk.toggle_mode)
        };
        let lay = self.layout_text(&hint, FmtId::Ui11, card_w, 48.0, true);
        unsafe {
            let _ = lay.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        self.draw_layout(&lay, x0, y, C_TEXT_MUTED);
    }

    fn draw_loading_view(&mut self, vp: RectF, ui: &UiState, settings: &Settings) {
        let cx = vp.x + vp.w * 0.5;
        let cy = vp.y + vp.h * 0.5 - 12.0;
        self.draw_circle_stroke(cx, cy - 18.0, 15.0, rgba(148, 163, 184, 62), 2.5);
        let start = ui.spinner_phase * 5.2;
        self.draw_arc_segments(cx, cy - 18.0, 15.0, start, start + 2.4, C_BRAND, 2.5);
        self.draw_text_simple("Analyzing screenshot…", FmtId::Ui13Semi, RectF::new(vp.x + 16.0, cy + 10.0, vp.w - 32.0, 22.0), C_TEXT_PRIMARY, true, true, false);
        let mut sy = cy + 34.0;
        if let Some(status) = ui.loading_status() {
            self.draw_text_simple(&status, FmtId::Mono11, RectF::new(vp.x + 16.0, sy, vp.w - 32.0, 18.0), C_TEXT_MUTED, true, true, false);
            sy += 20.0;
        }
        let chip = format_model_chip(&settings.model, &settings.reasoning_effort);
        if !chip.is_empty() {
            self.draw_text_simple(&chip, FmtId::Mono10, RectF::new(vp.x + 16.0, sy, vp.w - 32.0, 16.0), C_TEXT_MUTED, true, true, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_error_view(
        &mut self,
        vp: RectF,
        inner_w: f32,
        scroll_y: f32,
        lay: &IDWriteTextLayout,
        th: f32,
        box_h: f32,
        ui: &UiState,
        hover: Option<&HitId>,
        hits: &mut Vec<HitRegion>,
    ) {
        let bx = vp.x + PAD_X;
        let by = vp.y + PAD_Y - scroll_y;
        let box_r = RectF::new(bx, by, inner_w, box_h);

        self.fill_round(box_r, 10.0, rgba(76, 5, 25, 152));
        self.stroke_round(box_r, 10.0, rgba(251, 113, 133, 110), 1.0);
        self.draw_text_simple("⚠  Error", FmtId::Ui12Semi, RectF::new(bx + 14.0, by + 10.0, inner_w - 28.0, 20.0), rgba(0xff, 0xe4, 0xe6, 0xff), false, true, false);
        self.draw_layout(lay, bx + 14.0, by + 34.0, C_DANGER_SOFT);

        let mut ax = bx + 14.0;
        let ay = by + 34.0 + th + 12.0;
        if ui.show_error_retry() {
            let r = RectF::new(ax, ay, 56.0, 26.0);
            self.draw_secondary_btn(r, "Retry", hover == Some(&HitId::Retry));
            hits.push(HitRegion { rect: r, id: HitId::Retry });
            ax += 64.0;
        }
        let s_btn = RectF::new(ax, ay, 102.0, 26.0);
        self.draw_secondary_btn(s_btn, "Open Settings", hover == Some(&HitId::OpenSettings));
        hits.push(HitRegion { rect: s_btn, id: HitId::OpenSettings });
        ax += 110.0;
        let d_btn = RectF::new(ax, ay, 66.0, 26.0);
        if hover == Some(&HitId::DismissError) {
            self.fill_round(d_btn, 6.0, rgba(255, 255, 255, 20));
        }
        self.draw_text_simple("Dismiss", FmtId::Ui11, d_btn, C_TEXT_MUTED, true, true, false);
        hits.push(HitRegion { rect: d_btn, id: HitId::DismissError });
    }

    fn draw_secondary_btn(&mut self, r: RectF, label: &str, hovered: bool) {
        self.fill_round(r, 6.0, if hovered { rgba(30, 41, 59, 245) } else { rgba(15, 23, 42, 220) });
        self.stroke_round(r, 6.0, C_BORDER_CONTROL, 1.0);
        self.draw_text_simple(label, FmtId::Ui11Semi, r, if hovered { C_WHITE } else { C_TEXT_BODY }, true, true, false);
    }

    fn draw_primary_btn(&mut self, r: RectF, label: &str, hovered: bool) {
        self.fill_round(r, 6.0, if hovered { C_BRAND } else { C_BRAND_STRONG });
        self.draw_text_simple(label, FmtId::Ui11Semi, r, C_DARK_INK, true, true, false);
    }

    // --- Rich Markdown Output layout cache & rendering ---

    fn ensure_output_layout(&mut self, doc: &Arc<MarkdownDoc>, inner_w: f32, dpi: f32) {
        let iw_bits = inner_w.to_bits();
        let dpi_bits = dpi.to_bits();
        if let Some(c) = self.output_cache.as_ref() {
            if Arc::ptr_eq(&c.doc, doc) && c.inner_w_bits == iw_bits && c.dpi_bits == dpi_bits {
                return;
            }
        }
        let mut items = Vec::with_capacity(doc.blocks.len() * 2);
        let mut y = 0.0f32;
        for block in &doc.blocks {
            y = self.build_output_block(0.0, y, inner_w, block, &mut items);
        }
        self.output_cache = Some(CachedOutputLayout {
            doc: Arc::clone(doc),
            inner_w_bits: iw_bits,
            dpi_bits,
            content_h: y + PAD_Y * 2.0,
            items,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_output_cached(
        &mut self,
        origin_x: f32,
        origin_y: f32,
        vp: RectF,
        ui: &UiState,
        hover: Option<&HitId>,
        hits: &mut Vec<HitRegion>,
    ) {
        let Some(cache) = self.output_cache.take() else {
            return;
        };
        let shift = |r: RectF| RectF::new(origin_x + r.x, origin_y + r.y, r.w, r.h);

        for item in &cache.items {
            match item {
                CachedOutputItem::RichText {
                    rel_x,
                    rel_y,
                    h,
                    color,
                    layout,
                    ..
                } => {
                    let sy = origin_y + rel_y;
                    if sy + h >= vp.y - 40.0 && sy <= vp.bottom() + 40.0 {
                        self.draw_layout(layout, origin_x + rel_x, sy, *color);
                    }
                }
                CachedOutputItem::SimpleText {
                    text,
                    fmt,
                    rect,
                    color,
                } => {
                    let sr = shift(*rect);
                    if sr.bottom() >= vp.y - 40.0 && sr.y <= vp.bottom() + 40.0 {
                        self.draw_text_simple(text, *fmt, sr, *color, false, false, false);
                    }
                }
                CachedOutputItem::Line {
                    x0,
                    y0,
                    x1,
                    y1,
                    color,
                    width,
                } => {
                    let sy0 = origin_y + y0;
                    let sy1 = origin_y + y1;
                    if sy0.max(sy1) >= vp.y - 20.0 && sy0.min(sy1) <= vp.bottom() + 20.0 {
                        self.draw_line(origin_x + x0, sy0, origin_x + x1, sy1, *color, *width);
                    }
                }
                CachedOutputItem::MathFraction {
                    box_r,
                    nl,
                    dl,
                    nh,
                    line_w,
                } => {
                    let sr = shift(*box_r);
                    if sr.bottom() >= vp.y - 20.0 && sr.y <= vp.bottom() + 20.0 {
                        self.fill_round(sr, 8.0, rgba(15, 23, 42, 130));
                        self.stroke_round(sr, 8.0, rgba(56, 189, 248, 65), 1.0);
                        let cx = sr.x + sr.w * 0.5;
                        self.draw_layout(nl, sr.x + 16.0, sr.y + 9.0, C_TEXT_HEAD);
                        self.draw_line(cx - line_w * 0.5, sr.y + 13.0 + nh, cx + line_w * 0.5, sr.y + 13.0 + nh, C_BRAND_SOFT, 1.2);
                        self.draw_layout(dl, sr.x + 16.0, sr.y + 17.0 + nh, C_TEXT_HEAD);
                    }
                }
                CachedOutputItem::MathBlock { box_r, layout } => {
                    let sr = shift(*box_r);
                    if sr.bottom() >= vp.y - 20.0 && sr.y <= vp.bottom() + 20.0 {
                        self.fill_round(sr, 8.0, rgba(15, 23, 42, 130));
                        self.stroke_round(sr, 8.0, rgba(56, 189, 248, 65), 1.0);
                        self.draw_layout(layout, sr.x + 12.0, sr.y + 9.0, C_TEXT_HEAD);
                    }
                }
                CachedOutputItem::BlockQuoteOverlay { rect } => {
                    let sr = shift(*rect);
                    if sr.bottom() >= vp.y - 20.0 && sr.y <= vp.bottom() + 20.0 {
                        self.fill_rect(RectF::new(sr.x, sr.y, 3.0, sr.h), rgba(56, 189, 248, 175));
                        self.fill_rect(RectF::new(sr.x + 3.0, sr.y, (sr.w - 3.0).max(0.0), sr.h), rgba(56, 189, 248, 14));
                    }
                }
                CachedOutputItem::CodeBlock {
                    box_r,
                    idx,
                    lang_lower,
                    layout,
                } => {
                    let sr = shift(*box_r);
                    if sr.bottom() >= vp.y - 20.0 && sr.y <= vp.bottom() + 20.0 {
                        let hdr_h = 26.0;
                        let pad = 10.0;
                        self.fill_round(sr, 8.0, C_CODE_BG);
                        self.fill_rect(RectF::new(sr.x + 1.0, sr.y + 1.0, sr.w - 2.0, hdr_h), C_CODE_HDR);
                        self.draw_line(sr.x, sr.y + hdr_h, sr.right(), sr.y + hdr_h, C_BORDER_HAIRLINE, 1.0);
                        self.stroke_round(sr, 8.0, C_BORDER_SUBTLE, 1.0);

                        self.draw_text_simple(
                            lang_lower,
                            FmtId::Mono10,
                            RectF::new(sr.x + 10.0, sr.y, sr.w - 76.0, hdr_h),
                            C_TEXT_MUTED,
                            false,
                            true,
                            true,
                        );

                        let fb = ui
                            .code_copy_feedback
                            .get(idx)
                            .filter(|(_, t)| t.elapsed().as_secs_f32() < FEEDBACK_SECS)
                            .map(|(ok, _)| *ok);
                        let copy_lbl = match fb {
                            Some(true) => "Copied",
                            Some(false) => "Failed",
                            None => "Copy",
                        };
                        let btn_r = RectF::new(sr.right() - 56.0, sr.y + 3.0, 50.0, 20.0);
                        let hov = hover == Some(&HitId::CopyCode(*idx));
                        let (bg, bd, fg) = match fb {
                            Some(true) => (rgba(16, 185, 129, 44), rgba(52, 211, 153, 180), C_STEALTH_SOFT),
                            Some(false) => (rgba(244, 63, 94, 44), rgba(251, 113, 133, 180), C_DANGER_SOFT),
                            None => (
                                if hov { rgba(30, 41, 59, 250) } else { rgba(15, 23, 42, 224) },
                                if hov { C_BORDER_CONTROL } else { rgba(148, 163, 184, 96) },
                                if hov { C_WHITE } else { C_TEXT_BODY },
                            ),
                        };
                        self.fill_round(btn_r, 5.0, bg);
                        self.stroke_round(btn_r, 5.0, bd, 1.0);
                        self.draw_text_simple(copy_lbl, FmtId::Ui10, btn_r, fg, true, true, false);
                        hits.push(HitRegion {
                            rect: btn_r,
                            id: HitId::CopyCode(*idx),
                        });

                        self.draw_layout(layout, sr.x + pad, sr.y + hdr_h + pad, C_TEXT_BODY);
                    }
                }
                CachedOutputItem::Table {
                    box_r,
                    ncols,
                    col_w,
                    h_row_h,
                    headers,
                    rows,
                } => {
                    let sr = shift(*box_r);
                    if sr.bottom() >= vp.y - 20.0 && sr.y <= vp.bottom() + 20.0 {
                        let cell_px = 7.0;
                        let cell_py = 5.0;
                        if sr.y + h_row_h >= vp.y - 20.0 && sr.y <= vp.bottom() + 20.0 {
                            self.fill_rect(RectF::new(sr.x, sr.y, sr.w, *h_row_h), rgba(30, 41, 59, 210));
                            for (c, lay) in headers.iter().enumerate() {
                                self.draw_layout(lay, sr.x + c as f32 * col_w + cell_px, sr.y + cell_py, C_TEXT_HEAD);
                            }
                        }
                        for (ri, (rel_row_y, row_h, r_layouts)) in rows.iter().enumerate() {
                            let ry = origin_y + rel_row_y;
                            if ry + row_h >= vp.y - 20.0 && ry <= vp.bottom() + 20.0 {
                                if ri % 2 == 1 {
                                    self.fill_rect(RectF::new(sr.x, ry, sr.w, *row_h), rgba(255, 255, 255, 9));
                                }
                                self.draw_line(sr.x, ry, sr.x + sr.w, ry, rgba(148, 163, 184, 46), 1.0);
                                for (c, lay) in r_layouts.iter().enumerate() {
                                    self.draw_layout(lay, sr.x + c as f32 * col_w + cell_px, ry + cell_py, C_TEXT_BODY);
                                }
                            }
                        }
                        for c in 1..*ncols {
                            let lx = sr.x + c as f32 * col_w;
                            self.draw_line(lx, sr.y, lx, sr.bottom(), rgba(148, 163, 184, 36), 1.0);
                        }
                        self.stroke_round(sr, 6.0, C_BORDER_SUBTLE, 1.0);
                    }
                }
            }
        }
        self.output_cache = Some(cache);
    }

    fn build_rich_layout(
        &mut self,
        runs: &[InlineRun],
        base_fmt: FmtId,
        max_w: f32,
    ) -> (IDWriteTextLayout, f32, Vec<(u32, u32, String)>) {
        let mut full = String::new();
        struct StyledRange {
            start_u16: u32,
            len_u16: u32,
            bold: bool,
            italic: bool,
            strike: bool,
            code: bool,
            math: bool,
            link: Option<String>,
        }
        let mut styled = Vec::with_capacity(runs.len());
        let mut cur_u16 = 0u32;
        for r in runs {
            let len_u16 = r.text.encode_utf16().count() as u32;
            if len_u16 == 0 {
                continue;
            }
            full.push_str(&r.text);
            styled.push(StyledRange {
                start_u16: cur_u16,
                len_u16,
                bold: r.bold,
                italic: r.italic,
                strike: r.strike,
                code: r.code,
                math: r.math,
                link: r.link.clone(),
            });
            cur_u16 += len_u16;
        }
        let layout = self.layout_text(&full, base_fmt, max_w, 16000.0, true);
        let mut link_ranges = Vec::new();

        for sr in styled {
            let range = DWRITE_TEXT_RANGE {
                startPosition: sr.start_u16,
                length: sr.len_u16,
            };
            unsafe {
                if sr.bold {
                    let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range);
                    if sr.link.is_none() && !sr.code {
                        let b = get_brush(&self.rt, &mut self.brushes, C_TEXT_HEAD);
                        if let Ok(unk) = b.cast::<IUnknown>() {
                            let _ = layout.SetDrawingEffect(&unk, range);
                        }
                    }
                }
                if sr.italic || sr.math {
                    let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                }
                if sr.strike {
                    let _ = layout.SetStrikethrough(true, range);
                    let b = get_brush(&self.rt, &mut self.brushes, C_TEXT_MUTED);
                    if let Ok(unk) = b.cast::<IUnknown>() {
                        let _ = layout.SetDrawingEffect(&unk, range);
                    }
                }
                if sr.code {
                    let _ = layout.SetFontFamilyName(w!("Consolas"), range);
                    let _ = layout.SetFontSize(12.2, range);
                    let b = get_brush(&self.rt, &mut self.brushes, C_BRAND_SOFT);
                    if let Ok(unk) = b.cast::<IUnknown>() {
                        let _ = layout.SetDrawingEffect(&unk, range);
                    }
                }
                if sr.math {
                    let _ = layout.SetFontFamilyName(w!("Cambria Math"), range);
                    let _ = layout.SetFontSize(14.5, range);
                }
                if let Some(url) = sr.link {
                    let _ = layout.SetUnderline(true, range);
                    let b = get_brush(&self.rt, &mut self.brushes, C_BRAND_SOFT);
                    if let Ok(unk) = b.cast::<IUnknown>() {
                        let _ = layout.SetDrawingEffect(&unk, range);
                    }
                    link_ranges.push((sr.start_u16, sr.start_u16 + sr.len_u16, url));
                }
            }
        }
        let (_, h) = Self::measure_layout(&layout);
        (layout, h, link_ranges)
    }

    fn build_output_block(
        &mut self,
        x: f32,
        mut y: f32,
        w: f32,
        block: &Block,
        out: &mut Vec<CachedOutputItem>,
    ) -> f32 {
        match block {
            Block::Heading { level, runs } => {
                let fmt = match level {
                    1 => FmtId::H1,
                    2 => FmtId::H2,
                    _ => FmtId::H3,
                };
                y += if *level <= 2 { 6.0 } else { 4.0 };
                let (lay, lh, lr) = self.build_rich_layout(runs, fmt, w);
                out.push(CachedOutputItem::RichText {
                    rel_x: x,
                    rel_y: y,
                    w,
                    h: lh,
                    color: C_TEXT_HEAD,
                    layout: lay,
                    links: lr,
                });
                y += lh + if *level == 1 { 6.0 } else { 5.0 };
                if *level == 1 {
                    out.push(CachedOutputItem::Line {
                        x0: x,
                        y0: y - 3.0,
                        x1: x + w,
                        y1: y - 3.0,
                        color: C_BORDER_HAIRLINE,
                        width: 1.0,
                    });
                    y += 4.0;
                }
                y + 4.0
            }
            Block::Paragraph { runs } => {
                let (lay, lh, lr) = self.build_rich_layout(runs, FmtId::Ui14, w);
                out.push(CachedOutputItem::RichText {
                    rel_x: x,
                    rel_y: y,
                    w,
                    h: lh,
                    color: C_TEXT_BODY,
                    layout: lay,
                    links: lr,
                });
                y + lh + 8.0
            }
            Block::ThematicBreak => {
                y += 4.0;
                out.push(CachedOutputItem::Line {
                    x0: x,
                    y0: y,
                    x1: x + w,
                    y1: y,
                    color: C_BORDER_SUBTLE,
                    width: 1.0,
                });
                y + 12.0
            }
            Block::DisplayMath { raw, pretty } => {
                let box_y = y + 2.0;
                let frac = markdown::split_simple_fraction(raw);
                if let Some((num, den)) = frac {
                    let nl = self.layout_text(&num, FmtId::Math15, w - 32.0, 200.0, true);
                    let dl = self.layout_text(&den, FmtId::Math15, w - 32.0, 200.0, true);
                    let (nw, nh) = Self::measure_layout(&nl);
                    let (dw, dh) = Self::measure_layout(&dl);
                    let line_w = nw.max(dw).min(w - 32.0) + 12.0;
                    let bh = nh + dh + 26.0;
                    unsafe {
                        let _ = nl.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                        let _ = dl.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    }
                    out.push(CachedOutputItem::MathFraction {
                        box_r: RectF::new(x, box_y, w, bh),
                        nl,
                        dl,
                        nh,
                        line_w,
                    });
                    box_y + bh + 10.0
                } else {
                    let lay = self.layout_text(pretty, FmtId::Math15, w - 24.0, 400.0, true);
                    unsafe {
                        let _ = lay.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                    }
                    let (_, th) = Self::measure_layout(&lay);
                    let bh = th + 18.0;
                    out.push(CachedOutputItem::MathBlock {
                        box_r: RectF::new(x, box_y, w, bh),
                        layout: lay,
                    });
                    box_y + bh + 10.0
                }
            }
            Block::BlockQuote { blocks } => {
                let start = y + 2.0;
                let mut child_y = start + 6.0;
                for b in blocks {
                    child_y = self.build_output_block(x + 14.0, child_y, (w - 20.0).max(40.0), b, out);
                }
                let iy = (child_y - 4.0).max(start + 24.0);
                out.push(CachedOutputItem::BlockQuoteOverlay {
                    rect: RectF::new(x, start, w, iy - start),
                });
                iy + 8.0
            }
            Block::List {
                ordered,
                start,
                items,
            } => {
                for (i, item) in items.iter().enumerate() {
                    let marker = match item.checked {
                        Some(true) => "☑".to_string(),
                        Some(false) => "☐".to_string(),
                        None if *ordered => format!("{}.", start + i as u64),
                        None => "•".to_string(),
                    };
                    let marker_col = if item.checked == Some(true) {
                        C_BRAND
                    } else {
                        C_TEXT_MUTED
                    };
                    let indent = if *ordered { 22.0 } else { 18.0 };
                    out.push(CachedOutputItem::SimpleText {
                        text: marker,
                        fmt: FmtId::Ui13Semi,
                        rect: RectF::new(x, y, indent, 20.0),
                        color: marker_col,
                    });
                    let mut iy = y;
                    for b in &item.blocks {
                        iy = self.build_output_block(x + indent, iy, (w - indent).max(40.0), b, out);
                    }
                    y = (iy - 4.0).max(y + 18.0);
                }
                y + 6.0
            }
            Block::CodeBlock {
                idx,
                lang,
                raw: _,
                lines,
            } => self.build_code_block(x, y, w, *idx, lang, lines, out),
            Block::Table {
                alignments,
                headers,
                rows,
            } => self.build_table(x, y, w, alignments, headers, rows, out),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_code_block(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        idx: usize,
        lang: &str,
        lines: &[Vec<CodeSpan>],
        out: &mut Vec<CachedOutputItem>,
    ) -> f32 {
        let hdr_h = 26.0;
        let pad = 10.0;
        let mut full_code = String::new();
        struct ColorRun {
            start_u16: u32,
            len_u16: u32,
            color: u32,
            bold: bool,
            italic: bool,
        }
        let mut color_runs = Vec::new();
        let mut cur_u16 = 0u32;
        for (li, line_spans) in lines.iter().enumerate() {
            if li > 0 {
                full_code.push('\n');
                cur_u16 += 1;
            }
            for sp in line_spans {
                let len_u16 = sp.text.encode_utf16().count() as u32;
                if len_u16 == 0 {
                    continue;
                }
                full_code.push_str(&sp.text);
                color_runs.push(ColorRun {
                    start_u16: cur_u16,
                    len_u16,
                    color: pack_rgba_f(sp.color),
                    bold: sp.bold,
                    italic: sp.italic,
                });
                cur_u16 += len_u16;
            }
        }

        let lay = self.layout_text(&full_code, FmtId::Mono12, (w - pad * 2.0).max(40.0), 32000.0, true);
        let (_, code_h) = Self::measure_layout(&lay);
        let block_h = hdr_h + pad * 2.0 + code_h.max(16.0);
        let box_r = RectF::new(x, y + 2.0, w, block_h);

        for cr in color_runs {
            let range = DWRITE_TEXT_RANGE {
                startPosition: cr.start_u16,
                length: cr.len_u16,
            };
            let b = get_brush(&self.rt, &mut self.brushes, cr.color);
            unsafe {
                if let Ok(unk) = b.cast::<IUnknown>() {
                    let _ = lay.SetDrawingEffect(&unk, range);
                }
                if cr.bold {
                    let _ = lay.SetFontWeight(DWRITE_FONT_WEIGHT_BOLD, range);
                }
                if cr.italic {
                    let _ = lay.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                }
            }
        }

        let lang_lower = if lang.is_empty() {
            "text".to_string()
        } else {
            lang.to_ascii_lowercase()
        };
        out.push(CachedOutputItem::CodeBlock {
            box_r,
            idx,
            lang_lower,
            layout: lay,
        });
        box_r.bottom() + 10.0
    }

    #[allow(clippy::too_many_arguments)]
    fn build_table(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        alignments: &[TableAlign],
        headers: &[Vec<InlineRun>],
        rows: &[Vec<Vec<InlineRun>>],
        out: &mut Vec<CachedOutputItem>,
    ) -> f32 {
        let ncols = headers
            .len()
            .max(rows.iter().map(|r| r.len()).max().unwrap_or(0))
            .max(1);
        let col_w = w / ncols as f32;
        let cell_px = 7.0;
        let cell_py = 5.0;

        let mut cy = y + 2.0;
        let top = cy;

        let mut h_layouts = Vec::with_capacity(ncols);
        let mut h_max = 18.0f32;
        for c in 0..ncols {
            let runs = headers.get(c).map(Vec::as_slice).unwrap_or(&[]);
            let (lay, lh, _) = self.build_rich_layout(runs, FmtId::Ui12Semi, (col_w - cell_px * 2.0).max(20.0));
            let align = alignments.get(c).copied().unwrap_or(TableAlign::Left);
            unsafe {
                let _ = lay.SetTextAlignment(match align {
                    TableAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                    TableAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    _ => DWRITE_TEXT_ALIGNMENT_LEADING,
                });
            }
            h_max = h_max.max(lh);
            h_layouts.push(lay);
        }
        let h_row_h = h_max + cell_py * 2.0;
        cy += h_row_h;

        let mut cached_rows = Vec::with_capacity(rows.len());
        for row in rows {
            let mut r_layouts = Vec::with_capacity(ncols);
            let mut r_max = 16.0f32;
            for c in 0..ncols {
                let runs = row.get(c).map(Vec::as_slice).unwrap_or(&[]);
                let (lay, lh, _) = self.build_rich_layout(runs, FmtId::Ui12, (col_w - cell_px * 2.0).max(20.0));
                let align = alignments.get(c).copied().unwrap_or(TableAlign::Left);
                unsafe {
                    let _ = lay.SetTextAlignment(match align {
                        TableAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                        TableAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                        _ => DWRITE_TEXT_ALIGNMENT_LEADING,
                    });
                }
                r_max = r_max.max(lh);
                r_layouts.push(lay);
            }
            let row_h = r_max + cell_py * 2.0;
            cached_rows.push((cy, row_h, r_layouts));
            cy += row_h;
        }

        out.push(CachedOutputItem::Table {
            box_r: RectF::new(x, top, w, cy - top),
            ncols,
            col_w,
            h_row_h,
            headers: h_layouts,
            rows: cached_rows,
        });
        cy + 10.0
    }

    // --- Settings view ---

    const SETTINGS_BAR_H: f32 = 48.0;

    fn measure_settings_height(
        &mut self,
        inner_w: f32,
        form: &SettingsFormState,
    ) -> (f32, Option<IDWriteTextLayout>) {
        let url_err = form.provider == "custom" && form.base_url.text.trim().is_empty();
        let model_err = form.provider == "custom" && form.model.text.trim().is_empty();
        let card1_h = 30.0
            + 52.0
            + 68.0
            + (52.0 + if url_err { 16.0 } else { 0.0 })
            + (54.0 + if model_err { 16.0 } else { 0.0 })
            + (52.0 + if form.effort_hint.is_empty() { 0.0 } else { 18.0 })
            + 10.0;
        let card2_h = 30.0 + 92.0 + 50.0 + 10.0;
        let hk_hdr_h = 36.0;
        let hk_rows = settings::HOTKEY_SPECS.len().div_ceil(2) as f32;
        let hk_body_h = if form.hotkeys_open { 28.0 + hk_rows * 48.0 + 8.0 } else { 0.0 };
        let card3_h = hk_hdr_h + hk_body_h;

        let mut h = 22.0 + 26.0 + card1_h + 10.0 + card2_h + 10.0 + card3_h + 10.0;
        let err_lay = form.status_error.as_deref().map(|err| {
            let lay = self.layout_text(err, FmtId::Ui11, inner_w - 20.0, 200.0, true);
            let (_, eh) = Self::measure_layout(&lay);
            h += eh + 14.0 + 10.0;
            lay
        });
        (h + PAD_Y + 8.0, err_lay)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_settings_view(
        &mut self,
        vp: RectF,
        inner_w: f32,
        scroll_y: f32,
        dpi: f32,
        form: &SettingsFormState,
        err_lay: Option<&IDWriteTextLayout>,
        hover: Option<&HitId>,
        caret_visible: bool,
        hits: &mut Vec<HitRegion>,
        fields: &mut Vec<FieldHit>,
    ) -> Option<RectF> {
        let x = vp.x + PAD_X;
        let mut y = vp.y + PAD_Y - scroll_y;

        self.draw_text_simple("Settings", FmtId::Ui15Semi, RectF::new(x, y, inner_w, 22.0), C_TEXT_HEAD, false, true, false);
        y += 22.0;
        self.draw_text_simple("Portable config · keys stored in Credential Manager", FmtId::Ui11, RectF::new(x, y, inner_w, 16.0), C_TEXT_MUTED, false, true, false);
        y += 26.0;

        // Card 1: Provider & Model
        let spec = settings::provider_spec(&form.provider);
        let url_err = form.provider == "custom" && form.base_url.text.trim().is_empty();
        let model_err = form.provider == "custom" && form.model.text.trim().is_empty();
        let card1_h = 30.0
            + 52.0 // provider
            + 68.0 // api key + hint
            + (52.0 + if url_err { 16.0 } else { 0.0 }) // base url
            + (54.0 + if model_err { 16.0 } else { 0.0 }) // model
            + (52.0 + if form.effort_hint.is_empty() { 0.0 } else { 18.0 }) // effort
            + 10.0;
        let card1 = RectF::new(x, y, inner_w, card1_h);
        self.fill_round(card1, 10.0, C_SURFACE_CARD);
        self.stroke_round(card1, 10.0, C_BORDER_SUBTLE, 1.0);
        let fx = x + 12.0;
        let fw = inner_w - 24.0;
        y += 10.0;
        self.draw_text_simple("PROVIDER & MODEL", FmtId::Ui10, RectF::new(fx, y, fw, 14.0), C_BRAND_SOFT, false, true, false);
        y += 20.0;

        // Provider dropdown
        self.draw_text_simple("Provider", FmtId::Ui11Semi, RectF::new(fx, y, fw, 16.0), C_TEXT_BODY, false, true, false);
        y += 18.0;
        let prov_r = RectF::new(fx, y, fw, 28.0);
        self.draw_dropdown_box(prov_r, spec.option_label, form.open_dropdown == Some(DropdownKind::Provider), hover == Some(&HitId::ProviderDropdown));
        hits.push(HitRegion { rect: prov_r, id: HitId::ProviderDropdown });
        y += 34.0;

        // API Key
        self.draw_text_simple(spec.key_label, FmtId::Ui11Semi, RectF::new(fx, y, fw, 16.0), C_TEXT_BODY, false, true, false);
        y += 18.0;
        let key_w = fw - 38.0;
        let key_r = RectF::new(fx, y, key_w, 28.0);
        if let Some(fh) = self.draw_text_input(key_r, dpi, &form.api_key, spec.key_placeholder, FocusTarget::ApiKey, form.focused == Some(FocusTarget::ApiKey), caret_visible, false) {
            fields.push(fh);
        }
        hits.push(HitRegion { rect: key_r, id: HitId::ApiKeyInput });
        let eye_r = RectF::new(fx + key_w + 6.0, y, 32.0, 28.0);
        self.draw_secondary_btn(eye_r, if form.api_key.masked { "Show" } else { "Hide" }, hover == Some(&HitId::ToggleKeyMask));
        hits.push(HitRegion { rect: eye_r, id: HitId::ToggleKeyMask });
        y += 31.0;
        let key_hint = if form.key_read_error.is_some() {
            "Could not read saved key — leave blank to keep existing key."
        } else {
            "Stored only in Windows Credential Manager for this provider."
        };
        self.draw_text_simple(key_hint, FmtId::Ui10, RectF::new(fx, y, fw, 16.0), if form.key_read_error.is_some() { C_WARN_SOFT } else { C_TEXT_MUTED }, false, true, true);
        y += 20.0;

        // Base URL
        self.draw_text_simple("Base URL *", FmtId::Ui11Semi, RectF::new(fx, y, fw, 16.0), C_TEXT_BODY, false, true, false);
        y += 18.0;
        let url_r = RectF::new(fx, y, fw, 28.0);
        if let Some(fh) = self.draw_text_input(url_r, dpi, &form.base_url, "https://...", FocusTarget::BaseUrl, form.focused == Some(FocusTarget::BaseUrl), caret_visible, url_err) {
            fields.push(fh);
        }
        hits.push(HitRegion { rect: url_r, id: HitId::BaseUrlInput });
        y += 32.0;
        if url_err {
            self.draw_text_simple("Enter a valid http:// or https:// URL.", FmtId::Ui10, RectF::new(fx, y - 2.0, fw, 15.0), C_DANGER_SOFT, false, true, false);
            y += 16.0;
        }

        // Model + Sync button
        let model_lbl = if form.synced_models.is_empty() {
            "Model *".to_string()
        } else {
            format!("Model * ({})", form.synced_models.len())
        };
        self.draw_text_simple(&model_lbl, FmtId::Ui11Semi, RectF::new(fx, y, fw - 86.0, 16.0), C_TEXT_BODY, false, true, false);
        let sync_r = RectF::new(fx + fw - 84.0, y - 1.0, 84.0, 18.0);
        let sync_lbl = if form.syncing_models { "Syncing…" } else { "Sync models" };
        self.draw_text_simple(sync_lbl, FmtId::Ui11Semi, sync_r, if hover == Some(&HitId::SyncModels) { C_BRAND_SOFT } else { C_BRAND }, false, true, false);
        hits.push(HitRegion { rect: sync_r, id: HitId::SyncModels });
        y += 18.0;
        let has_models = !form.synced_models.is_empty();
        let model_w = if has_models { fw - 28.0 } else { fw };
        let model_r = RectF::new(fx, y, model_w, 28.0);
        if let Some(fh) = self.draw_text_input(model_r, dpi, &form.model, "model-id", FocusTarget::Model, form.focused == Some(FocusTarget::Model), caret_visible, model_err) {
            fields.push(fh);
        }
        hits.push(HitRegion { rect: model_r, id: HitId::ModelInput });
        if has_models {
            let dd_btn = RectF::new(fx + model_w + 4.0, y, 24.0, 28.0);
            let dd_open = form.open_dropdown == Some(DropdownKind::SyncedModels);
            if dd_open {
                self.fill_round(dd_btn, 6.0, rgba(56, 189, 248, 36));
                self.stroke_round(dd_btn, 6.0, C_BRAND, 1.4);
                self.draw_text_simple("▴", FmtId::Ui11Semi, dd_btn, C_BRAND_SOFT, true, true, false);
            } else {
                self.draw_secondary_btn(dd_btn, "▾", hover == Some(&HitId::ModelsDropdownBtn));
            }
            hits.push(HitRegion { rect: dd_btn, id: HitId::ModelsDropdownBtn });
        }
        y += 32.0;
        if model_err {
            self.draw_text_simple("Model ID is required.", FmtId::Ui10, RectF::new(fx, y - 2.0, fw, 15.0), C_DANGER_SOFT, false, true, false);
            y += 16.0;
        }

        // Reasoning Effort dropdown
        self.draw_text_simple("Reasoning Effort", FmtId::Ui11Semi, RectF::new(fx, y, fw, 16.0), C_TEXT_BODY, false, true, false);
        y += 18.0;
        let eff_label = form
            .effort_options
            .iter()
            .find(|o| o.value == form.selected_effort)
            .map(|o| o.label.as_str())
            .unwrap_or("Default (server/model default)");
        let eff_r = RectF::new(fx, y, fw, 28.0);
        self.draw_dropdown_box(eff_r, eff_label, form.open_dropdown == Some(DropdownKind::Effort), hover == Some(&HitId::EffortDropdown));
        hits.push(HitRegion { rect: eff_r, id: HitId::EffortDropdown });
        y += 32.0;
        if !form.effort_hint.is_empty() {
            self.draw_text_simple(&form.effort_hint, FmtId::Ui10, RectF::new(fx, y - 2.0, fw, 16.0), C_TEXT_MUTED, false, true, true);
        }
        y = card1.bottom() + 10.0;

        // Card 2: Behavior & Appearance
        let card2_h = 30.0 + 92.0 + 50.0 + 10.0;
        let card2 = RectF::new(x, y, inner_w, card2_h);
        self.fill_round(card2, 10.0, C_SURFACE_CARD);
        self.stroke_round(card2, 10.0, C_BORDER_SUBTLE, 1.0);
        y += 10.0;
        self.draw_text_simple("BEHAVIOR & APPEARANCE", FmtId::Ui10, RectF::new(fx, y, fw, 14.0), C_BRAND_SOFT, false, true, false);
        y += 20.0;

        self.draw_text_simple("System Prompt", FmtId::Ui11Semi, RectF::new(fx, y, fw, 16.0), C_TEXT_BODY, false, true, false);
        y += 18.0;
        let sp_r = RectF::new(fx, y, fw, 68.0);
        if let Some(fh) = self.draw_text_input(sp_r, dpi, &form.system_prompt, "System instructions...", FocusTarget::SystemPrompt, form.focused == Some(FocusTarget::SystemPrompt), caret_visible, false) {
            fields.push(fh);
        }
        hits.push(HitRegion { rect: sp_r, id: HitId::SystemPromptInput });
        y += 76.0;

        // Opacity slider
        self.draw_text_simple("Window Opacity", FmtId::Ui11Semi, RectF::new(fx, y, fw - 54.0, 18.0), C_TEXT_BODY, false, true, false);
        let pct_r = RectF::new(fx + fw - 44.0, y, 44.0, 18.0);
        self.fill_round(pct_r, 4.0, rgba(56, 189, 248, 36));
        self.stroke_round(pct_r, 4.0, rgba(56, 189, 248, 86), 1.0);
        self.draw_text_simple(&format_opacity_pct(form.opacity), FmtId::Ui11Semi, pct_r, C_BRAND_SOFT, true, true, false);
        y += 22.0;

        let track = RectF::new(fx, y + 6.0, fw, 6.0);
        let hit_slider = RectF::new(fx, y - 2.0, fw, 22.0);
        let frac = ((settings::clamp_opacity(form.opacity) - 0.40) / (0.95 - 0.40)) as f32;
        self.fill_round(track, 3.0, rgba(148, 163, 184, 96));
        self.fill_round(RectF::new(track.x, track.y, (track.w * frac).max(3.0), track.h), 3.0, C_BRAND);
        let tx = track.x + track.w * frac;
        self.draw_circle_fill(tx, track.y + 3.0, 7.5, C_TEXT_HEAD);
        self.draw_circle_stroke(tx, track.y + 3.0, 7.5, C_BRAND, 2.0);
        hits.push(HitRegion { rect: hit_slider, id: HitId::OpacitySlider });
        let slider_out = Some(track);
        y = card2.bottom() + 10.0;

        // Card 3: Collapsible Global Hotkeys
        let hk_hdr_h = 36.0;
        let hk_rows = settings::HOTKEY_SPECS.len().div_ceil(2) as f32;
        let hk_body_h = if form.hotkeys_open { 28.0 + hk_rows * 48.0 + 8.0 } else { 0.0 };
        let card3 = RectF::new(x, y, inner_w, hk_hdr_h + hk_body_h);
        self.fill_round(card3, 10.0, C_SURFACE_CARD);
        self.stroke_round(card3, 10.0, C_BORDER_SUBTLE, 1.0);
        let hdr_r = RectF::new(x, y, inner_w, hk_hdr_h);
        if hover == Some(&HitId::HotkeysToggle) {
            self.fill_round(hdr_r, 10.0, rgba(255, 255, 255, 10));
        }
        let chev = if form.hotkeys_open { "▾" } else { "▸" };
        self.draw_text_simple(&format!("{chev}  Global Hotkeys"), FmtId::Ui12Semi, RectF::new(x + 12.0, y, 160.0, hk_hdr_h), C_TEXT_PRIMARY, false, true, false);
        let hk_count_lbl = format!("{} shortcuts", settings::HOTKEY_SPECS.len());
        self.draw_text_simple(&hk_count_lbl, FmtId::Ui11, RectF::new(x + inner_w - 86.0, y, 74.0, hk_hdr_h), C_TEXT_MUTED, false, true, false);
        hits.push(HitRegion { rect: hdr_r, id: HitId::HotkeysToggle });

        if form.hotkeys_open {
            let mut hy = y + hk_hdr_h;
            self.draw_line(x, hy, x + inner_w, hy, C_BORDER_HAIRLINE, 1.0);
            hy += 6.0;
            self.draw_text_simple("Click a box and press keys · Backspace clears", FmtId::Ui10, RectF::new(fx, hy, fw - 90.0, 16.0), C_TEXT_MUTED, false, true, true);
            let rst_r = RectF::new(fx + fw - 88.0, hy, 88.0, 16.0);
            self.draw_text_simple("Reset defaults", FmtId::Ui10, rst_r, if hover == Some(&HitId::ResetHotkeys) { C_BRAND_SOFT } else { C_BRAND }, false, true, false);
            hits.push(HitRegion { rect: rst_r, id: HitId::ResetHotkeys });
            hy += 22.0;

            let col_gap = 8.0;
            let cw = (fw - col_gap) * 0.5;
            for (i, spec) in settings::HOTKEY_SPECS.iter().enumerate() {
                let col = (i % 2) as f32;
                let row = (i / 2) as f32;
                let bx = fx + col * (cw + col_gap);
                let by = hy + row * 48.0;
                self.draw_text_simple(spec.label, FmtId::Ui10, RectF::new(bx, by, cw, 15.0), C_TEXT_MUTED, false, true, true);
                let box_r = RectF::new(bx, by + 16.0, cw, 26.0);
                let focused = form.focused == Some(FocusTarget::Hotkey(i));
                self.fill_round(box_r, 5.0, C_SURFACE_CONTROL);
                self.stroke_round(box_r, 5.0, if focused { C_BRAND } else { C_BORDER_CONTROL }, if focused { 1.5 } else { 1.0 });
                let val = get_hotkey_field(&form.hotkeys, spec.key);
                let shown = if focused && val.is_empty() {
                    "Press a shortcut…"
                } else if val.is_empty() {
                    "Unset"
                } else {
                    val
                };
                self.draw_text_simple(
                    shown,
                    FmtId::Mono11,
                    RectF::new(box_r.x + 8.0, box_r.y, box_r.w - 14.0, box_r.h),
                    if val.is_empty() { C_TEXT_PLACEHOLDER } else { C_TEXT_PRIMARY },
                    false,
                    true,
                    true,
                );
                hits.push(HitRegion { rect: box_r, id: HitId::HotkeyInput(i) });
            }
        }
        y = card3.bottom() + 10.0;

        if let Some(lay) = err_lay {
            let (_, eh) = Self::measure_layout(lay);
            let er = RectF::new(x, y, inner_w, eh + 14.0);
            self.fill_round(er, 7.0, rgba(76, 5, 25, 160));
            self.stroke_round(er, 7.0, rgba(251, 113, 133, 115), 1.0);
            self.draw_layout(lay, er.x + 10.0, er.y + 7.0, C_DANGER_SOFT);
        }

        slider_out
    }

    fn draw_settings_actions_bar(&mut self, vp: RectF, hover: Option<&HitId>, hits: &mut Vec<HitRegion>) {
        let bar = RectF::new(1.0, vp.bottom() - Self::SETTINGS_BAR_H, vp.w - 2.0, Self::SETTINGS_BAR_H);
        self.fill_rect(bar, rgba(11, 15, 24, 245));
        self.draw_line(bar.x, bar.y, bar.right(), bar.y, C_BORDER_HAIRLINE, 1.0);
        let save_r = RectF::new(bar.right() - 114.0, bar.y + 10.0, 100.0, 28.0);
        let cancel_r = RectF::new(save_r.x - 76.0, bar.y + 10.0, 68.0, 28.0);
        self.draw_secondary_btn(cancel_r, "Cancel", hover == Some(&HitId::CancelSettings));
        self.draw_primary_btn(save_r, "Save changes", hover == Some(&HitId::SaveSettings));
        hits.push(HitRegion { rect: cancel_r, id: HitId::CancelSettings });
        hits.push(HitRegion { rect: save_r, id: HitId::SaveSettings });
    }

    fn draw_dropdown_box(&mut self, r: RectF, label: &str, open: bool, hovered: bool) {
        self.fill_round(r, 6.0, C_SURFACE_CONTROL);
        self.stroke_round(
            r,
            6.0,
            if open {
                C_BRAND
            } else if hovered {
                rgba(203, 213, 225, 185)
            } else {
                C_BORDER_CONTROL
            },
            if open { 1.4 } else { 1.0 },
        );
        self.draw_text_simple(label, FmtId::Ui12, RectF::new(r.x + 9.0, r.y, r.w - 30.0, r.h), C_TEXT_PRIMARY, false, true, true);
        self.draw_text_simple(if open { "▴" } else { "▾" }, FmtId::Ui11, RectF::new(r.right() - 22.0, r.y, 18.0, r.h), C_TEXT_MUTED, true, true, false);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_input(
        &mut self,
        r: RectF,
        dpi: f32,
        field: &TextFieldState,
        placeholder: &str,
        target: FocusTarget,
        focused: bool,
        caret_visible: bool,
        invalid: bool,
    ) -> Option<FieldHit> {
        self.fill_round(r, 6.0, C_SURFACE_CONTROL);
        let bd = if invalid {
            C_DANGER
        } else if focused {
            C_BRAND
        } else {
            C_BORDER_CONTROL
        };
        self.stroke_round(r, 6.0, bd, if focused { 1.4 } else { 1.0 });

        let pad_x = 8.0;
        let pad_y = if field.multiline { 6.0 } else { 0.0 };
        let inner = RectF::new(r.x + pad_x, r.y + pad_y, (r.w - pad_x * 2.0).max(8.0), (r.h - pad_y * 2.0).max(12.0));
        let display = field.display_text();
        let fmt = if field.multiline {
            FmtId::Ui11
        } else {
            FmtId::Ui12
        };
        let iw_bits = inner.w.to_bits();
        let dpi_bits = dpi.to_bits();
        // Never cache plaintext API keys inside Renderer.
        let can_cache = target != FocusTarget::ApiKey || field.masked;
        let slot = field_slot(target);
        let layout = if can_cache {
            if let Some(i) = slot {
                let hit = self.field_cache[i].as_ref().is_some_and(|c| {
                    c.inner_w_bits == iw_bits
                        && c.dpi_bits == dpi_bits
                        && c.multiline == field.multiline
                        && match &c.key {
                            FieldCacheKey::Masked { char_count } => {
                                field.masked && *char_count == field.text.chars().count()
                            }
                            FieldCacheKey::Plain(s) => !field.masked && s.as_str() == display.as_ref(),
                        }
                });
                if hit {
                    self.field_cache[i].as_ref().unwrap().layout.clone()
                } else {
                    let lay = self.layout_text(&display, fmt, inner.w, if field.multiline { 2000.0 } else { inner.h }, field.multiline);
                    if !field.multiline {
                        unsafe {
                            let _ = lay.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                        }
                    }
                    let key = if field.masked {
                        FieldCacheKey::Masked {
                            char_count: field.text.chars().count(),
                        }
                    } else {
                        FieldCacheKey::Plain(display.as_ref().to_string())
                    };
                    self.field_cache[i] = Some(CachedFieldLayout {
                        key,
                        inner_w_bits: iw_bits,
                        dpi_bits,
                        multiline: field.multiline,
                        layout: lay.clone(),
                    });
                    lay
                }
            } else {
                let lay = self.layout_text(&display, fmt, inner.w, if field.multiline { 2000.0 } else { inner.h }, field.multiline);
                if !field.multiline {
                    unsafe {
                        let _ = lay.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                    }
                }
                lay
            }
        } else {
            if let Some(i) = slot {
                self.field_cache[i] = None;
            }
            let lay = self.layout_text(&display, fmt, inner.w, if field.multiline { 2000.0 } else { inner.h }, field.multiline);
            if !field.multiline {
                unsafe {
                    let _ = lay.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                }
            }
            lay
        };
        unsafe {
            self.rt.PushAxisAlignedClip(&d2d_rect(inner), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }

        if display.is_empty() && !focused {
            self.draw_text_simple(placeholder, fmt, inner, C_TEXT_PLACEHOLDER, false, !field.multiline, true);
        } else {
            // Simple horizontal follow for single-line overflow.
            let mut ox = inner.x;
            let mut oy = inner.y;
            let caret_u16 = field.display_utf16_offset(field.caret);
            let mut cx = 0.0f32;
            let mut cy = 0.0f32;
            let mut hm = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                let _ = layout.HitTestTextPosition(caret_u16, false, &mut cx, &mut cy, &mut hm);
            }
            if !field.multiline && cx > inner.w - 4.0 {
                ox -= cx - (inner.w - 4.0);
            } else if field.multiline && cy + hm.height > inner.h {
                oy -= (cy + hm.height) - inner.h;
            }

            // Selection highlight
            if focused {
                if let Some((s, e)) = field.selection_range() {
                    let su = field.display_utf16_offset(s);
                    let eu = field.display_utf16_offset(e);
                    if eu > su {
                        let mut count = 0u32;
                        unsafe {
                            let _ = layout.HitTestTextRange(su, eu - su, 0.0, 0.0, None, &mut count);
                        }
                        if count > 0 {
                            let mut buf = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                            let res = unsafe {
                                layout.HitTestTextRange(su, eu - su, 0.0, 0.0, Some(&mut buf), &mut count)
                            };
                            if res.is_ok() {
                                for m in &buf[..count as usize] {
                                    self.fill_rect(
                                        RectF::new(ox + m.left, oy + m.top, m.width, m.height),
                                        rgba(56, 189, 248, 92),
                                    );
                                }
                            }
                        }
                    }
                }
            }

            self.draw_layout(&layout, ox, oy, C_TEXT_PRIMARY);

            if focused && caret_visible {
                let ch = hm.height.max(14.0);
                self.draw_line(ox + cx, oy + cy + 1.0, ox + cx, oy + cy + ch - 1.0, C_TEXT_HEAD, 1.3);
            }

            unsafe { self.rt.PopAxisAlignedClip() };
            return Some(FieldHit {
                target,
                layout,
                origin_x: ox,
                origin_y: oy,
                rect: r,
            });
        }

        unsafe { self.rt.PopAxisAlignedClip() };
        Some(FieldHit {
            target,
            layout,
            origin_x: inner.x,
            origin_y: inner.y,
            rect: r,
        })
    }

    fn draw_popup_list<S: AsRef<str>>(
        &mut self,
        popup: RectF,
        items: &[(usize, S, bool)],
        scroll_offset: usize,
        hover: Option<&HitId>,
        make_id: impl Fn(usize) -> HitId,
    ) -> Vec<HitRegion> {
        let mut out = Vec::new();
        self.fill_round(popup, 8.0, C_SURFACE_ELEVATED);
        self.stroke_round(popup, 8.0, C_BORDER_CONTROL, 1.0);

        let row_h = 25.0;
        let fit_rows = ((popup.h - 8.0) / row_h).floor().max(1.0) as usize;
        let max_vis = MAX_DROPDOWN_VISIBLE.min(fit_rows);
        let scrollable = items.len() > max_vis;
        let start = scroll_offset.min(items.len().saturating_sub(max_vis));
        let right_pad = if scrollable { 10.0 } else { 4.0 };

        for (vis_i, (orig_idx, label, selected)) in items.iter().skip(start).take(max_vis).enumerate() {
            let rr = RectF::new(
                popup.x + 4.0,
                popup.y + 4.0 + vis_i as f32 * row_h,
                (popup.w - 4.0 - right_pad).max(16.0),
                row_h,
            );
            let id = make_id(*orig_idx);
            let hov = hover == Some(&id);
            if hov {
                self.fill_round(rr, 5.0, rgba(56, 189, 248, 48));
            } else if *selected {
                self.fill_round(rr, 5.0, rgba(56, 189, 248, 28));
            }
            self.draw_text_simple(
                label.as_ref(),
                if *selected { FmtId::Ui11Semi } else { FmtId::Ui11 },
                RectF::new(rr.x + 8.0, rr.y, (rr.w - 14.0).max(8.0), rr.h),
                if hov { C_WHITE } else if *selected { C_BRAND_SOFT } else { C_TEXT_BODY },
                false,
                true,
                true,
            );
            out.push(HitRegion { rect: rr, id });
        }

        if scrollable {
            let track = RectF::new(popup.right() - 6.0, popup.y + 6.0, 3.0, (popup.h - 12.0).max(12.0));
            self.fill_round(track, 1.5, rgba(148, 163, 184, 48));
            let ratio = max_vis as f32 / items.len() as f32;
            let thumb_h = (track.h * ratio).max(18.0).min(track.h);
            let max_scroll = items.len().saturating_sub(max_vis).max(1) as f32;
            let frac = (start as f32 / max_scroll).clamp(0.0, 1.0);
            let thumb_y = track.y + (track.h - thumb_h) * frac;
            self.fill_round(RectF::new(track.x, thumb_y, track.w, thumb_h), 1.5, rgba(148, 163, 184, 150));
        }

        out
    }

    fn draw_dropdown_popup(
        &mut self,
        vp: RectF,
        form: &SettingsFormState,
        kind: DropdownKind,
        existing_hits: &[HitRegion],
        hover: Option<&HitId>,
    ) -> Vec<HitRegion> {
        let anchor_id = match kind {
            DropdownKind::Provider => HitId::ProviderDropdown,
            DropdownKind::Effort => HitId::EffortDropdown,
            DropdownKind::SyncedModels => HitId::ModelInput,
        };
        let Some(anchor) = existing_hits.iter().rev().find(|h| h.id == anchor_id).map(|h| h.rect) else {
            return Vec::new();
        };
        let items: Vec<(usize, Cow<'_, str>, bool)> = match kind {
            DropdownKind::Provider => settings::PROVIDERS
                .iter()
                .enumerate()
                .map(|(i, p)| (i, Cow::Borrowed(p.option_label), p.id == form.provider))
                .collect(),
            DropdownKind::Effort => form
                .effort_options
                .iter()
                .enumerate()
                .map(|(i, o)| (i, Cow::Borrowed(o.label.as_str()), o.value == form.selected_effort))
                .collect(),
            DropdownKind::SyncedModels => {
                filter_model_pool(&form.synced_models, &form.model.text, form.model_filter_active)
                    .into_iter()
                    .map(|(i, m, sel)| (i, format_model_option_label(m, &form.synced_vision), sel))
                    .collect()
            }
        };
        if items.is_empty() {
            return Vec::new();
        }
        let row_h = 25.0;
        let popup_h = (items.len().min(MAX_DROPDOWN_VISIBLE) as f32) * row_h + 8.0;
        let popup_w = if kind == DropdownKind::SyncedModels {
            anchor.w + 28.0
        } else {
            anchor.w
        };
        let py = if anchor.bottom() + 4.0 + popup_h <= vp.bottom() - Self::SETTINGS_BAR_H {
            anchor.bottom() + 4.0
        } else {
            (anchor.y - popup_h - 4.0).max(vp.y + 4.0)
        };
        let popup = RectF::new(anchor.x, py, popup_w, popup_h);
        self.draw_popup_list(popup, &items, form.dropdown_scroll, hover, |orig_idx| {
            HitId::DropdownOption(kind, orig_idx)
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_header_models_popup(
        &mut self,
        w: f32,
        vp: RectF,
        settings: &Settings,
        ui: &UiState,
        pool_models: &[String],
        pool_vision: &HashMap<String, bool>,
        existing_hits: &[HitRegion],
        hover: Option<&HitId>,
    ) -> Vec<HitRegion> {
        let anchor = existing_hits.iter().rev().find(|h| h.id == HitId::ModelChip).map(|h| h.rect);
        let (anchor_x, anchor_w) = anchor.map_or((16.0, 220.0), |r| (r.x, r.w));
        let popup_w = anchor_w.max(220.0).min((w - 16.0).max(120.0));
        let px = anchor_x.min(w - popup_w - 8.0).max(8.0);
        let py = HEADER_H + 3.0;

        if pool_models.is_empty() {
            let popup = RectF::new(px, py, popup_w, 34.0);
            self.fill_round(popup, 8.0, C_SURFACE_ELEVATED);
            self.stroke_round(popup, 8.0, C_BORDER_CONTROL, 1.0);
            let msg = if ui.header_models_syncing {
                "Syncing models…"
            } else {
                "No models available — open Settings"
            };
            self.draw_text_simple(msg, FmtId::Ui11, RectF::new(popup.x + 10.0, popup.y, popup.w - 20.0, popup.h), C_TEXT_MUTED, false, true, true);
            return Vec::new();
        }

        let cur = settings.model.trim();
        let items: Vec<(usize, Cow<'_, str>, bool)> = pool_models
            .iter()
            .enumerate()
            .map(|(i, m)| (i, format_model_option_label(m, pool_vision), m == cur))
            .collect();
        let row_h = 25.0;
        let desired_h = (items.len().min(MAX_DROPDOWN_VISIBLE) as f32) * row_h + 8.0;
        let popup_h = desired_h.min((vp.h - 6.0).max(row_h + 8.0));
        let popup = RectF::new(px, py, popup_w, popup_h);
        self.draw_popup_list(popup, &items, ui.header_models_scroll, hover, HitId::HeaderModelOption)
    }

    fn draw_scrollbar(
        &mut self,
        vp: RectF,
        scroll: &ScrollState,
        hover: Option<&HitId>,
        hits: &mut Vec<HitRegion>,
    ) -> (Option<RectF>, Option<RectF>) {
        if scroll.content_h <= scroll.viewport_h + 1.0 {
            return (None, None);
        }
        let track = RectF::new(vp.right() - SCROLLBAR_W - 2.0, vp.y + 4.0, SCROLLBAR_W, (vp.h - 8.0).max(16.0));
        let ratio = (scroll.viewport_h / scroll.content_h).clamp(0.08, 1.0);
        let th = (track.h * ratio).max(24.0);
        let max_off = scroll.max_offset().max(1.0);
        let ty = track.y + (track.h - th) * (scroll.offset_y / max_off).clamp(0.0, 1.0);
        let thumb = RectF::new(track.x + 1.5, ty, track.w - 3.0, th);
        let col = if hover == Some(&HitId::ScrollThumb) || scroll.thumb_dragging.is_some() {
            rgba(148, 163, 184, 210)
        } else {
            C_SCROLLBAR_THUMB
        };
        self.fill_round(thumb, 3.0, col);
        hits.push(HitRegion { rect: track, id: HitId::ScrollTrack });
        hits.push(HitRegion { rect: thumb, id: HitId::ScrollThumb });
        (Some(track), Some(thumb))
    }

    pub fn hit_test_link(&self, dip_x: f32, dip_y: f32) -> Option<String> {
        let (ox, oy) = self.last_frame.output_origin?;
        if !self.last_frame.output_vp.contains(dip_x, dip_y) {
            return None;
        }
        let cache = self.output_cache.as_ref()?;
        for item in &cache.items {
            let CachedOutputItem::RichText {
                rel_x,
                rel_y,
                w,
                h,
                layout,
                links,
                ..
            } = item
            else {
                continue;
            };
            if links.is_empty() {
                continue;
            }
            let lx = ox + rel_x;
            let ly = oy + rel_y;
            if !RectF::new(lx, ly, *w, *h).contains(dip_x, dip_y) {
                continue;
            }
            let mut trailing = windows::core::BOOL(0);
            let mut inside = windows::core::BOOL(0);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            let ok = unsafe {
                layout.HitTestPoint(dip_x - lx, dip_y - ly, &mut trailing, &mut inside, &mut m)
            };
            if ok.is_ok() && inside.as_bool() {
                for (s, e, url) in links {
                    if m.textPosition >= *s && m.textPosition < *e {
                        return Some(url.clone());
                    }
                }
            }
        }
        None
    }

    pub fn hit_test_field_caret(&self, target: FocusTarget, dip_x: f32, dip_y: f32) -> Option<u32> {
        let fh = self.last_frame.fields.iter().find(|f| f.target == target)?;
        let mut trailing = windows::core::BOOL(0);
        let mut inside = windows::core::BOOL(0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let ok = unsafe {
            fh.layout.HitTestPoint(
                (dip_x - fh.origin_x).max(0.0),
                (dip_y - fh.origin_y).max(0.0),
                &mut trailing,
                &mut inside,
                &mut m,
            )
        };
        if ok.is_ok() {
            let pos = if trailing.as_bool() {
                m.textPosition + m.length
            } else {
                m.textPosition
            };
            Some(pos)
        } else {
            None
        }
    }
}

