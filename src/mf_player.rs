use crate::audio_boost_mft::{AudioBoostControl, SpatialMode};
use crate::media_types::file_uri_from_path;
use std::fs;
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};
use windows::core::{implement, Interface, Result as WinResult, BSTR, PCWSTR};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFByteStream, IMFDXGIDeviceManager, IMFMediaEngine,
    IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify, IMFMediaEngineNotify_Impl,
    MFCreateAttributes, MFCreateDXGIDeviceManager, MFCreateFile, MFShutdown, MFStartup,
    MFVideoNormalizedRect, MFARGB, MFSTARTUP_FULL, MF_ACCESSMODE_READ, MF_API_VERSION,
    MF_FILEFLAGS_NONE, MF_MEDIA_ENGINE_DXGI_MANAGER, MF_MEDIA_ENGINE_EVENT_CANPLAY,
    MF_MEDIA_ENGINE_EVENT_ENDED, MF_MEDIA_ENGINE_EVENT_ERROR,
    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_EVENT_PAUSE,
    MF_MEDIA_ENGINE_EVENT_PLAYING, MF_MEDIA_ENGINE_EVENT_SEEKED,
    MF_MEDIA_ENGINE_EVENT_TIMEUPDATE, MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
    MF_OPENMODE_FAIL_IF_NOT_EXIST,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

#[derive(Clone, Default)]
pub struct EngineEvents {
    pub ended: Arc<AtomicBool>,
    pub error: Arc<AtomicBool>,
    pub metadata_ready: Arc<AtomicBool>,
    pub seeked: Arc<AtomicBool>,
    pub dirty: Arc<AtomicBool>,
    pub last_event: Arc<AtomicU32>,
}

#[implement(IMFMediaEngineNotify)]
struct MediaNotify {
    events: EngineEvents,
}

impl IMFMediaEngineNotify_Impl for MediaNotify_Impl {
    fn EventNotify(&self, event: u32, _param1: usize, _param2: u32) -> WinResult<()> {
        self.events.last_event.store(event, Ordering::Relaxed);
        self.events.dirty.store(true, Ordering::Relaxed);
        match event {
            e if e == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 => {
                self.events.ended.store(true, Ordering::Relaxed);
            }
            e if e == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 => {
                self.events.error.store(true, Ordering::Relaxed);
            }
            e if e == MF_MEDIA_ENGINE_EVENT_SEEKED.0 as u32 => {
                self.events.seeked.store(true, Ordering::Relaxed);
            }
            e if e == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32
                || e == MF_MEDIA_ENGINE_EVENT_CANPLAY.0 as u32 =>
            {
                self.events.metadata_ready.store(true, Ordering::Relaxed);
            }
            e if e == MF_MEDIA_ENGINE_EVENT_PLAYING.0 as u32
                || e == MF_MEDIA_ENGINE_EVENT_PAUSE.0 as u32
                || e == MF_MEDIA_ENGINE_EVENT_TIMEUPDATE.0 as u32 => {}
            _ => {}
        }
        Ok(())
    }
}

pub struct MfPlayer {
    engine: IMFMediaEngine,
    boost: AudioBoostControl,
    _dxgi_mgr: IMFDXGIDeviceManager,
    _reset_token: u32,
    video_tex: Option<ID3D11Texture2D>,
    video_size: (u32, u32),
    force_frame: bool,
    pub events: EngineEvents,
    pub loaded: bool,
    pub is_playing: bool,
    pub has_video: bool,
    pub duration: f64,
    pub position: f64,
}

impl MfPlayer {
    pub fn new(d3d_device: &ID3D11Device) -> WinResult<Self> {
        unsafe {
            MFStartup(MF_API_VERSION, MFSTARTUP_FULL)?;

            let mut reset_token = 0u32;
            let mut dxgi_mgr: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr)?;
            let dxgi_mgr = dxgi_mgr.ok_or_else(windows::core::Error::from_win32)?;
            dxgi_mgr.ResetDevice(d3d_device, reset_token)?;

            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;

            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.ok_or_else(windows::core::Error::from_win32)?;

            let events = EngineEvents::default();
            let notify: IMFMediaEngineNotify = MediaNotify {
                events: events.clone(),
            }
            .into();

            attrs.SetUnknown(
                &windows::Win32::Media::MediaFoundation::MF_MEDIA_ENGINE_CALLBACK,
                &notify,
            )?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &dxgi_mgr)?;
            attrs.SetUINT32(
                &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
            )?;

