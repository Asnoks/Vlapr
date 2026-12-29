use crate::config::VideoQuality;
use crate::theme::Language;
use crate::wic_image::DecodedFrame;
use std::f32::consts::PI;
use windows::core::{w, Interface, Result as WinResult, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_PIXEL_FORMAT, D2D_POINT_2F, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1ColorMatrix, D2D1CreateFactory, ID2D1Bitmap, ID2D1Bitmap1, ID2D1Device,
    ID2D1DeviceContext, ID2D1Effect, ID2D1Factory1, ID2D1Image, ID2D1Layer, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_CAP_STYLE_ROUND, D2D1_COLORMATRIX_PROP_COLOR_MATRIX, D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
    D2D1_ELLIPSE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_PARAMETERS1, D2D1_LINE_JOIN_ROUND, D2D1_PROPERTY_TYPE_UNKNOWN, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES1,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    IDXGIDevice, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_NONE,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_DISCARD,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::Foundation::Numerics::Matrix3x2;

fn mat_identity() -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0, M12: 0.0,
        M21: 0.0, M22: 1.0,
        M31: 0.0, M32: 0.0,
    }
}

fn mat_translation(tx: f32, ty: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: 1.0, M12: 0.0,
        M21: 0.0, M22: 1.0,
        M31: tx,  M32: ty,
    }
}

fn mat_scale(sx: f32, sy: f32) -> Matrix3x2 {
    Matrix3x2 {
        M11: sx,  M12: 0.0,
        M21: 0.0, M22: sy,
        M31: 0.0, M32: 0.0,
    }
}

fn mat_rotation_deg(deg: f32) -> Matrix3x2 {
    let rad = deg * PI / 180.0;
    let c = rad.cos();
    let s = rad.sin();
    Matrix3x2 {
        M11: c,  M12: s,
        M21: -s, M22: c,
        M31: 0.0, M32: 0.0,
    }
}

fn mat_mul(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl RectF {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn cx(&self) -> f32 {
        self.x + self.w * 0.5
    }

    pub fn cy(&self) -> f32 {
        self.y + self.h * 0.5
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }

    pub fn inset(&self, d: f32) -> Self {
        Self::new(
            self.x + d,
            self.y + d,
            (self.w - 2.0 * d).max(0.0),
            (self.h - 2.0 * d).max(0.0),
        )
    }

    pub fn to_d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Clone, Copy)]
pub enum TextAlign {
    Leading,
    Center,
    Trailing,
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub enum FontKind {
    Small,
    Body,
    BodyBold,
    Medium,
    Title,
    SubtitleSm,
    Subtitle,
    SubtitleLg,
    Mono,
}

pub struct Renderer {
    pub d3d_device: ID3D11Device,
    pub d3d_ctx: ID3D11DeviceContext,
    _d2d_factory: ID2D1Factory1,
    _d2d_device: ID2D1Device,
    pub dc: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    target_bmp: Option<ID2D1Bitmap1>,
    dwrite: IDWriteFactory,
    brush: ID2D1SolidColorBrush,
    round_stroke: ID2D1StrokeStyle,

    fmt_small: IDWriteTextFormat,
    fmt_body: IDWriteTextFormat,
    fmt_body_bold: IDWriteTextFormat,
    fmt_medium: IDWriteTextFormat,
    fmt_title: IDWriteTextFormat,
    fmt_subtitle_sm: IDWriteTextFormat,
    fmt_subtitle: IDWriteTextFormat,
    fmt_subtitle_lg: IDWriteTextFormat,
    fmt_mono: IDWriteTextFormat,

    video_bmp: Option<(usize, ID2D1Bitmap1)>,
    color_fx: Option<ID2D1Effect>,
    image_bmp: Option<ID2D1Bitmap>,
    cover_bmp: Option<ID2D1Bitmap>,
    banana_bmp: Option<ID2D1Bitmap>,
    wordmark_bmp: Option<ID2D1Bitmap>,
    thumb_cache: Vec<(String, ID2D1Bitmap)>,
    seek_preview_bmp: Option<(i32, ID2D1Bitmap)>,
    layer: Option<ID2D1Layer>,
    layer_depth: std::cell::Cell<usize>,

