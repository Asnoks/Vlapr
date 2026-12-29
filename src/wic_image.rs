use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapDecoder,
    IWICBitmapFlipRotator, IWICBitmapFrameDecode, IWICBitmapScaler, IWICFormatConverter,
    IWICImagingFactory, IWICStream, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant,
    WICBitmapPaletteTypeMedianCut, WICBitmapTransformFlipHorizontal,
    WICBitmapTransformFlipVertical, WICBitmapTransformOptions, WICBitmapTransformRotate180,
    WICBitmapTransformRotate270, WICBitmapTransformRotate90, WICDecodeMetadataCacheOnLoad,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::Foundation::GENERIC_READ;

#[derive(Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>, // 32bpp PBGRA
    pub delay_ms: u32,
}

pub struct LoadedImage {
    pub frames: Vec<DecodedFrame>,
    pub current_frame: usize,
    pub elapsed_ms: f32,
    pub width: u32,
    pub height: u32,
}

impl LoadedImage {
    pub fn current(&self) -> &DecodedFrame {
        &self.frames[self.current_frame]
    }

    /// Drops the CPU pixel buffer for static (1-frame) images immediately after
    /// uploading to the GPU ID2D1Bitmap, cutting image viewer RAM roughly in half.
    pub fn release_static_cpu_pixels(&mut self) {
        if self.frames.len() == 1 {
            self.frames[0].pixels = Vec::new();
        }
    }

    /// Returns true if frame changed
    pub fn advance(&mut self, dt_ms: f32) -> bool {
        if self.frames.len() <= 1 {
            return false;
        }
        self.elapsed_ms += dt_ms;
        let delay = self.frames[self.current_frame].delay_ms.max(20) as f32;
        if self.elapsed_ms >= delay {
            self.elapsed_ms %= delay;
            self.current_frame = (self.current_frame + 1) % self.frames.len();
            return true;
        }
        false
    }
}

pub fn create_wic_factory() -> windows::core::Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

pub fn decode_image_file(factory: &IWICImagingFactory, path: &Path, max_dim: u32) -> Option<LoadedImage> {
    unsafe {
        let wide = HSTRING::from(path.as_os_str());
        let decoder: IWICBitmapDecoder = factory
            .CreateDecoderFromFilename(&wide, None, GENERIC_READ, WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let count = decoder.GetFrameCount().ok()?.min(120); // Cap animated frames to keep RAM low
        if count == 0 {
            return None;
        }

        let mut frames = Vec::with_capacity(count as usize);
        let mut orig_w = 0u32;
        let mut orig_h = 0u32;

        for idx in 0..count {
            let frame: IWICBitmapFrameDecode = decoder.GetFrame(idx).ok()?;
            let mut fw = 0u32;
            let mut fh = 0u32;
            frame.GetSize(&mut fw, &mut fh).ok()?;
            let exif = if idx == 0 || count == 1 {
                read_exif_orientation(&frame).unwrap_or(1)
            } else {
                1
            };
            let swapped = matches!(exif, 5..=8);
            if idx == 0 {
                orig_w = if swapped { fh } else { fw };
                orig_h = if swapped { fw } else { fh };
            }
            let delay_ms = read_gif_delay_ms(&frame).unwrap_or(100);
            if let Some(df) = convert_and_scale(factory, &frame, fw, fh, max_dim, delay_ms, exif) {
                frames.push(df);
            }
        }

        if frames.is_empty() {
            return None;
        }
        Some(LoadedImage {
            width: orig_w,
            height: orig_h,
            frames,
            current_frame: 0,
            elapsed_ms: 0.0,
        })
    }
}

pub fn decode_png_memory(factory: &IWICImagingFactory, bytes: &[u8]) -> Option<DecodedFrame> {
    decode_image_memory(factory, bytes, 1024)
}

pub fn decode_image_memory(
    factory: &IWICImagingFactory,
    bytes: &[u8],
    max_dim: u32,
) -> Option<DecodedFrame> {
    unsafe {
        let stream: IWICStream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder: IWICBitmapDecoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnLoad)
            .ok()?;
        let frame: IWICBitmapFrameDecode = decoder.GetFrame(0).ok()?;
        let mut fw = 0u32;
        let mut fh = 0u32;
        frame.GetSize(&mut fw, &mut fh).ok()?;
        convert_and_scale(factory, &frame, fw, fh, max_dim, 0, 1)
    }
}

