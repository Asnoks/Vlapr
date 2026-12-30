use crate::config::{EqPreset, SpatialMode};
use crate::mpv_player::{EngineEvents, GpuTier, MpvPlayer};
use std::path::Path;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};

/// Self-contained lazy media player powered exclusively by bundled `libmpv-2.dll`.
/// Defers loading `libmpv-2.dll` until the first video or audio file is actually opened,
/// keeping startup and image viewing ultra-lightweight (~33-45 MB RAM).
pub struct MediaPlayer {
    mpv: Option<MpvPlayer>,
    d3d_device: ID3D11Device,
    d3d_ctx: ID3D11DeviceContext,
    hwnd: HWND,
    pending_spatial: SpatialMode,
    pending_eq: EqPreset,
    pending_gpu_tier: GpuTier,
    pending_ext_sub: bool,
    pending_sub_delay: f64,

    pub events: EngineEvents,
    pub loaded: bool,
    pub is_playing: bool,
    pub has_video: bool,
    pub duration: f64,
    pub position: f64,
}

impl MediaPlayer {
    pub fn new(d3d_device: &ID3D11Device, d3d_ctx: &ID3D11DeviceContext, hwnd: HWND) -> Self {
        Self {
            mpv: None,
            d3d_device: d3d_device.clone(),
            d3d_ctx: d3d_ctx.clone(),
            hwnd,
            pending_spatial: SpatialMode::Off,
            pending_eq: EqPreset::Flat,
            pending_gpu_tier: GpuTier::Eco,
            pending_ext_sub: false,
            pending_sub_delay: 0.0,
            events: EngineEvents::default(),
            loaded: false,
            is_playing: false,
            has_video: false,
            duration: 0.0,
            position: 0.0,
        }
    }

    fn ensure_backend(&mut self) {
        if self.mpv.is_some() {
            return;
        }
        if let Some(mut mpv) = MpvPlayer::try_new(
            &self.d3d_device,
            &self.d3d_ctx,
            self.hwnd,
            self.pending_gpu_tier,
        ) {
            mpv.set_spatial(self.pending_spatial);
            mpv.set_eq(self.pending_eq);
            mpv.set_external_sub_active(self.pending_ext_sub);
            mpv.set_sub_delay(self.pending_sub_delay);
            self.events = mpv.events.clone();
            self.mpv = Some(mpv);
        }
    }

    fn sync_fields(&mut self) {
        if let Some(m) = self.mpv.as_ref() {
            self.loaded = m.loaded;
            self.is_playing = m.is_playing;
            self.has_video = m.has_video;
            self.duration = m.duration;
            self.position = m.position;
        } else {
            self.loaded = false;
            self.is_playing = false;
            self.has_video = false;
            self.duration = 0.0;
            self.position = 0.0;
        }
    }

