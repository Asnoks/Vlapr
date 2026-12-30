use crate::config::{EqPreset, SpatialMode, VideoQuality};
use std::ffi::{c_char, c_double, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Clone, Default)]
pub struct EngineEvents {
    pub ended: Arc<AtomicBool>,
    pub error: Arc<AtomicBool>,
    pub metadata_ready: Arc<AtomicBool>,
    pub seeked: Arc<AtomicBool>,
    pub dirty: Arc<AtomicBool>,
}
use windows::core::{Interface, PCSTR, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_WRITE, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_WRITE_DISCARD, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_MPV_UPDATE: u32 = 0x8002;

/// Adaptive GPU performance/quality tier selected from dedicated VRAM and user VideoQuality preference.
/// Keeps older GPUs (< 2 GB VRAM) ultra-light while unlocking 8K textures, spline36/mitchell GPU scaling,
/// HDR dynamic tone-mapping, and high-bitrate remux buffers on mid/high-end NVIDIA/AMD/Intel GPUs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuTier {
    Eco,
    Balanced,
    High,
}

impl GpuTier {
    pub fn resolve(vram_mb: u64, quality: VideoQuality) -> Self {
        match quality {
            VideoQuality::Eco => Self::Eco,
            VideoQuality::High => Self::High,
            VideoQuality::Auto => {
                if vram_mb >= 4096 {
                    Self::High
                } else if vram_mb >= 2048 {
                    Self::Balanced
                } else {
                    Self::Eco
                }
            }
        }
    }

    fn max_tex_dims(self) -> (i64, i64) {
        match self {
            // Up to native 8K UHD on >= 4 GB GPUs (RTX 20/30/40/50, RX 6000/7000/9000, Intel Arc)
            Self::High => (7680, 4320),
            // Up to 4K UHD on <= 3 GB GPUs to protect limited VRAM
            Self::Balanced | Self::Eco => (3840, 2160),
        }
    }
}

const MPV_FORMAT_FLAG: c_int = 3;
const MPV_FORMAT_INT64: c_int = 4;
const MPV_FORMAT_DOUBLE: c_int = 5;

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_END_FILE: c_int = 7;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_EVENT_VIDEO_RECONFIG: c_int = 17;
const MPV_EVENT_SEEK: c_int = 20;
const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;

const MPV_END_FILE_REASON_EOF: c_int = 0;
const MPV_END_FILE_REASON_ERROR: c_int = 4;

const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 12;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;
const MPV_RENDER_PARAM_D3D11_INIT_PARAMS: c_int = 21;
const MPV_RENDER_PARAM_D3D11_FBO: c_int = 22;

const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

#[repr(C)]
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvD3d11InitParams {
    device: *mut c_void,
}

#[repr(C)]
struct MpvD3d11Fbo {
    tex: *mut c_void,
}

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEventEndFile {
    reason: c_int,
    error: c_int,
    playlist_entry_id: i64,
    playlist_insert_id: i64,
    playlist_insert_num_entries: c_int,
}

type FnCreate = unsafe extern "C" fn() -> *mut c_void;
type FnInit = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnDestroy = unsafe extern "C" fn(*mut c_void);
type FnSetOptionString = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnSetProp = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnSetPropAsync = unsafe extern "C" fn(*mut c_void, u64, *const c_char, c_int, *mut c_void) -> c_int;
type FnSetPropStr = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnGetProp = unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetPropStr = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type FnFree = unsafe extern "C" fn(*mut c_void);
type FnCommand = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type FnCommandAsync = unsafe extern "C" fn(*mut c_void, u64, *const *const c_char) -> c_int;
type FnWaitEvent = unsafe extern "C" fn(*mut c_void, c_double) -> *mut MpvEvent;
type FnErrorStr = unsafe extern "C" fn(c_int) -> *const c_char;
type FnRenderCreate =
    unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut MpvRenderParam) -> c_int;
type FnRenderSetCb =
    unsafe extern "C" fn(*mut c_void, Option<unsafe extern "C" fn(*mut c_void)>, *mut c_void);
type FnRenderUpdate = unsafe extern "C" fn(*mut c_void) -> u64;
type FnRenderRender = unsafe extern "C" fn(*mut c_void, *mut MpvRenderParam) -> c_int;
type FnRenderFree = unsafe extern "C" fn(*mut c_void);

struct MpvApi {
    module: HMODULE,
    create: FnCreate,
    initialize: FnInit,
    terminate_destroy: FnDestroy,
    set_option_string: FnSetOptionString,
    set_property: FnSetProp,
    set_property_async: FnSetPropAsync,
    set_property_string: FnSetPropStr,
    get_property: FnGetProp,
    get_property_string: FnGetPropStr,
    free: FnFree,
    command: FnCommand,
    command_async: FnCommandAsync,
    wait_event: FnWaitEvent,
    error_string: FnErrorStr,
    render_create: FnRenderCreate,
    render_set_cb: FnRenderSetCb,
    render_update: FnRenderUpdate,
    render_render: FnRenderRender,
    render_free: FnRenderFree,
}