            let engine = factory.CreateInstance(0, &attrs)?;
            let boost = AudioBoostControl::new();
            if let Ok(ex) = engine.cast::<IMFMediaEngineEx>() {
                let mft = boost.create_mft();
                if let Ok(unk) = mft.cast::<windows::core::IUnknown>() {
                    // Optional=true ensures exotic formats still play even if an MFT cannot connect.
                    let _ = ex.InsertAudioEffect(&unk, true);
                }
            }

            Ok(Self {
                engine,
                boost,
                _dxgi_mgr: dxgi_mgr,
                _reset_token: reset_token,
                video_tex: None,
                video_size: (0, 0),
                force_frame: false,
                events,
                loaded: false,
                is_playing: false,
                has_video: false,
                duration: 0.0,
                position: 0.0,
            })
        }
    }

    pub fn open_raw_path(&mut self, raw_path: &str, volume: f32, muted: bool, speed: f64) -> WinResult<()> {
        unsafe {
            self.reset_state();
            let bstr = BSTR::from(raw_path);
            self.engine.SetSource(&bstr)?;
            self.engine.Load()?;
            self.set_volume(volume);
            let _ = self.engine.SetMuted(muted);
            let _ = self.engine.SetDefaultPlaybackRate(speed);
            let _ = self.engine.SetPlaybackRate(speed);
            let _ = self.engine.Play();
            self.loaded = true;
            self.is_playing = true;
            Ok(())
        }
    }

    pub fn open_bytestream_only(&mut self, path: &Path, volume: f32, muted: bool, speed: f64, call_load: bool) -> WinResult<()> {
        unsafe {
            self.reset_state();
            let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            let mut raw_path = abs.to_string_lossy().into_owned();
            if let Some(stripped) = raw_path.strip_prefix(r"\\?\") {
                raw_path = stripped.to_string();
            }
            let wide: Vec<u16> = raw_path.encode_utf16().chain(std::iter::once(0)).collect();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .filter(|s| !s.is_empty() && s.is_ascii())
                .unwrap_or_else(|| "mp4".to_string());
            let hint_url = BSTR::from(format!("vlapr.{ext}"));
            let engine_ex = self.engine.cast::<IMFMediaEngineEx>()?;
            let byte_stream: IMFByteStream = MFCreateFile(
                MF_ACCESSMODE_READ,
                MF_OPENMODE_FAIL_IF_NOT_EXIST,
                MF_FILEFLAGS_NONE,
                PCWSTR(wide.as_ptr()),
            )?;
            engine_ex.SetSourceFromByteStream(&byte_stream, &hint_url)?;
            if call_load {
                self.engine.Load()?;
            }
            self.set_volume(volume);
            let _ = self.engine.SetMuted(muted);
            let _ = self.engine.SetDefaultPlaybackRate(speed);
            let _ = self.engine.SetPlaybackRate(speed);
            let _ = self.engine.Play();
            self.loaded = true;
            self.is_playing = true;
            Ok(())
        }
    }

    fn reset_state(&mut self) {
        self.events.ended.store(false, Ordering::Relaxed);
        self.events.error.store(false, Ordering::Relaxed);
        self.events.metadata_ready.store(false, Ordering::Relaxed);
        self.events.seeked.store(false, Ordering::Relaxed);
        self.video_tex = None;
        self.video_size = (0, 0);
        self.force_frame = true;
        self.has_video = false;
        self.duration = 0.0;
        self.position = 0.0;
    }

    pub fn open(&mut self, path: &Path, volume: f32, muted: bool, speed: f64) -> WinResult<()> {
        let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let mut raw_path = abs.to_string_lossy().into_owned();
        if let Some(stripped) = raw_path.strip_prefix(r"\\?\") {
            raw_path = stripped.to_string();
        }
        // Try IMFMediaEngineEx::SetSourceFromByteStream (handles all Arabic/Unicode paths safely)
        if self.open_bytestream_only(path, volume, muted, speed, false).is_ok() {
            return Ok(());
        }
        // Fallback: direct UTF-16 Windows path
        if self.open_raw_path(&raw_path, volume, muted, speed).is_ok() {
            return Ok(());
        }
        // Fallback: file:/// URI
        unsafe {
            self.reset_state();
            let uri = file_uri_from_path(path);
            let bstr = BSTR::from(uri);
            self.engine.SetSource(&bstr)?;
            self.engine.Load()?;
            self.set_volume(volume);
            let _ = self.engine.SetMuted(muted);
            let _ = self.engine.SetDefaultPlaybackRate(speed);
            let _ = self.engine.SetPlaybackRate(speed);
            let _ = self.engine.Play();
            self.loaded = true;
            self.is_playing = true;
            Ok(())
        }
    }

    pub fn stop(&mut self) {
        unsafe {
            if self.loaded {
                let _ = self.engine.Pause();
                let _ = self.engine.SetCurrentTime(0.0);
                let _ = self.engine.SetSource(&BSTR::new());
            }
            self.loaded = false;
            self.is_playing = false;
            self.has_video = false;
            self.video_tex = None;
            self.video_size = (0, 0);
            self.force_frame = false;
            self.duration = 0.0;
            self.position = 0.0;
        }
    }

    pub fn play(&mut self) {
        if self.loaded {
            unsafe {
                let _ = self.engine.Play();
            }
            self.is_playing = true;
        }
    }

    pub fn pause(&mut self) {
        if self.loaded {
            unsafe {
                let _ = self.engine.Pause();
            }
            self.is_playing = false;
        }
    }

    pub fn toggle_play(&mut self) {
        if self.is_playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek(&mut self, seconds: f64) {
        if !self.loaded {
            return;
        }
        let target = if self.duration > 0.0 {
            seconds.clamp(0.0, self.duration)
        } else {
            seconds.max(0.0)
        };
        unsafe {
            let _ = self.engine.SetCurrentTime(target);
        }
        self.position = target;
        self.force_frame = true;
    }

    /// Keyframe-aligned fast seek for smooth real-time seek-bar scrubbing & rapid arrow-key seeking
    /// on 1080p/4K videos without flooding the H.264 decoder.
    pub fn seek_fast(&mut self, seconds: f64) {
        if !self.loaded {
            return;
        }
        let target = if self.duration > 0.0 {
            seconds.clamp(0.0, self.duration)
        } else {
            seconds.max(0.0)
        };
        unsafe {
            if let Ok(ex) = self.engine.cast::<IMFMediaEngineEx>() {
                let _ = ex.SetCurrentTimeEx(
                    target,
                    windows::Win32::Media::MediaFoundation::MF_MEDIA_ENGINE_SEEK_MODE_APPROXIMATE,
                );
            } else {
                let _ = self.engine.SetCurrentTime(target);
            }
        }
        self.position = target;
        self.force_frame = true;
    }

    pub fn set_volume(&self, volume: f32) {
        let v = volume.clamp(0.0, 2.0);
        unsafe {
            let _ = self.engine.SetVolume(v.min(1.0) as f64);
        }
        self.boost.set_gain(v.max(1.0));
    }

    pub fn set_spatial(&self, mode: SpatialMode) {
        self.boost.set_spatial(mode);
    }

    #[cfg(test)]
    pub fn boost_processed_samples(&self) -> u64 {
        self.boost.processed_samples.load(Ordering::Relaxed)
    }

    pub fn set_muted(&self, muted: bool) {
        unsafe {
            let _ = self.engine.SetMuted(muted);
        }
    }

    pub fn set_speed(&self, speed: f64) {
        let s = speed.clamp(0.25, 4.0);
        unsafe {
            let _ = self.engine.SetDefaultPlaybackRate(s);
            let _ = self.engine.SetPlaybackRate(s);
        }
    }

    pub fn poll_state(&mut self) {
        if !self.loaded {
            return;
        }
        unsafe {
            let d = self.engine.GetDuration();
            if d.is_finite() && d > 0.0 {
                self.duration = d;
            }
            let pos = self.engine.GetCurrentTime();
            if pos.is_finite() && pos >= 0.0 {
                self.position = pos;
            }
            self.is_playing = !self.engine.IsPaused().as_bool() && !self.engine.IsEnded().as_bool();
            self.has_video = self.engine.HasVideo().as_bool();
            if self.events.seeked.swap(false, Ordering::Relaxed) {
                self.force_frame = true;
            }
        }
    }

    pub fn last_error_desc(&self) -> String {
        unsafe {
            match self.engine.GetError() {
                Ok(err) => {
                    let code = err.GetErrorCode();
                    let hr = err.GetExtendedErrorCode();
                    format!("code={code} extended={hr:?}")
                }
                Err(_) => "unknown".to_string(),
            }
        }
    }

    pub fn video_texture(&self) -> Option<&ID3D11Texture2D> {
        self.video_tex.as_ref()
    }

    pub fn request_fresh_frame(&mut self) {
        self.force_frame = true;
    }

    /// Keeps Media Foundation's video presenter queue drained while the user is viewing
    /// Settings/Browse so returning to the Video tab resumes immediately with zero stutter.
    pub fn drain_video_tick(&self) {
        if !self.loaded || !self.has_video {
            return;
        }
        unsafe {
            let mut pts: i64 = -1;
            let _ = (Interface::vtable(&self.engine).OnVideoStreamTick)(
                self.engine.as_raw(),
                &mut pts,
            );
        }
    }

    /// Returns Some(texture) if a video texture exists, plus whether a fresh frame was transferred.
    pub fn transfer_video_frame(
        &mut self,
        d3d_device: &ID3D11Device,
    ) -> (Option<&ID3D11Texture2D>, bool) {
        if !self.loaded {
            return (None, false);
        }
        unsafe {
            if !self.engine.HasVideo().as_bool() {
                return (None, false);
            }
            let mut vw = 0u32;
            let mut vh = 0u32;
            if self
                .engine
                .GetNativeVideoSize(Some(&mut vw), Some(&mut vh))
                .is_err()
                || vw == 0
                || vh == 0
            {
                return (self.video_tex.as_ref(), false);
            }
            if self.video_size != (vw, vh) || self.video_tex.is_none() {
                let desc = D3D11_TEXTURE2D_DESC {
                    Width: vw,
                    Height: vh,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let mut tex: Option<ID3D11Texture2D> = None;
                if d3d_device.CreateTexture2D(&desc, None, Some(&mut tex)).is_ok() {
                    self.video_tex = tex;
                    self.video_size = (vw, vh);
                    self.force_frame = true;
                } else {
                    return (None, false);
                }
            }

            let mut pts: i64 = -1;
            let hr = (Interface::vtable(&self.engine).OnVideoStreamTick)(
                self.engine.as_raw(),
                &mut pts,
            );
            let tick_ready = hr == windows::Win32::Foundation::S_OK;
            let mut updated = false;
            if let Some(tex) = self.video_tex.as_ref() {
                if tick_ready || self.force_frame {
                    let norm = MFVideoNormalizedRect {
                        left: 0.0,
                        top: 0.0,
                        right: 1.0,
                        bottom: 1.0,
                    };
                    let dst = RECT {
                        left: 0,
                        top: 0,
                        right: vw as i32,
                        bottom: vh as i32,
                    };
                    let black = MFARGB {
                        rgbBlue: 0,
                        rgbGreen: 0,
                        rgbRed: 0,
                        rgbAlpha: 255,
                    };
                    if self
                        .engine
                        .TransferVideoFrame(tex, Some(&norm), &dst, Some(&black))
                        .is_ok()
                    {
                        updated = true;
                        self.force_frame = false;
                    }
                }
            }
            (self.video_tex.as_ref(), updated)
        }
    }

    pub fn video_dimensions(&self) -> (u32, u32) {
        self.video_size
    }

    /// Lists embedded audio tracks exposed by Media Foundation (e.g., dual-audio MP4/MKV).
    pub fn audio_tracks(&self) -> Vec<(u32, String, bool)> {
        use windows::Win32::Media::MediaFoundation::{
            MFMediaType_Audio, MF_MT_MAJOR_TYPE, MF_SD_LANGUAGE,
        };
        if !self.loaded {
            return Vec::new();
        }
        unsafe {
            let Ok(ex) = self.engine.cast::<IMFMediaEngineEx>() else {
                return Vec::new();
            };
            let count = ex.GetNumberOfStreams().unwrap_or(0).min(32);
            let mut out = Vec::new();
            let mut audio_idx = 0usize;
            for i in 0..count {
                let Ok(major) = ex.GetStreamAttribute(i, &MF_MT_MAJOR_TYPE) else {
                    continue;
                };
                // VT_CLSID = 72; raw pointer to GUID sits at offset 8 inside PROPVARIANT
                let bytes = std::slice::from_raw_parts(&major as *const _ as *const u8, 16);
                let vt = u16::from_le_bytes([bytes[0], bytes[1]]);
                if vt != 72 {
                    continue;
                }
                let guid_ptr = usize::from_le_bytes(bytes[8..16].try_into().unwrap_or([0; 8]))
                    as *const windows::core::GUID;
                if guid_ptr.is_null() || *guid_ptr != MFMediaType_Audio {
                    continue;
                }
                audio_idx += 1;
                let lang_str = ex
                    .GetStreamAttribute(i, &MF_SD_LANGUAGE)
                    .ok()
                    .and_then(|pv| propvariant_to_string(&pv))
                    .filter(|s| !s.is_empty());
                let label = match lang_str {
                    Some(l) => format!("#{audio_idx} ({l})"),
                    None => format!("#{audio_idx}"),
                };
                let selected = ex.GetStreamSelection(i).map(|b| b.as_bool()).unwrap_or(false);
                out.push((i, label, selected));
            }
            out
        }
    }

    /// Switches active embedded audio stream inside the currently loaded video/audio file.
    pub fn select_audio_track(&self, target_stream: u32) -> bool {
        if !self.loaded {
            return false;
        }
        let tracks = self.audio_tracks();
        if tracks.len() <= 1 {
            return false;
        }
        unsafe {
            let Ok(ex) = self.engine.cast::<IMFMediaEngineEx>() else {
                return false;
            };
            for (stream_idx, _, _) in &tracks {
                let _ = ex.SetStreamSelection(*stream_idx, *stream_idx == target_stream);
            }
            ex.ApplyStreamSelections().is_ok()
        }
    }

    /// Reads back the current video frame texture as CPU BGRA pixels for PNG screenshots.
    #[allow(dead_code)]
    pub fn capture_video_bgra(
        &self,
        d3d_device: &ID3D11Device,
        d3d_ctx: &windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    ) -> Option<(u32, u32, Vec<u8>)> {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_USAGE_STAGING,
        };
        let tex = self.video_tex.as_ref()?;
        let (vw, vh) = self.video_size;
        if vw == 0 || vh == 0 {
            return None;
        }
        unsafe {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: vw,
                Height: vh,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            d3d_device.CreateTexture2D(&desc, None, Some(&mut staging)).ok()?;
            let staging = staging?;
            d3d_ctx.CopyResource(&staging, tex);

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            d3d_ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
            let row_bytes = (vw * 4) as usize;
            let mut out = vec![0u8; row_bytes * vh as usize];
            let pitch = mapped.RowPitch as usize;
            let src_ptr = mapped.pData as *const u8;
            for y in 0..vh as usize {
                let src_row = std::slice::from_raw_parts(src_ptr.add(y * pitch), row_bytes);
                let dst_row = &mut out[y * row_bytes..(y + 1) * row_bytes];
                dst_row.copy_from_slice(src_row);
                // Ensure full alpha so PNG screenshot is opaque
                for x in 0..vw as usize {
                    dst_row[x * 4 + 3] = 255;
                }
            }
            d3d_ctx.Unmap(&staging, 0);
            Some((vw, vh, out))
        }
    }
}