    pub fn engine_label(&self) -> &'static str {
        if let Some(m) = self.mpv.as_ref() {
            m.backend_label()
        } else {
            "libmpv"
        }
    }

    pub fn clear_mpv_update_flag(&self) {
        if let Some(m) = self.mpv.as_ref() {
            m.clear_update_flag();
        }
    }

    pub fn open(&mut self, path: &Path, volume: f32, muted: bool, speed: f64) -> Result<(), String> {
        self.ensure_backend();
        let res = if let Some(m) = self.mpv.as_mut() {
            m.set_spatial(self.pending_spatial);
            m.set_eq(self.pending_eq);
            m.set_external_sub_active(self.pending_ext_sub);
            m.set_sub_delay(self.pending_sub_delay);
            m.open(path, volume, muted, speed)
        } else {
            Err("libmpv-2.dll not found next to vlapr.exe".to_string())
        };
        self.sync_fields();
        res
    }

    pub fn stop(&mut self) {
        if let Some(m) = self.mpv.as_mut() {
            m.stop();
        }
        self.sync_fields();
    }

    pub fn play(&mut self) {
        if let Some(m) = self.mpv.as_mut() {
            m.play();
        }
        self.sync_fields();
    }

    pub fn pause(&mut self) {
        if let Some(m) = self.mpv.as_mut() {
            m.pause();
        }
        self.sync_fields();
    }

    pub fn toggle_play(&mut self) {
        if let Some(m) = self.mpv.as_mut() {
            m.toggle_play();
        }
        self.sync_fields();
    }

    pub fn seek(&mut self, seconds: f64) {
        if let Some(m) = self.mpv.as_mut() {
            m.seek(seconds);
        }
        self.sync_fields();
    }

    pub fn seek_fast(&mut self, seconds: f64) {
        if let Some(m) = self.mpv.as_mut() {
            m.seek_fast(seconds);
        }
        self.sync_fields();
    }

    pub fn set_volume(&mut self, volume: f32) {
        if let Some(m) = self.mpv.as_mut() {
            m.set_volume(volume);
        }
    }

    pub fn set_spatial(&mut self, mode: SpatialMode) {
        self.pending_spatial = mode;
        if let Some(m) = self.mpv.as_mut() {
            m.set_spatial(mode);
        }
    }

    pub fn set_eq(&mut self, eq: EqPreset) {
        self.pending_eq = eq;
        if let Some(m) = self.mpv.as_mut() {
            m.set_eq(eq);
        }
    }

    pub fn set_video_rotate(&mut self, degrees: i32) {
        if let Some(m) = self.mpv.as_mut() {
            m.set_video_rotate(degrees);
        }
    }

    pub fn set_gpu_tier(&mut self, tier: GpuTier) {
        self.pending_gpu_tier = tier;
        if let Some(m) = self.mpv.as_mut() {
            m.set_gpu_tier(tier);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Some(m) = self.mpv.as_ref() {
            m.set_muted(muted);
        }
    }

    pub fn set_speed(&self, speed: f64) {
        if let Some(m) = self.mpv.as_ref() {
            m.set_speed(speed);
        }
    }

    pub fn set_external_sub_active(&mut self, has_external: bool) {
        self.pending_ext_sub = has_external;
        if let Some(m) = self.mpv.as_mut() {
            m.set_external_sub_active(has_external);
        }
    }

    pub fn set_sub_delay(&mut self, secs: f64) {
        self.pending_sub_delay = secs;
        if let Some(m) = self.mpv.as_mut() {
            m.set_sub_delay(secs);
        }
    }

    pub fn poll_state(&mut self) {
        if let Some(m) = self.mpv.as_mut() {
            m.poll_state();
        }
        self.sync_fields();
    }

    pub fn last_error_desc(&self) -> String {
        if let Some(m) = self.mpv.as_ref() {
            m.last_error_desc()
        } else {
            "libmpv not initialized".to_string()
        }
    }

    pub fn video_texture(&self) -> Option<&ID3D11Texture2D> {
        self.mpv.as_ref().and_then(|m| m.video_texture())
    }

    pub fn has_frame_ready(&self) -> bool {
        self.mpv.as_ref().map(|m| m.has_frame_ready()).unwrap_or(false)
    }

    pub fn request_fresh_frame(&mut self) {
        if let Some(m) = self.mpv.as_mut() {
            m.request_fresh_frame();
        }
    }

    pub fn drain_video_tick(&self) {
        if let Some(m) = self.mpv.as_ref() {
            m.drain_video_tick();
        }
    }

    pub fn transfer_video_frame(
        &mut self,
        d3d_device: &ID3D11Device,
    ) -> (Option<&ID3D11Texture2D>, bool) {
        let changed = if let Some(m) = self.mpv.as_mut() {
            let (_, ch) = m.transfer_video_frame(d3d_device);
            self.has_video = m.has_video;
            ch
        } else {
            false
        };
        (self.video_texture(), changed)
    }

    pub fn capture_video_bgra(
        &self,
        d3d_device: &ID3D11Device,
        d3d_ctx: &ID3D11DeviceContext,
    ) -> Option<(u32, u32, Vec<u8>)> {
        use windows::Win32::Graphics::Direct3D11::{
            D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_TEXTURE2D_DESC,
            D3D11_USAGE_STAGING,
        };
        let tex = self.video_texture()?;
        let (w, h) = self.video_dimensions();
        if w == 0 || h == 0 {
            return None;
        }
        unsafe {
            let mut src_desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut src_desc);
            let stg_desc = D3D11_TEXTURE2D_DESC {
                Width: src_desc.Width,
                Height: src_desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: src_desc.Format,
                SampleDesc: src_desc.SampleDesc,
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            d3d_device.CreateTexture2D(&stg_desc, None, Some(&mut staging)).ok()?;
            let staging = staging?;
            d3d_ctx.CopyResource(&staging, tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            d3d_ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).ok()?;
            if mapped.pData.is_null() {
                d3d_ctx.Unmap(&staging, 0);
                return None;
            }
            let rw = src_desc.Width as usize;
            let rh = src_desc.Height as usize;
            let pitch = mapped.RowPitch as usize;
            let mut out = vec![0u8; rw * rh * 4];
            let src_base = mapped.pData as *const u8;
            for y in 0..rh {
                let s = std::slice::from_raw_parts(src_base.add(y * pitch), rw * 4);
                let d = &mut out[y * rw * 4..(y + 1) * rw * 4];
                d.copy_from_slice(s);
                for px in d.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }
            d3d_ctx.Unmap(&staging, 0);
            Some((src_desc.Width, src_desc.Height, out))
        }
    }

    pub fn video_dimensions(&self) -> (u32, u32) {
        self.mpv.as_ref().map(|m| m.video_dimensions()).unwrap_or((0, 0))
    }

    pub fn audio_tracks(&self) -> Vec<(u32, String, bool)> {
        self.mpv.as_ref().map(|m| m.audio_tracks()).unwrap_or_default()
    }

    pub fn select_audio_track(&self, track_id: u32) -> bool {
        self.mpv.as_ref().map(|m| m.select_audio_track(track_id)).unwrap_or(false)
    }

    pub fn chapters(&self) -> Vec<(f64, String)> {
        self.mpv.as_ref().map(|m| m.chapters()).unwrap_or_default()
    }
}
