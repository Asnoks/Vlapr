use crate::audio_boost_mft::SpatialMode;
use crate::config::EqPreset;
use crate::mf_player::{EngineEvents, MfPlayer};
use crate::mpv_player::{GpuTier, MpvPlayer};
use std::path::Path;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D};

enum Backend {
    Uninit,
    Mpv(MpvPlayer),
    Mf(MfPlayer),
}

pub struct MediaPlayer {
    backend: Backend,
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
            backend: Backend::Uninit,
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
        if !matches!(self.backend, Backend::Uninit) {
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
            self.backend = Backend::Mpv(mpv);
        } else if let Ok(mf) = MfPlayer::new(&self.d3d_device) {
            mf.set_spatial(self.pending_spatial);
            self.events = mf.events.clone();
            self.backend = Backend::Mf(mf);
        }
    }

    fn sync_fields(&mut self) {
        match &self.backend {
            Backend::Mpv(m) => {
                self.loaded = m.loaded;
                self.is_playing = m.is_playing;
                self.has_video = m.has_video;
                self.duration = m.duration;
                self.position = m.position;
            }
            Backend::Mf(m) => {
                self.loaded = m.loaded;
                self.is_playing = m.is_playing;
                self.has_video = m.has_video;
                self.duration = m.duration;
                self.position = m.position;
            }
            Backend::Uninit => {
                self.loaded = false;
                self.is_playing = false;
                self.has_video = false;
                self.duration = 0.0;
                self.position = 0.0;
            }
        }
    }

    pub fn engine_label(&self) -> &'static str {
        match &self.backend {
            Backend::Mpv(m) => m.backend_label(),
            Backend::Mf(_) => "Native MF",
            Backend::Uninit => {
                if has_libmpv_dll() {
                    "libmpv"
                } else {
                    "Native MF"
                }
            }
        }
    }

    pub fn clear_mpv_update_flag(&self) {
        if let Backend::Mpv(m) = &self.backend {
            m.clear_update_flag();
        }
    }

    pub fn open(&mut self, path: &Path, volume: f32, muted: bool, speed: f64) -> Result<(), String> {
        self.ensure_backend();
        let res = match &mut self.backend {
            Backend::Mpv(m) => {
                m.set_spatial(self.pending_spatial);
                m.set_eq(self.pending_eq);
                m.set_external_sub_active(self.pending_ext_sub);
                m.set_sub_delay(self.pending_sub_delay);
                m.open(path, volume, muted, speed)
            }
            Backend::Mf(m) => {
                m.set_spatial(self.pending_spatial);
                m.open(path, volume, muted, speed).map_err(|e| format!("{e:?}"))
            }
            Backend::Uninit => Err("No media backend available".to_string()),
        };
        self.sync_fields();
        res
    }

    pub fn stop(&mut self) {
        match &mut self.backend {
            Backend::Mpv(m) => m.stop(),
            Backend::Mf(m) => m.stop(),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn play(&mut self) {
        match &mut self.backend {
            Backend::Mpv(m) => m.play(),
            Backend::Mf(m) => m.play(),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn pause(&mut self) {
        match &mut self.backend {
            Backend::Mpv(m) => m.pause(),
            Backend::Mf(m) => m.pause(),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn toggle_play(&mut self) {
        match &mut self.backend {
            Backend::Mpv(m) => m.toggle_play(),
            Backend::Mf(m) => m.toggle_play(),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn seek(&mut self, seconds: f64) {
        match &mut self.backend {
            Backend::Mpv(m) => m.seek(seconds),
            Backend::Mf(m) => m.seek(seconds),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn seek_fast(&mut self, seconds: f64) {
        match &mut self.backend {
            Backend::Mpv(m) => m.seek_fast(seconds),
            Backend::Mf(m) => m.seek_fast(seconds),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn set_volume(&mut self, volume: f32) {
        match &mut self.backend {
            Backend::Mpv(m) => m.set_volume(volume),
            Backend::Mf(m) => m.set_volume(volume),
            Backend::Uninit => {}
        }
    }

    pub fn set_spatial(&mut self, mode: SpatialMode) {
        self.pending_spatial = mode;
        match &mut self.backend {
            Backend::Mpv(m) => m.set_spatial(mode),
            Backend::Mf(m) => m.set_spatial(mode),
            Backend::Uninit => {}
        }
    }

    pub fn set_eq(&mut self, eq: EqPreset) {
        self.pending_eq = eq;
        if let Backend::Mpv(m) = &mut self.backend {
            m.set_eq(eq);
        }
    }

    pub fn set_video_rotate(&mut self, degrees: i32) {
        if let Backend::Mpv(m) = &mut self.backend {
            m.set_video_rotate(degrees);
        }
    }

    pub fn set_gpu_tier(&mut self, tier: GpuTier) {
        self.pending_gpu_tier = tier;
        if let Backend::Mpv(m) = &mut self.backend {
            m.set_gpu_tier(tier);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        match &self.backend {
            Backend::Mpv(m) => m.set_muted(muted),
            Backend::Mf(m) => m.set_muted(muted),
            Backend::Uninit => {}
        }
    }

    pub fn set_speed(&self, speed: f64) {
        match &self.backend {
            Backend::Mpv(m) => m.set_speed(speed),
            Backend::Mf(m) => m.set_speed(speed),
            Backend::Uninit => {}
        }
    }

    pub fn set_external_sub_active(&mut self, has_external: bool) {
        self.pending_ext_sub = has_external;
        if let Backend::Mpv(m) = &self.backend {
            m.set_external_sub_active(has_external);
        }
    }

    pub fn set_sub_delay(&mut self, secs: f64) {
        self.pending_sub_delay = secs;
        if let Backend::Mpv(m) = &self.backend {
            m.set_sub_delay(secs);
        }
    }

    pub fn poll_state(&mut self) {
        match &mut self.backend {
            Backend::Mpv(m) => m.poll_state(),
            Backend::Mf(m) => m.poll_state(),
            Backend::Uninit => {}
        }
        self.sync_fields();
    }

    pub fn last_error_desc(&self) -> String {
        match &self.backend {
            Backend::Mpv(m) => m.last_error_desc(),
            Backend::Mf(m) => m.last_error_desc(),
            Backend::Uninit => "Not initialized".to_string(),
        }
    }

    pub fn video_texture(&self) -> Option<&ID3D11Texture2D> {
        match &self.backend {
            Backend::Mpv(m) => m.video_texture(),
            Backend::Mf(m) => m.video_texture(),
            Backend::Uninit => None,
        }
    }

    pub fn has_frame_ready(&self) -> bool {
        match &self.backend {
            Backend::Mpv(m) => m.has_frame_ready(),
            Backend::Mf(_) => true,
            Backend::Uninit => false,
        }
    }

    pub fn request_fresh_frame(&mut self) {
        match &mut self.backend {
            Backend::Mpv(m) => m.request_fresh_frame(),
            Backend::Mf(m) => m.request_fresh_frame(),
            Backend::Uninit => {}
        }
    }

    pub fn drain_video_tick(&self) {
        match &self.backend {
            Backend::Mpv(m) => m.drain_video_tick(),
            Backend::Mf(m) => m.drain_video_tick(),
            Backend::Uninit => {}
        }
    }

    pub fn transfer_video_frame(
        &mut self,
        d3d_device: &ID3D11Device,
    ) -> (Option<&ID3D11Texture2D>, bool) {
        let changed = match &mut self.backend {
            Backend::Mpv(m) => {
                let (_, ch) = m.transfer_video_frame(d3d_device);
                self.has_video = m.has_video;
                ch
            }
            Backend::Mf(m) => {
                let (_, ch) = m.transfer_video_frame(d3d_device);
                self.has_video = m.has_video;
                ch
            }
            Backend::Uninit => false,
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
        match &self.backend {
            Backend::Mpv(m) => m.video_dimensions(),
            Backend::Mf(m) => m.video_dimensions(),
            Backend::Uninit => (0, 0),
        }
    }

    pub fn audio_tracks(&self) -> Vec<(u32, String, bool)> {
        match &self.backend {
            Backend::Mpv(m) => m.audio_tracks(),
            Backend::Mf(m) => m.audio_tracks(),
            Backend::Uninit => Vec::new(),
        }
    }

    pub fn select_audio_track(&self, track_id: u32) -> bool {
        match &self.backend {
            Backend::Mpv(m) => m.select_audio_track(track_id),
            Backend::Mf(m) => m.select_audio_track(track_id),
            Backend::Uninit => false,
        }
    }

    pub fn chapters(&self) -> Vec<(f64, String)> {
        match &self.backend {
            Backend::Mpv(m) => m.chapters(),
            _ => Vec::new(),
        }
    }
}

fn has_libmpv_dll() -> bool {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("libmpv-2.dll").exists() || dir.join("mpv-2.dll").exists() {
                return true;
            }
        }
    }
    Path::new("libmpv-2.dll").exists()
}