fn exif_transform_option(orientation: u16) -> Option<WICBitmapTransformOptions> {
    match orientation {
        2 => Some(WICBitmapTransformFlipHorizontal),
        3 => Some(WICBitmapTransformRotate180),
        4 => Some(WICBitmapTransformFlipVertical),
        5 => Some(WICBitmapTransformOptions(
            WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
        )),
        6 => Some(WICBitmapTransformRotate90),
        7 => Some(WICBitmapTransformOptions(
            WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0,
        )),
        8 => Some(WICBitmapTransformRotate270),
        _ => None,
    }
}

fn convert_and_scale(
    factory: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
    fw: u32,
    fh: u32,
    max_dim: u32,
    delay_ms: u32,
    exif_orientation: u16,
) -> Option<DecodedFrame> {
    unsafe {
        if fw == 0 || fh == 0 {
            return None;
        }
        let scale = if fw.max(fh) > max_dim {
            max_dim as f32 / fw.max(fh) as f32
        } else {
            1.0
        };
        let sw = ((fw as f32 * scale).round() as u32).max(1);
        let sh = ((fh as f32 * scale).round() as u32).max(1);

        let converter: IWICFormatConverter = factory.CreateFormatConverter().ok()?;
        if sw != fw || sh != fh {
            let scaler: IWICBitmapScaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(frame, sw, sh, WICBitmapInterpolationModeFant)
                .ok()?;
            converter
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .ok()?;
        } else {
            converter
                .Initialize(
                    frame,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeMedianCut,
                )
                .ok()?;
        }

        // Apply EXIF Orientation (fixes sideways/upside-down phone photos automatically).
        if let Some(opt) = exif_transform_option(exif_orientation) {
            let rot: IWICBitmapFlipRotator = factory.CreateBitmapFlipRotator().ok()?;
            rot.Initialize(&converter, opt).ok()?;
            let mut rw = 0u32;
            let mut rh = 0u32;
            rot.GetSize(&mut rw, &mut rh).ok()?;
            let stride = rw * 4;
            let mut pixels = vec![0u8; (stride * rh) as usize];
            rot.CopyPixels(std::ptr::null(), stride, &mut pixels).ok()?;
            return Some(DecodedFrame {
                width: rw,
                height: rh,
                pixels,
                delay_ms,
            });
        }

        let stride = sw * 4;
        let mut pixels = vec![0u8; (stride * sh) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut pixels)
            .ok()?;

        Some(DecodedFrame {
            width: sw,
            height: sh,
            pixels,
            delay_ms,
        })
    }
}

fn read_exif_orientation(frame: &IWICBitmapFrameDecode) -> Option<u16> {
    unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        for query in ["System.Photo.Orientation", "/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let name = HSTRING::from(query);
            let mut val = windows_core::PROPVARIANT::default();
            if reader.GetMetadataByName(&name, &mut val).is_ok() {
                let bytes = std::slice::from_raw_parts(&val as *const _ as *const u8, 16);
                let vt = u16::from_le_bytes([bytes[0], bytes[1]]);
                let orient = match vt {
                    18 => u16::from_le_bytes([bytes[8], bytes[9]]), // VT_UI2
                    2 => i16::from_le_bytes([bytes[8], bytes[9]]).max(0) as u16, // VT_I2
                    17 => bytes[8] as u16,                            // VT_UI1
                    19 => u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as u16,
                    _ => continue,
                };
                if (1..=8).contains(&orient) {
                    return Some(orient);
                }
            }
        }
        None
    }
}