    pub width_dip: f32,
    pub height_dip: f32,
    pub dpi: f32,
    backbuf_w: u32,
    backbuf_h: u32,
    pub gpu_vram_mb: u64,
    auto_high_quality: bool,
    high_quality_video: bool,
}

impl Renderer {
    pub fn new(hwnd: HWND, dpi: f32) -> WinResult<Self> {
        unsafe {
            let feature_levels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut d3d_device: Option<ID3D11Device> = None;
            let mut d3d_ctx: Option<ID3D11DeviceContext> = None;

            // Request VIDEO_SUPPORT so Media Foundation can use true DXVA/D3D11 hardware video decoding
            // on the GPU (including GTX 560 Ti PureVideo HD) instead of falling back to CPU decoding.
            let mut hr = D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_device),
                None,
                Some(&mut d3d_ctx),
            );
            if hr.is_err() {
                hr = D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    Some(&mut d3d_ctx),
                );
            }
            if hr.is_err() {
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_WARP,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut d3d_device),
                    None,
                    Some(&mut d3d_ctx),
                )?;
            }

            let d3d_device = d3d_device.ok_or_else(windows::core::Error::from_win32)?;
            let d3d_ctx = d3d_ctx.ok_or_else(windows::core::Error::from_win32)?;

            if let Ok(mt) = d3d_device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }

            let dxgi_device: IDXGIDevice = d3d_device.cast()?;
            let d2d_factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            let adapter = dxgi_device.GetAdapter()?;
            // Auto-detect GPU tier via dedicated VRAM: >= 2 GB enables High-Quality Bicubic scaling
            // + triple-buffered Flip-Model for 120-240Hz displays; < 2 GB uses ultra-light Hardware Linear.
            let vram_mb = adapter
                .GetDesc()
                .map(|d| (d.DedicatedVideoMemory as u64) / (1024 * 1024))
                .unwrap_or(0);
            let auto_high_quality = vram_mb >= 2048;
            let factory: windows::Win32::Graphics::Dxgi::IDXGIFactory2 = adapter.GetParent()?;

            let mut cr = RECT::default();
            let _ = GetClientRect(hwnd, &mut cr);
            let pw = (cr.right - cr.left).max(1) as u32;
            let ph = (cr.bottom - cr.top).max(1) as u32;

            let mut sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: pw,
                Height: ph,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: if auto_high_quality { 3 } else { 2 },
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: 0,
            };
            let swap_chain = match factory.CreateSwapChainForHwnd(&d3d_device, hwnd, &sc_desc, None, None) {
                Ok(sc) => sc,
                Err(_) => {
                    sc_desc.BufferCount = 2;
                    sc_desc.Scaling = DXGI_SCALING_STRETCH;
                    sc_desc.SwapEffect = DXGI_SWAP_EFFECT_DISCARD;
                    factory.CreateSwapChainForHwnd(&d3d_device, hwnd, &sc_desc, None, None)?
                }
            };
            let _ = factory.MakeWindowAssociation(hwnd, windows::Win32::Graphics::Dxgi::DXGI_MWA_NO_ALT_ENTER);

            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let brush = dc.CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 2.0,
                ..Default::default()
            };
            let round_stroke: ID2D1StrokeStyle = d2d_factory.CreateStrokeStyle(&stroke_props, None)?.cast()?;
            let layer = dc.CreateLayer(None).ok();

            let fmt_small = make_format(&dwrite, w!("Segoe UI"), 11.5, DWRITE_FONT_WEIGHT_NORMAL, false)?;
            let fmt_body = make_format(&dwrite, w!("Segoe UI"), 13.5, DWRITE_FONT_WEIGHT_NORMAL, false)?;
            let fmt_body_bold = make_format(&dwrite, w!("Segoe UI"), 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?;
            let fmt_medium = make_format(&dwrite, w!("Segoe UI"), 15.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false)?;
            let fmt_title = make_format(&dwrite, w!("Segoe UI"), 20.0, DWRITE_FONT_WEIGHT_BOLD, false)?;
            let fmt_subtitle_sm = make_format(&dwrite, w!("Segoe UI"), 17.0, DWRITE_FONT_WEIGHT_MEDIUM, true)?;
            let fmt_subtitle = make_format(&dwrite, w!("Segoe UI"), 21.0, DWRITE_FONT_WEIGHT_MEDIUM, true)?;
            let fmt_subtitle_lg = make_format(&dwrite, w!("Segoe UI"), 27.0, DWRITE_FONT_WEIGHT_MEDIUM, true)?;
            let fmt_mono = make_format(&dwrite, w!("Consolas"), 12.5, DWRITE_FONT_WEIGHT_MEDIUM, false)?;

            let mut r = Self {
                d3d_device,
                d3d_ctx,
                _d2d_factory: d2d_factory,
                _d2d_device: d2d_device,
                dc,
                swap_chain,
                target_bmp: None,
                dwrite,
                brush,
                round_stroke,
                fmt_small,
                fmt_body,
                fmt_body_bold,
                fmt_medium,
                fmt_title,
                fmt_subtitle_sm,
                fmt_subtitle,
                fmt_subtitle_lg,
                fmt_mono,
                video_bmp: None,
                color_fx: None,
                image_bmp: None,
                cover_bmp: None,
                banana_bmp: None,
                wordmark_bmp: None,
                thumb_cache: Vec::new(),
                seek_preview_bmp: None,
                layer,
                layer_depth: std::cell::Cell::new(0),
                width_dip: pw as f32 * 96.0 / dpi,
                height_dip: ph as f32 * 96.0 / dpi,
                dpi,
                backbuf_w: pw,
                backbuf_h: ph,
                gpu_vram_mb: vram_mb,
                auto_high_quality,
                high_quality_video: auto_high_quality,
            };
            r.create_target_bitmap()?;
            r.clear_immediate(D2D1_COLOR_F {
                r: 27.0 / 255.0,
                g: 23.0 / 255.0,
                b: 20.0 / 255.0,
                a: 1.0,
            });
            Ok(r)
        }
    }

    pub fn set_video_quality(&mut self, q: VideoQuality) {
        self.high_quality_video = match q {
            VideoQuality::Auto => self.auto_high_quality,
            VideoQuality::High => true,
            VideoQuality::Eco => false,
        };
    }

    pub fn load_brand_assets(&mut self, banana: Option<&DecodedFrame>, wordmark: Option<&DecodedFrame>) {
        if let Some(f) = banana {
            self.banana_bmp = self.create_bitmap_from_frame(f).ok();
        }
        if let Some(f) = wordmark {
            self.wordmark_bmp = self.create_bitmap_from_frame(f).ok();
        }
    }

    pub fn upload_image(&mut self, frame: Option<&DecodedFrame>) {
        self.image_bmp = frame.and_then(|f| self.create_bitmap_from_frame(f).ok());
    }

    pub fn upload_cover(&mut self, frame: Option<&DecodedFrame>) {
        self.cover_bmp = frame.and_then(|f| self.create_bitmap_from_frame(f).ok());
    }

    pub fn has_cover(&self) -> bool {
        self.cover_bmp.is_some()
    }

    pub fn draw_thumb_cached<F>(&mut self, key: &str, rect: RectF, decode_fn: F)
    where
        F: FnOnce() -> Option<DecodedFrame>,
    {
        if !self.thumb_cache.iter().any(|(k, _)| k == key) {
            if let Some(frame) = decode_fn() {
                if let Ok(bmp) = self.create_bitmap_from_frame(&frame) {
                    if self.thumb_cache.len() >= 24 {
                        self.thumb_cache.remove(0);
                    }
                    self.thumb_cache.push((key.to_string(), bmp));
                }
            }
        }
        if let Some((_, bmp)) = self.thumb_cache.iter().find(|(k, _)| k == key).map(|(k, b)| (k.as_str(), b.clone())) {
            let used_layer = self.push_rounded_clip(rect, 6.0);
            unsafe {
                let sz = bmp.GetSize();
                let dst = cover_rect(sz.width, sz.height, rect);
                self.dc.DrawBitmap(
                    &bmp,
                    Some(&dst.to_d2d()),
                    1.0,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            }
            self.pop_rounded_clip(used_layer);
        }
    }

    pub fn draw_cover_rounded(&self, rect: RectF, radius: f32) {
        let Some(bmp) = self.cover_bmp.as_ref() else {
            return;
        };
        let used_layer = self.push_rounded_clip(rect, radius);
        unsafe {
            let sz = bmp.GetSize();
            let dst = cover_rect(sz.width, sz.height, rect);
            self.dc.DrawBitmap(
                bmp,
                Some(&dst.to_d2d()),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
        self.pop_rounded_clip(used_layer);
    }

    pub fn create_bitmap_from_frame(&self, frame: &DecodedFrame) -> WinResult<ID2D1Bitmap> {
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                ..Default::default()
            };
            let bmp1 = self.dc.CreateBitmap(
                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: frame.width,
                    height: frame.height,
                },
                Some(frame.pixels.as_ptr() as *const _),
                frame.width * 4,
                &props,
            )?;
            bmp1.cast()
        }
    }

    fn create_target_bitmap(&mut self) -> WinResult<()> {
        unsafe {
            let surface: IDXGISurface = self.swap_chain.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bmp = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            self.dc.SetTarget(&bmp);
            self.dc.SetDpi(self.dpi, self.dpi);
            self.target_bmp = Some(bmp);
            Ok(())
        }
    }

    pub fn resize(&mut self, pixel_w: u32, pixel_h: u32, dpi: f32) {
        if pixel_w == 0 || pixel_h == 0 {
            return;
        }
        let next_dpi = dpi.max(96.0);
        if pixel_w == self.backbuf_w && pixel_h == self.backbuf_h && (next_dpi - self.dpi).abs() < 0.1
        {
            return;
        }
        self.dpi = next_dpi;
        self.width_dip = pixel_w as f32 * 96.0 / self.dpi;
        self.height_dip = pixel_h as f32 * 96.0 / self.dpi;

        unsafe {
            self.dc.SetTarget(None);
            self.target_bmp = None;
            self.d3d_ctx.Flush();
            let res = self.swap_chain.ResizeBuffers(
                0,
                pixel_w,
                pixel_h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            );
            if res.is_ok() {
                self.backbuf_w = pixel_w;
                self.backbuf_h = pixel_h;
            }
            let _ = self.create_target_bitmap();
        }
    }

    pub fn sync_client_size(&mut self, hwnd: HWND) {
        unsafe {
            let mut cr = RECT::default();
            if GetClientRect(hwnd, &mut cr).is_ok() {
                let cw = (cr.right - cr.left).max(0) as u32;
                let ch = (cr.bottom - cr.top).max(0) as u32;
                if cw > 0 && ch > 0 && (cw != self.backbuf_w || ch != self.backbuf_h) {
                    let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd).max(96) as f32;
                    self.resize(cw, ch, dpi);
                }
            }
        }
    }

    pub fn begin(&self, clear_color: D2D1_COLOR_F) {
        unsafe {
            self.dc.BeginDraw();
            self.dc.SetTransform(&mat_identity());
            self.dc.Clear(Some(&clear_color));
        }
    }

    pub fn end(&self) {
        unsafe {
            let _ = self.dc.EndDraw(None, None);
            let _ = self.swap_chain.Present(1, DXGI_PRESENT(0));
        }
    }

    pub fn end_immediate(&self) {
        unsafe {
            let _ = self.dc.EndDraw(None, None);
            let _ = self.swap_chain.Present(0, DXGI_PRESENT(0));
        }
    }

    pub fn clear_immediate(&self, clear_color: D2D1_COLOR_F) {
        self.begin(clear_color);
        self.end_immediate();
    }

    #[allow(dead_code)]
    pub fn set_color(&self, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
        }
    }

    #[allow(dead_code)]
    pub fn fill_rect(&self, r: RectF, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            self.dc.FillRectangle(&r.to_d2d(), &self.brush);
        }
    }

    pub fn fill_rounded(&self, r: RectF, radius: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            let rr = D2D1_ROUNDED_RECT {
                rect: r.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            self.dc.FillRoundedRectangle(&rr, &self.brush);
        }
    }

    pub fn stroke_rounded(&self, r: RectF, radius: f32, color: D2D1_COLOR_F, width: f32) {
        unsafe {
            self.brush.SetColor(&color);
            let rr = D2D1_ROUNDED_RECT {
                rect: r.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            self.dc.DrawRoundedRectangle(&rr, &self.brush, width, Some(&self.round_stroke));
        }
    }

    pub fn fill_circle(&self, cx: f32, cy: f32, rad: f32, color: D2D1_COLOR_F) {
        unsafe {
            self.brush.SetColor(&color);
            let e = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad,
                radiusY: rad,
            };
            self.dc.FillEllipse(&e, &self.brush);
        }
    }

    pub fn stroke_circle(&self, cx: f32, cy: f32, rad: f32, color: D2D1_COLOR_F, width: f32) {
        unsafe {
            self.brush.SetColor(&color);
            let e = D2D1_ELLIPSE {
                point: D2D_POINT_2F { x: cx, y: cy },
                radiusX: rad,
                radiusY: rad,
            };
            self.dc.DrawEllipse(&e, &self.brush, width, Some(&self.round_stroke));
        }
    }

    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: D2D1_COLOR_F, width: f32) {
        unsafe {
            self.brush.SetColor(&color);
            self.dc.DrawLine(
                D2D_POINT_2F { x: x1, y: y1 },
                D2D_POINT_2F { x: x2, y: y2 },
                &self.brush,
                width,
                Some(&self.round_stroke),
            );
        }
    }

    pub fn push_clip(&self, r: RectF) {
        unsafe {
            self.dc.PushAxisAlignedClip(&r.to_d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
    }

    pub fn pop_clip(&self) {
        unsafe {
            self.dc.PopAxisAlignedClip();
        }
    }

    pub fn push_rounded_clip(&self, r: RectF, radius: f32) -> bool {
        unsafe {
            let depth = self.layer_depth.get();
            let owned_layer;
            let layer_ref: &ID2D1Layer = if depth == 0 {
                let Some(l) = self.layer.as_ref() else {
                    self.push_clip(r);
                    return false;
                };
                l
            } else {
                let Ok(l) = self.dc.CreateLayer(None) else {
                    self.push_clip(r);
                    return false;
                };
                owned_layer = l;
                &owned_layer
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: r.to_d2d(),
                radiusX: radius,
                radiusY: radius,
            };
            let Ok(geom) = self._d2d_factory.CreateRoundedRectangleGeometry(&rr) else {
                self.push_clip(r);
                return false;
            };
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: r.to_d2d(),
                geometricMask: std::mem::ManuallyDrop::new(Some(geom.into())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: mat_identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: Default::default(),
            };
            self.dc.PushLayer(&params, layer_ref);
            std::mem::ManuallyDrop::into_inner(params.geometricMask);
            self.layer_depth.set(depth + 1);
            true
        }
    }

    pub fn pop_rounded_clip(&self, used_layer: bool) {
        unsafe {
            if used_layer {
                self.dc.PopLayer();
                self.layer_depth.set(self.layer_depth.get().saturating_sub(1));
            } else {
                self.dc.PopAxisAlignedClip();
            }
        }
    }

    #[allow(dead_code)]
    pub fn draw_grid_bg(&self, line_col: D2D1_COLOR_F, dot_col: D2D1_COLOR_F, step: f32) {
        let w = self.width_dip;
        let h = self.height_dip;
        let mut x = step;
        while x < w {
            self.line(x, 0.0, x, h, line_col, 0.75);
            x += step;
        }
        let mut y = step;
        while y < h {
            self.line(0.0, y, w, y, line_col, 0.75);
            y += step;
        }
        let mut gx = step;
        while gx < w {
            let mut gy = step;
            while gy < h {
                self.fill_circle(gx, gy, 1.4, dot_col);
                gy += step;
            }
            gx += step;
        }
    }

    pub fn draw_banana(&self, rect: RectF, opacity: f32) {
        if let Some(bmp) = self.banana_bmp.as_ref() {
            unsafe {
                let sz = bmp.GetSize();
                let dst = fit_rect(sz.width, sz.height, rect);
                self.dc.DrawBitmap(
                    bmp,
                    Some(&dst.to_d2d()),
                    opacity,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            }
        }
    }

    pub fn draw_wordmark(&self, rect: RectF, opacity: f32) {
        if let Some(bmp) = self.wordmark_bmp.as_ref() {
            unsafe {
                let sz = bmp.GetSize();
                let dst = fit_rect(sz.width, sz.height, rect);
                self.dc.DrawBitmap(
                    bmp,
                    Some(&dst.to_d2d()),
                    opacity,
                    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                    None,
                    None,
                );
            }
        }
    }

    pub fn draw_image_transformed(
        &self,
        bounds: RectF,
        zoom: f32,
        pan_x: f32,
        pan_y: f32,
        rotation_deg: f32,
        flip_h: bool,
        flip_v: bool,
    ) {
        let Some(bmp) = self.image_bmp.as_ref() else {
            return;
        };
        unsafe {
            let sz = bmp.GetSize();
            let base = fit_rect(sz.width, sz.height, bounds);
            let cx = bounds.cx();
            let cy = bounds.cy();
            let sx = if flip_h { -zoom } else { zoom };
            let sy = if flip_v { -zoom } else { zoom };

            let mut xf = mat_translation(-cx, -cy);
            xf = mat_mul(xf, mat_scale(sx, sy));
            xf = mat_mul(xf, mat_rotation_deg(rotation_deg));
            xf = mat_mul(xf, mat_translation(cx + pan_x, cy + pan_y));

            self.dc.SetTransform(&xf);
            self.dc.DrawBitmap(
                bmp,
                Some(&base.to_d2d()),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
            self.dc.SetTransform(&mat_identity());
        }
    }

    pub fn draw_video_texture_adjusted(
        &mut self,
        tex: &ID3D11Texture2D,
        dst: RectF,
        brightness: f32,
        contrast: f32,
        saturation: f32,
    ) {
        let key = tex.as_raw() as usize;
        let need_create = match self.video_bmp.as_ref() {
            Some((k, _)) => *k != key,
            None => true,
        };
        if need_create {
            unsafe {
                if let Ok(surface) = tex.cast::<IDXGISurface>() {
                    let props = D2D1_BITMAP_PROPERTIES1 {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_IGNORE,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                        bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                        ..Default::default()
                    };
                    if let Ok(bmp) = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props)) {
                        self.video_bmp = Some((key, bmp));
                    }
                }
            }
        }
        let is_default = brightness.abs() < 0.001
            && (contrast - 1.0).abs() < 0.001
            && (saturation - 1.0).abs() < 0.001;
        let interp = if self.high_quality_video {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        } else {
            D2D1_INTERPOLATION_MODE_LINEAR
        };
        if let Some((_, bmp)) = self.video_bmp.as_ref().map(|(k, b)| (*k, b.clone())) {
            unsafe {
                if is_default {
                    self.dc.DrawBitmap(
                        &bmp,
                        Some(&dst.to_d2d()),
                        1.0,
                        interp,
                        None,
                        None,
                    );
                } else {
                    if self.color_fx.is_none() {
                        self.color_fx = self.dc.CreateEffect(&CLSID_D2D1ColorMatrix).ok();
                    }
                    if let Some(fx) = self.color_fx.as_ref() {
                        let s = saturation;
                        let c = contrast;
                        let b = brightness;
                        let sr = (1.0 - s) * 0.2126;
                        let sg = (1.0 - s) * 0.7152;
                        let sb = (1.0 - s) * 0.0722;
                        let off = 0.5 * (1.0 - c) + b;
                        let m: [f32; 20] = [
                            (sr + s) * c, sr * c,       sr * c,       0.0,
                            sg * c,       (sg + s) * c, sg * c,       0.0,
                            sb * c,       sb * c,       (sb + s) * c, 0.0,
                            0.0,          0.0,          0.0,          1.0,
                            off,          off,          off,          0.0,
                        ];
                        let bytes = std::slice::from_raw_parts(m.as_ptr() as *const u8, 80);
                        let _ = fx.SetValue(
                            D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32,
                            D2D1_PROPERTY_TYPE_UNKNOWN,
                            bytes,
                        );
                        if let Ok(img) = bmp.cast::<ID2D1Image>() {
                            fx.SetInput(0, &img, false);
                            let sz = bmp.GetSize();
                            if sz.width > 0.0 && sz.height > 0.0 {
                                let sx = dst.w / sz.width;
                                let sy = dst.h / sz.height;
                                let xf = mat_mul(mat_scale(sx, sy), mat_translation(dst.x, dst.y));
                                self.dc.SetTransform(&xf);
                                if let Ok(out_img) = fx.GetOutput() {
                                    self.dc.DrawImage(
                                        &out_img,
                                        None,
                                        None,
                                        interp,
                                        D2D1_COMPOSITE_MODE_SOURCE_OVER,
                                    );
                                }
                                self.dc.SetTransform(&mat_identity());
                            }
                        }
                    } else {
                        self.dc.DrawBitmap(
                            &bmp,
                            Some(&dst.to_d2d()),
                            1.0,
                            D2D1_INTERPOLATION_MODE_LINEAR,
                            None,
                            None,
                        );
                    }
                }
            }
        }
    }

    pub fn clear_video_cache(&mut self) {
        self.video_bmp = None;
        self.seek_preview_bmp = None;
    }

    pub fn draw_seek_preview(&mut self, key: i32, frame: &DecodedFrame, rect: RectF, radius: f32) {
        let need_upload = self.seek_preview_bmp.as_ref().map(|(k, _)| *k != key).unwrap_or(true);
        if need_upload {
            self.seek_preview_bmp = self
                .create_bitmap_from_frame(frame)
                .ok()
                .map(|bmp| (key, bmp));
        }
        if let Some((_, bmp)) = self.seek_preview_bmp.as_ref() {
            let used_layer = self.push_rounded_clip(rect, radius);
            unsafe {
                self.dc.DrawBitmap(
                    bmp,
                    Some(&rect.to_d2d()),
                    1.0,
                    D2D1_INTERPOLATION_MODE_LINEAR,
                    None,
                    None,
                );
            }
            self.pop_rounded_clip(used_layer);
        }
    }

    pub fn draw_text(
        &self,
        text: &str,
        rect: RectF,
        kind: FontKind,
        color: D2D1_COLOR_F,
        align: TextAlign,
        lang: Language,
    ) {
        self.draw_text_ex(text, rect, kind, color, align, lang, false);
    }

    pub fn draw_text_ex(
        &self,
        text: &str,
        rect: RectF,
        kind: FontKind,
        color: D2D1_COLOR_F,
        align: TextAlign,
        lang: Language,
        wrap: bool,
    ) {
        if text.is_empty() || rect.w <= 1.0 || rect.h <= 1.0 {
            return;
        }
        let fmt = match kind {
            FontKind::Small => &self.fmt_small,
            FontKind::Body => &self.fmt_body,
            FontKind::BodyBold => &self.fmt_body_bold,
            FontKind::Medium => &self.fmt_medium,
            FontKind::Title => &self.fmt_title,
            FontKind::SubtitleSm => &self.fmt_subtitle_sm,
            FontKind::Subtitle => &self.fmt_subtitle,
            FontKind::SubtitleLg => &self.fmt_subtitle_lg,
            FontKind::Mono => &self.fmt_mono,
        };
        let utf16: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let dir = if lang.is_rtl() && !matches!(kind, FontKind::Mono) {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            };
            let _ = fmt.SetReadingDirection(dir);
            let ta = match align {
                TextAlign::Leading => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::Trailing => DWRITE_TEXT_ALIGNMENT_TRAILING,
            };
            let _ = fmt.SetTextAlignment(ta);
            let _ = fmt.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });

            if let Ok(layout) = self.dwrite.CreateTextLayout(&utf16, fmt, rect.w, rect.h) {
                let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                if !wrap {
                    if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(fmt) {
                        let trim = DWRITE_TRIMMING {
                            granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                            delimiter: 0,
                            delimiterCount: 0,
                        };
                        let _ = layout.SetTrimming(&trim, Some(&sign));
                    }
                }
                self.brush.SetColor(&color);
                self.dc.DrawTextLayout(
                    D2D_POINT_2F { x: rect.x, y: rect.y },
                    &layout,
                    &self.brush,
                    Default::default(),
                );
            }
        }
    }

    /// Draws iconic blockit-style chunky digital clock digits (e.g. "02:34" or "01:02:34").
    #[allow(dead_code)]
    pub fn draw_block_clock(&self, text: &str, center_x: f32, center_y: f32, digit_h: f32, color: D2D1_COLOR_F) {
        let digit_w = digit_h * 0.62;
        let colon_w = digit_h * 0.24;
        let gap = digit_h * 0.14;
        let thick = (digit_h * 0.175).max(3.0);

        let mut total_w = 0.0f32;
        for (i, ch) in text.chars().enumerate() {
            if i > 0 {
                total_w += gap;
            }
            total_w += if ch == ':' { colon_w } else { digit_w };
        }

        let mut x = center_x - total_w * 0.5;
        let y = center_y - digit_h * 0.5;
        let r = (thick * 0.18).max(1.2);

        for ch in text.chars() {
            if ch == ':' {
                let dot_s = thick * 0.96;
                let dx = x + (colon_w - dot_s) * 0.5;
                self.fill_rounded(RectF::new(dx, y + digit_h * 0.24, dot_s, dot_s), r, color);
                self.fill_rounded(RectF::new(dx, y + digit_h * 0.62, dot_s, dot_s), r, color);
                x += colon_w + gap;
                continue;
            }
            let segs = digit_segments(ch);
            let half_h = digit_h * 0.5;
            // a: top, b: top-right, c: bot-right, d: bot, e: bot-left, f: top-left, g: mid
            if segs & 1 != 0 {
                self.fill_rounded(RectF::new(x, y, digit_w, thick), r, color);
            }
            if segs & 2 != 0 {
                self.fill_rounded(RectF::new(x + digit_w - thick, y, thick, half_h + thick * 0.35), r, color);
            }
            if segs & 4 != 0 {
                self.fill_rounded(RectF::new(x + digit_w - thick, y + half_h - thick * 0.35, thick, half_h + thick * 0.35), r, color);
            }
            if segs & 8 != 0 {
                self.fill_rounded(RectF::new(x, y + digit_h - thick, digit_w, thick), r, color);
            }
            if segs & 16 != 0 {
                self.fill_rounded(RectF::new(x, y + half_h - thick * 0.35, thick, half_h + thick * 0.35), r, color);
            }
            if segs & 32 != 0 {
                self.fill_rounded(RectF::new(x, y, thick, half_h + thick * 0.35), r, color);
            }
            if segs & 64 != 0 {
                self.fill_rounded(RectF::new(x, y + half_h - thick * 0.5, digit_w, thick), r, color);
            }
            x += digit_w + gap;
        }
    }

    /// Minimal crisp vector icons used across transport controls & floating dock
    pub fn draw_play_icon(&self, cx: f32, cy: f32, s: f32, color: D2D1_COLOR_F) {
        unsafe {
            let Ok(geom) = self._d2d_factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = geom.Open() else {
                return;
            };
            let x0 = cx - s * 0.36;
            let x1 = cx + s * 0.52;
            let y0 = cy - s * 0.52;
            let y1 = cy + s * 0.52;
            sink.BeginFigure(D2D_POINT_2F { x: x0, y: y0 }, windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(D2D_POINT_2F { x: x1, y: cy });
            sink.AddLine(D2D_POINT_2F { x: x0, y: y1 });
            sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
            let _ = sink.Close();
            self.brush.SetColor(&color);
            self.dc.FillGeometry(&geom, &self.brush, None);
        }
    }

    pub fn draw_pause_icon(&self, cx: f32, cy: f32, s: f32, color: D2D1_COLOR_F) {
        let bw = s * 0.28;
        let bh = s * 0.96;
        let gap = s * 0.22;
        self.fill_rounded(RectF::new(cx - gap * 0.5 - bw, cy - bh * 0.5, bw, bh), bw * 0.35, color);
        self.fill_rounded(RectF::new(cx + gap * 0.5, cy - bh * 0.5, bw, bh), bw * 0.35, color);
    }

    pub fn draw_prev_icon(&self, cx: f32, cy: f32, s: f32, color: D2D1_COLOR_F) {
        let bar_w = s * 0.16;
        let bar_h = s * 0.85;
        self.fill_rounded(RectF::new(cx - s * 0.48, cy - bar_h * 0.5, bar_w, bar_h), 1.5, color);
        unsafe {
            if let Ok(geom) = self._d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(D2D_POINT_2F { x: cx + s * 0.42, y: cy - s * 0.44 }, windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(D2D_POINT_2F { x: cx - s * 0.24, y: cy });
                    sink.AddLine(D2D_POINT_2F { x: cx + s * 0.42, y: cy + s * 0.44 });
                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.brush.SetColor(&color);
                    self.dc.FillGeometry(&geom, &self.brush, None);
                }
            }
        }
    }

    pub fn draw_next_icon(&self, cx: f32, cy: f32, s: f32, color: D2D1_COLOR_F) {
        let bar_w = s * 0.16;
        let bar_h = s * 0.85;
        self.fill_rounded(RectF::new(cx + s * 0.32, cy - bar_h * 0.5, bar_w, bar_h), 1.5, color);
        unsafe {
            if let Ok(geom) = self._d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(D2D_POINT_2F { x: cx - s * 0.42, y: cy - s * 0.44 }, windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(D2D_POINT_2F { x: cx + s * 0.24, y: cy });
                    sink.AddLine(D2D_POINT_2F { x: cx - s * 0.42, y: cy + s * 0.44 });
                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.brush.SetColor(&color);
                    self.dc.FillGeometry(&geom, &self.brush, None);
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn draw_stop_icon(&self, cx: f32, cy: f32, s: f32, color: D2D1_COLOR_F) {
        self.fill_rounded(RectF::new(cx - s * 0.38, cy - s * 0.38, s * 0.76, s * 0.76), 2.5, color);
    }

    pub fn draw_speaker_icon(&self, cx: f32, cy: f32, s: f32, muted: bool, color: D2D1_COLOR_F) {
        self.fill_rounded(RectF::new(cx - s * 0.45, cy - s * 0.19, s * 0.28, s * 0.38), 1.0, color);
        unsafe {
            if let Ok(geom) = self._d2d_factory.CreatePathGeometry() {
                if let Ok(sink) = geom.Open() {
                    sink.BeginFigure(D2D_POINT_2F { x: cx - s * 0.22, y: cy - s * 0.18 }, windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(D2D_POINT_2F { x: cx + s * 0.08, y: cy - s * 0.44 });
                    sink.AddLine(D2D_POINT_2F { x: cx + s * 0.08, y: cy + s * 0.44 });
                    sink.AddLine(D2D_POINT_2F { x: cx - s * 0.22, y: cy + s * 0.18 });
                    sink.EndFigure(windows::Win32::Graphics::Direct2D::Common::D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.brush.SetColor(&color);
                    self.dc.FillGeometry(&geom, &self.brush, None);
                }
            }
        }
        if muted {
            self.line(cx + s * 0.22, cy - s * 0.22, cx + s * 0.50, cy + s * 0.22, color, 1.8);
            self.line(cx + s * 0.50, cy - s * 0.22, cx + s * 0.22, cy + s * 0.22, color, 1.8);
        } else {
            self.line(cx + s * 0.28, cy - s * 0.18, cx + s * 0.28, cy + s * 0.18, color, 1.7);
            self.line(cx + s * 0.46, cy - s * 0.32, cx + s * 0.46, cy + s * 0.32, color, 1.7);
        }
    }

    pub fn draw_rotary_dial(
        &self,
        cx: f32,
        cy: f32,
        radius: f32,
        value: f32, // 0..=1
        bg: D2D1_COLOR_F,
        border: D2D1_COLOR_F,
        tick_dim: D2D1_COLOR_F,
        accent: D2D1_COLOR_F,
    ) {
        let start_ang = -225.0f32 * PI / 180.0;
        let sweep_ang = 270.0f32 * PI / 180.0;
        let ticks = 28;
        for i in 0..=ticks {
            let t = i as f32 / ticks as f32;
            let a = start_ang + sweep_ang * t;
            let r0 = radius + 6.0;
            let r1 = radius + if i % 7 == 0 { 13.0 } else { 10.5 };
            let col = if t <= value + 0.001 { accent } else { tick_dim };
            self.line(
                cx + a.cos() * r0,
                cy + a.sin() * r0,
                cx + a.cos() * r1,
                cy + a.sin() * r1,
                col,
                if i % 7 == 0 { 2.2 } else { 1.4 },
            );
        }
        self.fill_circle(cx, cy, radius, bg);
        self.stroke_circle(cx, cy, radius, border, 1.6);
        let cur_a = start_ang + sweep_ang * value.clamp(0.0, 1.0);
        let dot_r = radius * 0.62;
        self.fill_circle(cx + cur_a.cos() * dot_r, cy + cur_a.sin() * dot_r, (radius * 0.14).max(4.0), accent);
    }

    pub fn draw_pin_icon(&self, cx: f32, cy: f32, s: f32, pinned: bool, color: D2D1_COLOR_F) {
        unsafe {
            if !pinned {
                let mut xf = mat_translation(-cx, -cy);
                xf = mat_mul(xf, mat_rotation_deg(36.0));
                xf = mat_mul(xf, mat_translation(cx, cy));
                self.dc.SetTransform(&xf);
            }
            // Pin head cap
            self.fill_rounded(
                RectF::new(cx - s * 0.28, cy - s * 0.44, s * 0.56, s * 0.16),
                s * 0.06,
                color,
            );
            // Pin body
            if pinned {
                self.fill_rounded(
                    RectF::new(cx - s * 0.18, cy - s * 0.30, s * 0.36, s * 0.34),
                    s * 0.05,
                    color,
                );
            } else {
                self.stroke_rounded(
                    RectF::new(cx - s * 0.18, cy - s * 0.30, s * 0.36, s * 0.34),
                    s * 0.05,
                    color,
                    1.4,
                );
            }
            // Pin flange + needle
            self.line(cx - s * 0.30, cy + s * 0.05, cx + s * 0.30, cy + s * 0.05, color, 1.8);
            self.line(cx, cy + s * 0.06, cx, cy + s * 0.46, color, 1.7);
            if !pinned {
                self.dc.SetTransform(&mat_identity());
            }
        }
    }

    pub fn draw_nav_icon(&self, idx: usize, cx: f32, cy: f32, s: f32, color: D2D1_COLOR_F) {
        match idx {
            // Player (circle with play triangle)
            0 => {
                self.stroke_circle(cx, cy, s * 0.44, color, 2.0);
                self.draw_play_icon(cx + s * 0.04, cy, s * 0.42, color);
            }
            // Merged Files & Playlists (clean 2x2 rounded grid)
            1 => {
                let q = s * 0.34;
                let g = s * 0.16;
                self.fill_rounded(RectF::new(cx - q - g * 0.5, cy - q - g * 0.5, q, q), 1.8, color);
                self.fill_rounded(RectF::new(cx + g * 0.5, cy - q - g * 0.5, q, q), 1.8, color);
                self.fill_rounded(RectF::new(cx - q - g * 0.5, cy + g * 0.5, q, q), 1.8, color);
                self.fill_rounded(RectF::new(cx + g * 0.5, cy + g * 0.5, q, q), 1.8, color);
            }
            // Stats / Settings (3 vertical chart bars)
            _ => {
                let bw = s * 0.20;
                let gap = s * 0.12;
                self.fill_rounded(RectF::new(cx - bw * 1.5 - gap, cy - s * 0.04, bw, s * 0.46), 1.5, color);
                self.fill_rounded(RectF::new(cx - bw * 0.5, cy - s * 0.42, bw, s * 0.84), 1.5, color);
                self.fill_rounded(RectF::new(cx + bw * 0.5 + gap, cy - s * 0.20, bw, s * 0.62), 1.5, color);
            }
        }
    }
}

fn make_format(
    dw: &IDWriteFactory,
    family: PCWSTR,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    center_p: bool,
) -> WinResult<IDWriteTextFormat> {
    unsafe {
        let fmt = dw.CreateTextFormat(
            family,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            w!(""),
        )?;
        let _ = fmt.SetParagraphAlignment(if center_p {
            DWRITE_PARAGRAPH_ALIGNMENT_CENTER
        } else {
            DWRITE_PARAGRAPH_ALIGNMENT_NEAR
        });
        Ok(fmt)
    }
}

pub fn fit_rect(src_w: f32, src_h: f32, dst: RectF) -> RectF {
    if src_w <= 0.0 || src_h <= 0.0 || dst.w <= 0.0 || dst.h <= 0.0 {
        return dst;
    }
    let scale = (dst.w / src_w).min(dst.h / src_h);
    let w = src_w * scale;
    let h = src_h * scale;
    RectF::new(dst.x + (dst.w - w) * 0.5, dst.y + (dst.h - h) * 0.5, w, h)
}

pub fn cover_rect(src_w: f32, src_h: f32, dst: RectF) -> RectF {
    if src_w <= 0.0 || src_h <= 0.0 || dst.w <= 0.0 || dst.h <= 0.0 {
        return dst;
    }
    let scale = (dst.w / src_w).max(dst.h / src_h);
    let w = src_w * scale;
    let h = src_h * scale;
    RectF::new(dst.x + (dst.w - w) * 0.5, dst.y + (dst.h - h) * 0.5, w, h)
}

#[allow(dead_code)]
fn digit_segments(ch: char) -> u8 {
    match ch {
        '0' => 0b011_1111,
        '1' => 0b000_0110,
        '2' => 0b101_1011,
        '3' => 0b100_1111,
        '4' => 0b110_0110,
        '5' => 0b110_1101,
        '6' => 0b111_1101,
        '7' => 0b000_0111,
        '8' => 0b111_1111,
        '9' => 0b110_1111,
        '-' => 0b100_0000,
        _ => 0,
    }
}