impl Drop for MfPlayer {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
            let _ = MFShutdown();
        }
    }
}

fn propvariant_to_string(pv: &windows_core::PROPVARIANT) -> Option<String> {
    unsafe {
        let bytes = std::slice::from_raw_parts(pv as *const _ as *const u8, 16);
        let vt = u16::from_le_bytes([bytes[0], bytes[1]]);
        // VT_LPWSTR = 31, VT_BSTR = 8
        if vt != 31 && vt != 8 {
            return None;
        }
        let ptr = usize::from_le_bytes(bytes[8..16].try_into().ok()?) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while len < 128 && *ptr.add(len) != 0 {
            len += 1;
        }
        if len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    #[test]
    fn verify_mft_boost_processes_live_audio_and_video() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let mut dev = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                None,
            )
            .expect("d3d11");
            let dev = dev.unwrap();
            let mut player = MfPlayer::new(&dev).expect("mf_player");

            let mp3 = Path::new(r"D:\Sond\_f it let_s go_ cleared - lilitzplug [super slowed](MP3_160K).mp3");
            if mp3.exists() {
                player.open(mp3, 1.8, true, 1.0).expect("open mp3");
                std::thread::sleep(std::time::Duration::from_millis(1200));
                let mp3_cnt = player.boost_processed_samples();
                println!("BOOST_SAMPLES_MP3={mp3_cnt}");
                assert!(mp3_cnt > 0, "AudioBoostMft did not process MP3 samples!");
            }

            let mp4 = Path::new(r"D:\viduo\3 Hour Timer(480P).mp4");
            if mp4.exists() {
                let before = player.boost_processed_samples();
                player.open(mp4, 1.8, true, 1.0).expect("open mp4");
                std::thread::sleep(std::time::Duration::from_millis(1200));
                let after = player.boost_processed_samples();
                println!("BOOST_SAMPLES_MP4={}", after.saturating_sub(before));
                assert!(after > before, "AudioBoostMft did not process MP4 samples!");
            }
            player.stop();
        }
    }
}