impl MpvApi {
    fn load() -> Option<Self> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let mut candidates = Vec::new();
        if let Some(dir) = exe_dir {
            candidates.push(dir.join("libmpv-2.dll"));
            candidates.push(dir.join("mpv-2.dll"));
        }
        #[cfg(test)]
        {
            candidates.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("libmpv-2.dll"));
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn SetErrorMode(u_mode: u32) -> u32;
        }
        let mut loaded_mod = None;
        let prev_mode = unsafe { SetErrorMode(0x0001 | 0x8000) };
        for path in candidates {
            if !path.exists() {
                continue;
            }
            let abs = std::fs::canonicalize(&path).unwrap_or(path);
            let mut s = abs.to_string_lossy().into_owned();
            if let Some(stripped) = s.strip_prefix(r"\\?\") {
                s = stripped.to_string();
            }
            let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(m) = unsafe {
                LoadLibraryExW(
                    PCWSTR(wide.as_ptr()),
                    None,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            } {
                if !m.is_invalid() {
                    loaded_mod = Some(m);
                    break;
                }
            }
        }
        unsafe { SetErrorMode(prev_mode); }
        let module = loaded_mod?;

        unsafe {
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let p = GetProcAddress(module, PCSTR(concat!($name, "\0").as_ptr()))?;
                    std::mem::transmute::<_, $ty>(p)
                }};
            }
            Some(Self {
                module,
                create: sym!("mpv_create", FnCreate),
                initialize: sym!("mpv_initialize", FnInit),
                terminate_destroy: sym!("mpv_terminate_destroy", FnDestroy),
                set_option_string: sym!("mpv_set_option_string", FnSetOptionString),
                set_property: sym!("mpv_set_property", FnSetProp),
                set_property_async: sym!("mpv_set_property_async", FnSetPropAsync),
                set_property_string: sym!("mpv_set_property_string", FnSetPropStr),
                get_property: sym!("mpv_get_property", FnGetProp),
                get_property_string: sym!("mpv_get_property_string", FnGetPropStr),
                free: sym!("mpv_free", FnFree),
                command: sym!("mpv_command", FnCommand),
                command_async: sym!("mpv_command_async", FnCommandAsync),
                wait_event: sym!("mpv_wait_event", FnWaitEvent),
                error_string: sym!("mpv_error_string", FnErrorStr),
                render_create: sym!("mpv_render_context_create", FnRenderCreate),
                render_set_cb: sym!("mpv_render_context_set_update_callback", FnRenderSetCb),
                render_update: sym!("mpv_render_context_update", FnRenderUpdate),
                render_render: sym!("mpv_render_context_render", FnRenderRender),
                render_free: sym!("mpv_render_context_free", FnRenderFree),
            })
        }
    }
}

impl Drop for MpvApi {
    fn drop(&mut self) {
        unsafe {
            let _ = FreeLibrary(self.module);
        }
    }
}

struct UpdateCtx {
    hwnd_raw: isize,
    frame_ready: Arc<AtomicBool>,
    msg_queued: AtomicBool,
}

unsafe extern "C" fn on_mpv_render_update(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let ctx = &*(cb_ctx as *const UpdateCtx);
    ctx.frame_ready.store(true, Ordering::Release);
    if !ctx.msg_queued.swap(true, Ordering::AcqRel) {
        let hwnd = HWND(ctx.hwnd_raw as *mut c_void);
        let _ = PostMessageW(hwnd, WM_MPV_UPDATE, WPARAM(0), LPARAM(0));
    }
}

pub struct MpvPlayer {
    api: MpvApi,
    handle: *mut c_void,
    render_ctx: *mut c_void,
    use_d3d11: bool,
    d3d_ctx: ID3D11DeviceContext,
    update_ctx: Box<UpdateCtx>,
    frame_ready: Arc<AtomicBool>,

    video_tex: Option<ID3D11Texture2D>,
    video_size: (u32, u32),
    has_rendered_frame: bool,
    eof_notified: bool,
    gpu_tier: GpuTier,
    force_frame: bool,
    last_error: String,
    cur_volume: f32,
    last_base_vol: f64,
    last_boost_gain: f32,
    cur_spatial: SpatialMode,
    cur_af_spatial: Option<SpatialMode>,
    cur_eq: EqPreset,
    cur_af_eq: Option<EqPreset>,

    pub events: EngineEvents,
    pub loaded: bool,
    pub is_playing: bool,
    pub has_video: bool,
    pub duration: f64,
    pub position: f64,
}