fn read_gif_delay_ms(frame: &IWICBitmapFrameDecode) -> Option<u32> {
    unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        let name = HSTRING::from("/grctlext/Delay");
        let mut val = windows_core::PROPVARIANT::default();
        reader.GetMetadataByName(&name, &mut val).ok()?;
        let bytes = std::slice::from_raw_parts(&val as *const _ as *const u8, 16);
        let vt = u16::from_le_bytes([bytes[0], bytes[1]]);
        let cs = match vt {
            18 => u16::from_le_bytes([bytes[8], bytes[9]]) as u32, // VT_UI2
            17 => bytes[8] as u32,                                // VT_UI1
            19 => u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]), // VT_UI4
            _ => return None,
        };
        let ms = cs * 10;
        Some(if ms < 20 { 100 } else { ms })
    }
}

pub fn save_bgra_png(
    factory: &IWICImagingFactory,
    path: &Path,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> bool {
    save_bgra_image(factory, path, width, height, bgra)
}

/// Saves a BGRA pixel buffer to PNG, JPEG (.jpg/.jpeg), or BMP (.bmp) using native Windows WIC encoders.
pub fn save_bgra_image(
    factory: &IWICImagingFactory,
    path: &Path,
    width: u32,
    height: u32,
    bgra: &[u8],
) -> bool {
    use windows::Win32::Foundation::GENERIC_WRITE;
    use windows::Win32::Graphics::Imaging::{
        GUID_ContainerFormatBmp, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
        GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA, WICBitmapEncoderNoCache,
    };
    if width == 0 || height == 0 || bgra.len() < (width * height * 4) as usize {
        return false;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "png".to_string());
    let (container_guid, is_opaque_24) = match ext.as_str() {
        "jpg" | "jpeg" => (&GUID_ContainerFormatJpeg, true),
        "bmp" => (&GUID_ContainerFormatBmp, true),
        _ => (&GUID_ContainerFormatPng, false),
    };

    unsafe {
        let Ok(stream) = factory.CreateStream() else {
            return false;
        };
        let wide = HSTRING::from(path.as_os_str());
        if stream.InitializeFromFilename(&wide, GENERIC_WRITE.0).is_err() {
            return false;
        }
        let Ok(encoder) = factory.CreateEncoder(container_guid, std::ptr::null()) else {
            return false;
        };
        if encoder.Initialize(&stream, WICBitmapEncoderNoCache).is_err() {
            return false;
        }
        let mut frame = None;
        if encoder.CreateNewFrame(&mut frame, std::ptr::null_mut()).is_err() {
            return false;
        }
        let Some(frame) = frame else {
            return false;
        };
        if frame.Initialize(None).is_err() {
            return false;
        }
        if frame.SetSize(width, height).is_err() {
            return false;
        }
        if is_opaque_24 {
            let mut fmt = GUID_WICPixelFormat24bppBGR;
            if frame.SetPixelFormat(&mut fmt).is_err() {
                return false;
            }
            let stride = (width as usize) * 3;
            let mut bgr = Vec::with_capacity(stride * height as usize);
            for px in bgra[..(width as usize * height as usize * 4)].chunks_exact(4) {
                bgr.push(px[0]);
                bgr.push(px[1]);
                bgr.push(px[2]);
            }
            if frame.WritePixels(height, stride as u32, &bgr).is_err() {
                return false;
            }
        } else {
            let mut fmt = GUID_WICPixelFormat32bppBGRA;
            if frame.SetPixelFormat(&mut fmt).is_err() {
                return false;
            }
            let stride = width * 4;
            if frame.WritePixels(height, stride, &bgra[..(stride * height) as usize]).is_err() {
                return false;
            }
        }
        frame.Commit().is_ok() && encoder.Commit().is_ok()
    }
}

pub fn _keep_interface_trait<T: Interface>() {}