impl MpvPlayer {
    pub fn try_new(
        d3d_device: &ID3D11Device,
        d3d_ctx: &ID3D11DeviceContext,
        hwnd: HWND,
        gpu_tier: GpuTier,
    ) -> Option<Self> {
        let api = MpvApi::load()?;
        unsafe {
            let handle = (api.create)();
            if handle.is_null() {
                return None;
            }
            let set_opt = |k: &str, v: &str| {
                if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                    (api.set_option_string)(handle, ck.as_ptr(), cv.as_ptr());
                }
            };
            set_opt("vo", "libmpv");
            set_opt("ao", "wasapi");
            set_opt("audio-client-name", "Vlapr");
            set_opt("hwdec", "auto-safe");
            set_opt("vd-lavc-threads", "0");
            set_opt("idle", "yes");
            set_opt("keep-open", "yes");
            set_opt("osc", "no");
            set_opt("osd-level", "0");
            set_opt("volume-max", "200");
            set_opt("video-timing-offset", "0");
            set_opt("hr-seek", "yes");
            set_opt("hr-seek-framedrop", "yes");
            set_opt("audio-display", "no");
            set_opt("sub-auto", "no");
            set_opt("config", "no");
            set_opt("ytdl", "no");
            // Persist compiled D3D11 shaders on disk so video opens instantly after the first run
            set_opt("gpu-shader-cache", "yes");
            if let Ok(appdata) = std::env::var("APPDATA") {
                let cache_dir = std::path::PathBuf::from(appdata).join("vlapr").join("shader_cache");
                let _ = std::fs::create_dir_all(&cache_dir);
                set_opt("gpu-shader-cache-dir", &cache_dir.to_string_lossy());
            }
            Self::apply_tier_options(&set_opt, gpu_tier);

            if (api.initialize)(handle) < 0 {
                (api.terminate_destroy)(handle);
                return None;
            }

            // Try true zero-copy GPU D3D11 render API first; automatically fall back to SW if unsupported.
            let mut render_ctx: *mut c_void = std::ptr::null_mut();
            let mut use_d3d11 = false;
            let api_d3d11 = CString::new("d3d11").unwrap();
            let mut d3d_init = MpvD3d11InitParams {
                device: d3d_device.as_raw(),
            };
            let mut params_d3d11 = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: api_d3d11.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_D3D11_INIT_PARAMS,
                    data: &mut d3d_init as *mut _ as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            if (api.render_create)(&mut render_ctx, handle, params_d3d11.as_mut_ptr()) >= 0
                && !render_ctx.is_null()
            {
                use_d3d11 = true;
            } else {
                let api_sw = CString::new("sw").unwrap();
                let mut params_sw = [
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_API_TYPE,
                        data: api_sw.as_ptr() as *mut c_void,
                    },
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_INVALID,
                        data: std::ptr::null_mut(),
                    },
                ];
                if (api.render_create)(&mut render_ctx, handle, params_sw.as_mut_ptr()) < 0
                    || render_ctx.is_null()
                {
                    (api.terminate_destroy)(handle);
                    return None;
                }
            }

            let frame_ready = Arc::new(AtomicBool::new(false));
            let mut update_ctx = Box::new(UpdateCtx {
                hwnd_raw: hwnd.0 as isize,
                frame_ready: frame_ready.clone(),
                msg_queued: AtomicBool::new(false),
            });
            let cb_ptr = &mut *update_ctx as *mut UpdateCtx as *mut c_void;
            (api.render_set_cb)(render_ctx, Some(on_mpv_render_update), cb_ptr);

            Some(Self {
                api,
                handle,
                render_ctx,
                use_d3d11,
                d3d_ctx: d3d_ctx.clone(),
                update_ctx,
                frame_ready,
                video_tex: None,
                video_size: (0, 0),
                has_rendered_frame: false,
                eof_notified: false,
                gpu_tier,
                force_frame: false,
                last_error: String::new(),
                cur_volume: 1.0,
                last_base_vol: -1.0,
                last_boost_gain: -1.0,
                cur_spatial: SpatialMode::Off,
                cur_af_spatial: None,
                cur_eq: EqPreset::Flat,
                cur_af_eq: None,
                events: EngineEvents::default(),
                loaded: false,
                is_playing: false,
                has_video: false,
                duration: 0.0,
                position: 0.0,
            })
        }
    }

    fn apply_tier_options(set: &impl Fn(&str, &str), tier: GpuTier) {
        match tier {
            GpuTier::Eco => {
                // Ultra-light GPU path (< 2 GB VRAM, e.g., GTX 560 Ti / integrated)
                set("scale", "bilinear");
                set("cscale", "bilinear");
                set("dscale", "bilinear");
                set("correct-downscaling", "no");
                set("linear-downscaling", "no");
                set("sigmoid-upscaling", "no");
                set("tone-mapping", "hable");
                set("hdr-compute-peak", "no");
                set("dither-depth", "no");
                set("sws-fast", "yes");
                set("demuxer-max-bytes", "48MiB");
                set("demuxer-max-back-bytes", "16MiB");
            }
            GpuTier::Balanced => {
                // Mid-tier GPUs (2-4 GB VRAM)
                set("scale", "spline36");
                set("cscale", "bilinear");
                set("dscale", "mitchell");
                set("correct-downscaling", "yes");
                set("linear-downscaling", "no");
                set("sigmoid-upscaling", "no");
                set("tone-mapping", "bt.2446a");
                set("hdr-compute-peak", "no");
                set("dither-depth", "auto");
                set("sws-fast", "no");
                set("demuxer-max-bytes", "80MiB");
                set("demuxer-max-back-bytes", "24MiB");
            }
            GpuTier::High => {
                // High-end GPUs (>= 4 GB VRAM up to RTX 5090 / RX 9070 / Arc):
                // Cinema-grade GPU scaling, dynamic HDR peak tone-mapping, 128 MiB high-bitrate buffer, 8K textures
                set("scale", "spline36");
                set("cscale", "spline36");
                set("dscale", "mitchell");
                set("correct-downscaling", "yes");
                set("linear-downscaling", "yes");
                set("sigmoid-upscaling", "yes");
                set("tone-mapping", "bt.2446a");
                set("hdr-compute-peak", "yes");
                set("dither-depth", "auto");
                set("sws-fast", "no");
                set("demuxer-max-bytes", "128MiB");
                set("demuxer-max-back-bytes", "32MiB");
            }
        }
    }

    pub fn set_gpu_tier(&mut self, tier: GpuTier) {
        if self.gpu_tier == tier {
            return;
        }
        self.gpu_tier = tier;
        Self::apply_tier_options(&|k, v| self.set_prop_str(k, v), tier);
        self.force_frame = true;
    }

    pub fn backend_label(&self) -> &'static str {
        if self.use_d3d11 {
            "libmpv D3D11"
        } else {
            "libmpv SW"
        }
    }

    pub fn clear_update_flag(&self) {
        self.update_ctx.msg_queued.store(false, Ordering::Release);
    }

    fn cmd(&self, args: &[&str]) -> c_int {
        let cstrings: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        if cstrings.len() != args.len() {
            return -1;
        }
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.api.command)(self.handle, ptrs.as_ptr()) }
    }

    fn cmd_async(&self, args: &[&str]) -> c_int {
        let cstrings: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
        if cstrings.len() != args.len() {
            return -1;
        }
        let mut ptrs: Vec<*const c_char> = cstrings.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.api.command_async)(self.handle, 0, ptrs.as_ptr()) }
    }

    fn set_prop_double_async(&self, name: &str, mut val: f64) {
        if let Ok(c) = CString::new(name) {
            unsafe {
                (self.api.set_property_async)(
                    self.handle,
                    0,
                    c.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    &mut val as *mut f64 as *mut c_void,
                );
            }
        }
    }

    fn set_prop_double(&self, name: &str, mut val: f64) {
        if let Ok(c) = CString::new(name) {
            unsafe {
                (self.api.set_property)(
                    self.handle,
                    c.as_ptr(),
                    MPV_FORMAT_DOUBLE,
                    &mut val as *mut f64 as *mut c_void,
                );
            }
        }
    }

    fn set_prop_flag(&self, name: &str, val: bool) {
        let mut flag: c_int = if val { 1 } else { 0 };
        if let Ok(c) = CString::new(name) {
            unsafe {
                (self.api.set_property)(
                    self.handle,
                    c.as_ptr(),
                    MPV_FORMAT_FLAG,
                    &mut flag as *mut c_int as *mut c_void,
                );
            }
        }
    }

    fn set_prop_str(&self, name: &str, val: &str) {
        if let (Ok(ck), Ok(cv)) = (CString::new(name), CString::new(val)) {
            unsafe {
                (self.api.set_property_string)(self.handle, ck.as_ptr(), cv.as_ptr());
            }
        }
    }

    fn get_prop_double(&self, name: &str) -> Option<f64> {
        let c = CString::new(name).ok()?;
        let mut val: f64 = 0.0;
        let rc = unsafe {
            (self.api.get_property)(
                self.handle,
                c.as_ptr(),
                MPV_FORMAT_DOUBLE,
                &mut val as *mut f64 as *mut c_void,
            )
        };
        if rc >= 0 && val.is_finite() {
            Some(val)
        } else {
            None
        }
    }

    fn get_prop_i64(&self, name: &str) -> Option<i64> {
        let c = CString::new(name).ok()?;
        let mut val: i64 = 0;
        let rc = unsafe {
            (self.api.get_property)(
                self.handle,
                c.as_ptr(),
                MPV_FORMAT_INT64,
                &mut val as *mut i64 as *mut c_void,
            )
        };
        if rc >= 0 {
            Some(val)
        } else {
            None
        }
    }

    fn get_prop_flag(&self, name: &str) -> Option<bool> {
        let c = CString::new(name).ok()?;
        let mut val: c_int = 0;
        let rc = unsafe {
            (self.api.get_property)(
                self.handle,
                c.as_ptr(),
                MPV_FORMAT_FLAG,
                &mut val as *mut c_int as *mut c_void,
            )
        };
        if rc >= 0 {
            Some(val != 0)
        } else {
            None
        }
    }

    fn get_prop_string(&self, name: &str) -> Option<String> {
        let c = CString::new(name).ok()?;
        unsafe {
            let ptr = (self.api.get_property_string)(self.handle, c.as_ptr());
            if ptr.is_null() {
                return None;
            }
            let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
            (self.api.free)(ptr as *mut c_void);
            Some(s)
        }
    }

    fn rebuild_audio_filters(&mut self) {
        if self.cur_af_spatial == Some(self.cur_spatial) && self.cur_af_eq == Some(self.cur_eq) {
            return;
        }
        // Persistent, static audio filter graph: ONLY built once (or when SpatialMode/EqPreset toggles),
        // NEVER rebuilt when dragging the volume dial! Live 100%..200% boost updates smoothly
        // in-place via async `af-command all volume <gain>` with zero crackle and zero video stall.
        let mut chain: Vec<String> = Vec::new();
        match self.cur_eq {
            EqPreset::Flat => {}
            EqPreset::BassBoost => {
                chain.push("bass=g=6.5:f=95:w=0.6".to_string());
                chain.push("treble=g=1.5:f=8000".to_string());
            }
            EqPreset::Vocal => {
                chain.push("equalizer=f=220:t=q:w=1.2:g=-2.5".to_string());
                chain.push("equalizer=f=2400:t=q:w=1.0:g=4.5".to_string());
                chain.push("equalizer=f=4800:t=q:w=1.2:g=2.5".to_string());
            }
            EqPreset::Cinema => {
                chain.push("bass=g=4.5:f=80:w=0.7".to_string());
                chain.push("equalizer=f=1000:t=q:w=1.0:g=-1.5".to_string());
                chain.push("treble=g=3.0:f=7500".to_string());
            }
            EqPreset::Pop => {
                chain.push("bass=g=3.0:f=100:w=0.7".to_string());
                chain.push("equalizer=f=3200:t=q:w=1.2:g=2.5".to_string());
                chain.push("treble=g=3.5:f=10000".to_string());
            }
        }
        match self.cur_spatial {
            SpatialMode::Off => {}
            SpatialMode::Surround => {
                // Wide 3D Surround soundstage with warm room reflections
                chain.push("extrastereo=m=1.45".to_string());
                chain.push("aecho=0.8:0.88:17|29:0.16|0.11".to_string());
            }
            SpatialMode::Audio8D => {
                // Smooth 360° 8D binaural orbit + airy hall reflections
                chain.push("apulsator=mode=sine:hz=0.11:width=1:amount=0.85".to_string());
                chain.push("aecho=0.8:0.88:21|37:0.22|0.15".to_string());
            }
        }
        let boost_t = (self.cur_volume - 1.0).clamp(0.0, 1.0);
        let gain = 10.0f32.powf((boost_t * 12.0) / 20.0);
        chain.push(format!("volume={gain:.4}"));
        chain.push("alimiter=limit=0.95:attack=2:release=140:level=disabled".to_string());

        let af = format!("@vlapr_af:lavfi=[{}]", chain.join(","));
        self.set_prop_str("af", &af);
        self.cur_af_spatial = Some(self.cur_spatial);
        self.cur_af_eq = Some(self.cur_eq);
        self.last_boost_gain = gain;
    }

    fn apply_boost_gain_live(&mut self) {
        if self.cur_af_spatial != Some(self.cur_spatial) || self.cur_af_eq != Some(self.cur_eq) {
            self.rebuild_audio_filters();
            return;
        }
        let boost_t = (self.cur_volume - 1.0).clamp(0.0, 1.0);
        let gain = 10.0f32.powf((boost_t * 12.0) / 20.0);
        if (gain - self.last_boost_gain).abs() < 0.012 {
            return;
        }
        self.last_boost_gain = gain;
        let g = format!("{gain:.4}");
        let _ = self.cmd_async(&["af-command", "all", "volume", &g]);
    }

    pub fn open(&mut self, path: &Path, volume: f32, muted: bool, speed: f64) -> Result<(), String> {
        self.events.ended.store(false, Ordering::Relaxed);
        self.events.error.store(false, Ordering::Relaxed);
        self.events.metadata_ready.store(false, Ordering::Relaxed);
        self.events.seeked.store(false, Ordering::Relaxed);
        self.video_tex = None;
        self.video_size = (0, 0);
        self.has_rendered_frame = false;
        self.eof_notified = false;
        self.force_frame = true;
        self.has_video = false;
        self.duration = 0.0;
        self.position = 0.0;
        self.last_error.clear();

        let raw_in = path.to_string_lossy();
        let is_url = raw_in.starts_with("http://")
            || raw_in.starts_with("https://")
            || raw_in.starts_with("rtsp://")
            || raw_in.starts_with("rtmp://")
            || raw_in.starts_with("mms://");
        let mut raw = if is_url {
            raw_in.into_owned()
        } else {
            let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
            abs.to_string_lossy().into_owned()
        };
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            raw = stripped.to_string();
        }

        self.set_volume(volume);
        if self.cur_af_spatial != Some(self.cur_spatial) {
            self.rebuild_audio_filters();
        }
        self.set_muted(muted);
        self.set_speed(speed);
        self.set_prop_flag("pause", false);

        let rc = self.cmd(&["loadfile", &raw, "replace"]);
        if rc < 0 {
            let msg = unsafe {
                let p = (self.api.error_string)(rc);
                if p.is_null() {
                    format!("mpv error {rc}")
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            self.last_error = msg.clone();
            return Err(msg);
        }
        self.loaded = true;
        self.is_playing = true;
        Ok(())
    }

    pub fn stop(&mut self) {
        if self.loaded {
            let _ = self.cmd(&["stop"]);
        }
        self.loaded = false;
        self.is_playing = false;
        self.has_video = false;
        self.video_tex = None;
        self.video_size = (0, 0);
        self.has_rendered_frame = false;
        self.eof_notified = false;
        self.force_frame = false;
        self.duration = 0.0;
        self.position = 0.0;
    }

    pub fn play(&mut self) {
        if self.loaded {
            if self.eof_notified || self.get_prop_flag("eof-reached").unwrap_or(false) {
                let _ = self.cmd(&["seek", "0", "absolute+keyframes"]);
                self.position = 0.0;
                self.eof_notified = false;
                self.force_frame = true;
            }
            self.set_prop_flag("pause", false);
            self.is_playing = true;
        }
    }

    pub fn pause(&mut self) {
        if self.loaded {
            self.set_prop_flag("pause", true);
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
        let s = format!("{target:.3}");
        let _ = self.cmd_async(&["seek", &s, "absolute+exact"]);
        self.position = target;
        if self.duration <= 0.0 || target < self.duration - 0.1 {
            self.eof_notified = false;
        }
        self.force_frame = true;
    }

    pub fn seek_fast(&mut self, seconds: f64) {
        if !self.loaded {
            return;
        }
        let target = if self.duration > 0.0 {
            seconds.clamp(0.0, self.duration)
        } else {
            seconds.max(0.0)
        };
        let s = format!("{target:.3}");
        let _ = self.cmd_async(&["seek", &s, "absolute+keyframes"]);
        self.position = target;
        if self.duration <= 0.0 || target < self.duration - 0.1 {
            self.eof_notified = false;
        }
        self.force_frame = true;
    }

    pub fn set_volume(&mut self, volume: f32) {
        let v = volume.clamp(0.0, 2.0);
        self.cur_volume = v;
        let base_vol = ((v.min(1.0) * 200.0).round() * 0.5) as f64;
        if (base_vol - self.last_base_vol).abs() >= 0.49 {
            self.last_base_vol = base_vol;
            self.set_prop_double_async("volume", base_vol);
        }
        self.apply_boost_gain_live();
    }

    pub fn set_spatial(&mut self, mode: SpatialMode) {
        if self.cur_spatial != mode {
            self.cur_spatial = mode;
            self.rebuild_audio_filters();
        }
    }

    pub fn set_eq(&mut self, eq: EqPreset) {
        if self.cur_eq != eq {
            self.cur_eq = eq;
            self.rebuild_audio_filters();
        }
    }

    pub fn set_video_rotate(&mut self, degrees: i32) {
        let deg = degrees.rem_euclid(360);
        self.set_prop_str("video-rotate", &deg.to_string());
        self.force_frame = true;
    }

    pub fn set_muted(&self, muted: bool) {
        self.set_prop_flag("mute", muted);
    }

    pub fn set_speed(&self, speed: f64) {
        self.set_prop_double_async("speed", speed.clamp(0.25, 4.0));
    }

    pub fn set_external_sub_active(&self, has_external_sub: bool) {
        // When user loads an external .srt/.ass handled by our DirectWrite Arabic renderer,
        // silence mpv's built-in subtitle renderer so subtitles never double-render;
        // otherwise let mpv automatically render embedded MKV/MP4/ASS subtitles via libass!
        self.set_prop_str("sid", if has_external_sub { "no" } else { "auto" });
    }

    pub fn set_sub_delay(&self, secs: f64) {
        self.set_prop_double("sub-delay", secs);
    }

    pub fn poll_state(&mut self) {
        if !self.loaded {
            return;
        }
        // Drain all queued mpv events non-blockingly
        loop {
            let ev = unsafe { (self.api.wait_event)(self.handle, 0.0) };
            if ev.is_null() {
                break;
            }
            let id = unsafe { (*ev).event_id };
            if id == MPV_EVENT_NONE {
                break;
            }
            match id {
                MPV_EVENT_FILE_LOADED => {
                    self.events.metadata_ready.store(true, Ordering::Relaxed);
                    self.events.dirty.store(true, Ordering::Relaxed);
                    self.force_frame = true;
                }
                MPV_EVENT_END_FILE => {
                    let data = unsafe { (*ev).data };
                    if !data.is_null() {
                        let ef = unsafe { &*(data as *const MpvEventEndFile) };
                        if ef.reason == MPV_END_FILE_REASON_EOF {
                            self.is_playing = false;
                            if !self.eof_notified {
                                self.eof_notified = true;
                                if self.duration > 0.0 {
                                    self.position = self.duration;
                                }
                                self.events.ended.store(true, Ordering::Relaxed);
                            }
                            self.events.dirty.store(true, Ordering::Relaxed);
                        } else if ef.reason == MPV_END_FILE_REASON_ERROR {
                            self.is_playing = false;
                            let err = unsafe {
                                let p = (self.api.error_string)(ef.error);
                                if p.is_null() {
                                    format!("mpv error {}", ef.error)
                                } else {
                                    CStr::from_ptr(p).to_string_lossy().into_owned()
                                }
                            };
                            self.last_error = err;
                            self.events.error.store(true, Ordering::Relaxed);
                            self.events.dirty.store(true, Ordering::Relaxed);
                        }
                    }
                }
                MPV_EVENT_VIDEO_RECONFIG => {
                    self.video_size = (0, 0);
                    self.force_frame = true;
                }
                MPV_EVENT_SEEK | MPV_EVENT_PLAYBACK_RESTART => {
                    self.force_frame = true;
                    self.events.dirty.store(true, Ordering::Relaxed);
                }
                _ => {}
            }
        }

        if let Some(d) = self.get_prop_double("duration") {
            if d > 0.0 {
                self.duration = d;
            }
        }
        if let Some(pos) = self.get_prop_double("time-pos") {
            if pos >= 0.0 {
                self.position = pos;
            }
        }
        let idle = self.get_prop_flag("idle-active").unwrap_or(false);
        let eof = self.get_prop_flag("eof-reached").unwrap_or(false);
        if eof && !self.eof_notified {
            self.eof_notified = true;
            if self.duration > 0.0 {
                self.position = self.duration;
            }
            self.is_playing = false;
            self.events.ended.store(true, Ordering::Relaxed);
            self.events.dirty.store(true, Ordering::Relaxed);
        } else if !eof && !idle {
            self.eof_notified = false;
        }
        if let Some(paused) = self.get_prop_flag("pause") {
            self.is_playing = !paused && !eof && !idle;
        } else if eof || idle {
            self.is_playing = false;
        }
        let vw = self.get_prop_i64("dwidth").unwrap_or(0);
        let vh = self.get_prop_i64("dheight").unwrap_or(0);
        self.has_video = vw > 0 && vh > 0;
    }

    pub fn last_error_desc(&self) -> String {
        if self.last_error.is_empty() {
            "libmpv error".to_string()
        } else {
            self.last_error.clone()
        }
    }

    pub fn video_texture(&self) -> Option<&ID3D11Texture2D> {
        if self.has_rendered_frame {
            self.video_tex.as_ref()
        } else {
            None
        }
    }

    pub fn has_frame_ready(&self) -> bool {
        self.frame_ready.load(Ordering::Acquire)
    }

    pub fn request_fresh_frame(&mut self) {
        self.force_frame = true;
    }

    pub fn drain_video_tick(&self) {
        unsafe {
            let _ = (self.api.render_update)(self.render_ctx);
        }
        self.frame_ready.store(false, Ordering::Relaxed);
    }

    pub fn transfer_video_frame(
        &mut self,
        d3d_device: &ID3D11Device,
    ) -> (Option<&ID3D11Texture2D>, bool) {
        if !self.loaded {
            return (None, false);
        }
        // Cache native video dimensions once known so we never call blocking mpv_get_property
        // on every frame (only re-queried on open / MPV_EVENT_VIDEO_RECONFIG).
        let (vw, vh) = if self.video_size.0 > 0 && self.video_size.1 > 0 && self.video_tex.is_some() {
            self.video_size
        } else {
            let (max_w, max_h) = self.gpu_tier.max_tex_dims();
            let w = self.get_prop_i64("dwidth").unwrap_or(0).clamp(0, max_w) as u32;
            let h = self.get_prop_i64("dheight").unwrap_or(0).clamp(0, max_h) as u32;
            (w, h)
        };
        if vw == 0 || vh == 0 {
            return (self.video_tex.as_ref(), false);
        }
        self.has_video = true;

        // Allocate or resize texture to match native video display resolution
        if self.video_size != (vw, vh) || self.video_tex.is_none() {
            let desc = if self.use_d3d11 {
                D3D11_TEXTURE2D_DESC {
                    Width: vw,
                    Height: vh,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                }
            } else {
                D3D11_TEXTURE2D_DESC {
                    Width: vw,
                    Height: vh,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DYNAMIC,
                    BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                    CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                    MiscFlags: 0,
                }
            };
            let mut tex: Option<ID3D11Texture2D> = None;
            if unsafe { d3d_device.CreateTexture2D(&desc, None, Some(&mut tex)) }.is_ok() {
                self.video_tex = tex;
                self.video_size = (vw, vh);
                self.has_rendered_frame = false;
                self.force_frame = true;
            } else {
                return (None, false);
            }
        }

        let flags = unsafe { (self.api.render_update)(self.render_ctx) };
        let cb_flag = self.frame_ready.swap(false, Ordering::AcqRel);
        let need_render = (flags & MPV_RENDER_UPDATE_FRAME) != 0 || cb_flag || self.force_frame;
        if !need_render {
            return (self.video_tex.as_ref(), false);
        }

        let mut updated = false;
        if let Some(tex) = self.video_tex.as_ref() {
            let mut block: c_int = 0;
            if self.use_d3d11 {
                unsafe {
                    // Per render_d3d11.h: reset D3D11 pipeline state cleanly before mpv draws
                    self.d3d_ctx.ClearState();
                    let mut fbo = MpvD3d11Fbo { tex: tex.as_raw() };
                    let mut params = [
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_D3D11_FBO,
                            data: &mut fbo as *mut _ as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                            data: &mut block as *mut c_int as *mut c_void,
                        },
                        MpvRenderParam {
                            param_type: MPV_RENDER_PARAM_INVALID,
                            data: std::ptr::null_mut(),
                        },
                    ];
                    if (self.api.render_render)(self.render_ctx, params.as_mut_ptr()) >= 0 {
                        updated = true;
                        self.has_rendered_frame = true;
                        self.force_frame = false;
                    }
                    self.d3d_ctx.ClearState();
                }
            } else {
                unsafe {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    if self
                        .d3d_ctx
                        .Map(tex, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                        .is_ok()
                        && !mapped.pData.is_null()
                    {
                        let mut size = [vw as c_int, vh as c_int];
                        let fmt = CString::new("bgr0").unwrap();
                        let mut stride = mapped.RowPitch as usize;
                        let mut params = [
                            MpvRenderParam {
                                param_type: MPV_RENDER_PARAM_SW_SIZE,
                                data: size.as_mut_ptr() as *mut c_void,
                            },
                            MpvRenderParam {
                                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                                data: fmt.as_ptr() as *mut c_void,
                            },
                            MpvRenderParam {
                                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                                data: &mut stride as *mut usize as *mut c_void,
                            },
                            MpvRenderParam {
                                param_type: MPV_RENDER_PARAM_SW_POINTER,
                                data: mapped.pData,
                            },
                            MpvRenderParam {
                                param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                                data: &mut block as *mut c_int as *mut c_void,
                            },
                            MpvRenderParam {
                                param_type: MPV_RENDER_PARAM_INVALID,
                                data: std::ptr::null_mut(),
                            },
                        ];
                        if (self.api.render_render)(self.render_ctx, params.as_mut_ptr()) >= 0 {
                            updated = true;
                            self.has_rendered_frame = true;
                            self.force_frame = false;
                        }
                        self.d3d_ctx.Unmap(tex, 0);
                    }
                }
            }
        }
        (self.video_tex.as_ref(), updated)
    }

    pub fn video_dimensions(&self) -> (u32, u32) {
        self.video_size
    }

    pub fn audio_tracks(&self) -> Vec<(u32, String, bool)> {
        if !self.loaded {
            return Vec::new();
        }
        let count = self.get_prop_i64("track-list/count").unwrap_or(0).clamp(0, 32) as usize;
        let mut tracks = Vec::new();
        for i in 0..count {
            let kind = self.get_prop_string(&format!("track-list/{i}/type"));
            if kind.as_deref() != Some("audio") {
                continue;
            }
            let id = self.get_prop_i64(&format!("track-list/{i}/id")).unwrap_or(0) as u32;
            let sel = self.get_prop_flag(&format!("track-list/{i}/selected")).unwrap_or(false);
            let title = self.get_prop_string(&format!("track-list/{i}/title"));
            let lang = self.get_prop_string(&format!("track-list/{i}/lang"));
            let label = match (title, lang) {
                (Some(t), Some(l)) if !t.is_empty() && !l.is_empty() => format!("{t} ({})", l.to_uppercase()),
                (Some(t), _) if !t.is_empty() => t,
                (_, Some(l)) if !l.is_empty() => l.to_uppercase(),
                _ => format!("Track {}", tracks.len() + 1),
            };
            tracks.push((id, label, sel));
        }
        tracks
    }

    pub fn select_audio_track(&self, track_id: u32) -> bool {
        if !self.loaded {
            return false;
        }
        self.set_prop_str("aid", &track_id.to_string());
        true
    }

    pub fn chapters(&self) -> Vec<(f64, String)> {
        if !self.loaded {
            return Vec::new();
        }
        let count = self.get_prop_i64("chapter-list/count").unwrap_or(0).clamp(0, 64) as usize;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            if let Some(t) = self.get_prop_double(&format!("chapter-list/{i}/time")) {
                let title = self
                    .get_prop_string(&format!("chapter-list/{i}/title"))
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("Chapter {}", i + 1));
                out.push((t.max(0.0), title));
            }
        }
        out
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        unsafe {
            if !self.render_ctx.is_null() {
                (self.api.render_set_cb)(self.render_ctx, None, std::ptr::null_mut());
                (self.api.render_free)(self.render_ctx);
                self.render_ctx = std::ptr::null_mut();
            }
            if !self.handle.is_null() {
                (self.api.terminate_destroy)(self.handle);
                self.handle = std::ptr::null_mut();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_SDK_VERSION,
    };

    #[test]
    fn diag_mpv_steps() {
        unsafe {
            let mut dev = None;
            let mut ctx = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .expect("d3d11");
            let dev = dev.unwrap();
            let ctx = ctx.unwrap();
            let mut mp = MpvPlayer::try_new(&dev, &ctx, HWND::default(), GpuTier::Eco).expect("MpvPlayer::try_new");
            eprintln!("BACKEND={}", mp.backend_label());
            let vid = Path::new(r"C:\Users\AX\Desktop\Asnoks_Drops\Dolby Atmos 5.1 Surround Sound Test(1080P_HD).mp4");
            mp.open(vid, 1.60, true, 1.0).expect("open");
            for i in 0..15 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                mp.poll_state();
                let (_, ch) = mp.transfer_video_frame(&dev);
                let (vw, vh) = mp.video_dimensions();
                if i % 3 == 0 || ch {
                    eprintln!("t={i} dur={:.2} pos={:.2} playing={} has_vid={} {}x{} ch={} err={}",
                        mp.duration, mp.position, mp.is_playing, mp.has_video, vw, vh, ch, mp.last_error);
                }
            }
            assert!(mp.duration > 10.0, "video failed to load! dur={}", mp.duration);
            let t0 = std::time::Instant::now();
            mp.seek(40.0);
            let mut landed = 0.0;
            let mut frame_ms = 0u128;
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(25));
                mp.poll_state();
                let (_, ch) = mp.transfer_video_frame(&dev);
                if ch && mp.position >= 39.5 {
                    landed = mp.position;
                    frame_ms = t0.elapsed().as_millis();
                    break;
                }
            }
            eprintln!("EXACT_SEEK target=40.00 landed={landed:.2} frame_ms={frame_ms}");
            assert!((landed - 40.0).abs() < 0.8, "exact seek missed 40s! landed={landed:.2}");

            // Verify rapid 50-step volume dial sweep (20% -> 200% -> 50%) causes ZERO video freeze & af-command succeeds!
            let rc_af = mp.cmd(&["af-command", "all", "volume", "2.5000"]);
            let pos_before = mp.position;
            let mut frames_during_sweep = 0u32;
            for step in 0..50 {
                let v = if step < 25 {
                    0.2 + (step as f32 / 25.0) * 1.8
                } else {
                    2.0 - ((step - 25) as f32 / 25.0) * 1.5
                };
                mp.set_volume(v);
                std::thread::sleep(std::time::Duration::from_millis(12));
                mp.poll_state();
                let (_, ch) = mp.transfer_video_frame(&dev);
                if ch {
                    frames_during_sweep += 1;
                }
            }
            let pos_delta = mp.position - pos_before;
            eprintln!("VOL_SWEEP rc_af={rc_af} pos_delta={pos_delta:.2}s frames={frames_during_sweep}");
            assert!(rc_af >= 0, "af-command failed rc={rc_af}");
            assert!(pos_delta > 0.35 && frames_during_sweep >= 8, "video stalled during volume sweep! delta={pos_delta:.2} frames={frames_during_sweep}");

            // Test Hold-to-2x speed transition: 1.0 -> 2.0 -> 1.0 (verify actual mpv speed & real playback rate!)
            mp.set_speed(2.0);
            std::thread::sleep(std::time::Duration::from_millis(200));
            mp.poll_state();
            let sp_fast = mp.get_prop_double("speed").unwrap_or(-1.0);
            let p_fast0 = mp.position;
            std::thread::sleep(std::time::Duration::from_millis(600));
            mp.poll_state();
            let dp_fast = mp.position - p_fast0;

            mp.set_speed(1.0);
            std::thread::sleep(std::time::Duration::from_millis(200));
            mp.poll_state();
            let sp_norm = mp.get_prop_double("speed").unwrap_or(-1.0);
            let p_norm0 = mp.position;
            std::thread::sleep(std::time::Duration::from_millis(800));
            mp.poll_state();
            let dp_norm = mp.position - p_norm0;
            eprintln!("SPEED_TEST fast_prop={sp_fast:.2} dp_fast_600ms={dp_fast:.2}s | norm_prop={sp_norm:.2} dp_norm_800ms={dp_norm:.2}s");
            assert!((sp_fast - 2.0).abs() < 0.05 && (sp_norm - 1.0).abs() < 0.05);
            assert!(dp_norm < 1.05, "mpv stayed fast after set_speed(1.0)! dp_norm={dp_norm:.2}");
        }
    }

    #[test]
    fn probe_video_eof() {
        use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
        use windows::Win32::Graphics::Direct3D11::{
            D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            D3D11_SDK_VERSION,
        };
        unsafe {
            let mut dev = None;
            let mut ctx = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .expect("d3d11");
            let dev = dev.unwrap();
            let ctx = ctx.unwrap();
            let mut mp = MpvPlayer::try_new(&dev, &ctx, HWND::default(), GpuTier::Eco).expect("mpv");

            // Test 1: 3-second short video from start to EOF, then instant replay
            let v1 = Path::new(r"C:\Users\AX\Desktop\Asnoks_Drops\vidgap-com-l.v_thehotshot-7581508462157319455-2.mp4");
            mp.open(v1, 0.8, true, 1.0).expect("open v1");
            eprintln!("=== V1 (3s video) ===");
            let mut got_ended = false;
            for i in 0..38 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                mp.poll_state();
                let (_, ch) = mp.transfer_video_frame(&dev);
                if mp.events.ended.swap(false, Ordering::Relaxed) {
                    got_ended = true;
                    eprintln!("V1 ENDED at t={i} dur={:.2} pos={:.2} playing={} eof={:?} idle={:?}",
                        mp.duration, mp.position, mp.is_playing, mp.get_prop_flag("eof-reached"), mp.get_prop_flag("idle-active"));
                    break;
                }
                if i % 5 == 0 {
                    eprintln!("t={:02} dur={:.2} pos={:.2} playing={} ch={}", i, mp.duration, mp.position, mp.is_playing, ch);
                }
            }
            assert!(got_ended, "V1 never emitted ended!");
            assert!(!mp.is_playing, "V1 stayed playing=true after EOF!");
            assert!((mp.position - mp.duration).abs() < 0.05, "V1 pos didn't reach dur!");

            // Replay V1 instantly! (pump frames like the real UI loop)
            mp.play();
            let mut rep_frames = 0u32;
            for _ in 0..18 {
                std::thread::sleep(std::time::Duration::from_millis(35));
                mp.poll_state();
                let (_, ch_rep) = mp.transfer_video_frame(&dev);
                if ch_rep {
                    rep_frames += 1;
                }
            }
            eprintln!("V1 REPLAY after ~630ms: pos={:.2} playing={} frames={rep_frames}", mp.position, mp.is_playing);
            assert!(mp.is_playing && mp.position > 0.15 && mp.position < 1.5 && rep_frames >= 3, "V1 replay failed! pos={:.2} playing={} frames={rep_frames}", mp.position, mp.is_playing);

            // Test 2: 63s HD video seeked to duration-2.5s -> EOF -> Replay
            let v2 = Path::new(r"C:\Users\AX\Desktop\Asnoks_Drops\Dolby Atmos 5.1 Surround Sound Test(1080P_HD).mp4");
            mp.open(v2, 0.8, true, 1.0).expect("open v2");
            for _ in 0..20 {
                std::thread::sleep(std::time::Duration::from_millis(60));
                mp.poll_state();
                if mp.duration > 10.0 {
                    break;
                }
            }
            let target = (mp.duration - 2.5).max(0.0);
            mp.seek(target);
            let mut got_ended2 = false;
            for i in 0..45 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                mp.poll_state();
                let _ = mp.transfer_video_frame(&dev);
                if mp.events.ended.swap(false, Ordering::Relaxed) {
                    got_ended2 = true;
                    eprintln!("V2 ENDED at t={i} dur={:.2} pos={:.2} playing={} eof={:?} idle={:?}",
                        mp.duration, mp.position, mp.is_playing, mp.get_prop_flag("eof-reached"), mp.get_prop_flag("idle-active"));
                    break;
                }
            }
            assert!(got_ended2, "V2 never emitted ended!");
            assert!(!mp.is_playing, "V2 stayed playing=true after EOF!");
            mp.play();
            let mut rep2_frames = 0u32;
            for _ in 0..18 {
                std::thread::sleep(std::time::Duration::from_millis(35));
                mp.poll_state();
                let (_, ch2) = mp.transfer_video_frame(&dev);
                if ch2 {
                    rep2_frames += 1;
                }
            }
            eprintln!("V2 REPLAY after ~630ms: pos={:.2} playing={} frames={rep2_frames}", mp.position, mp.is_playing);
            assert!(mp.is_playing && mp.position > 0.1 && mp.position < 2.0 && rep2_frames >= 3, "V2 replay failed! pos={:.2} playing={} frames={rep2_frames}", mp.position, mp.is_playing);
        }
    }
}
