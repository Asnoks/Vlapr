use crate::wic_image::DecodedFrame;
use std::ffi::{c_char, c_double, c_int, c_void, CString};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE, HWND};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
};

const THUMB_W: u32 = 160;
const THUMB_H: u32 = 90;

const MPV_EVENT_NONE: c_int = 0;
const MPV_EVENT_FILE_LOADED: c_int = 8;
const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
const MPV_RENDER_PARAM_INVALID: c_int = 0;
const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;

#[repr(C)]
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct MpvEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

type FnCreate = unsafe extern "C" fn() -> *mut c_void;
type FnInit = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnDestroy = unsafe extern "C" fn(*mut c_void);
type FnSetOpt = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;
type FnCmd = unsafe extern "C" fn(*mut c_void, *const *const c_char) -> c_int;
type FnWaitEv = unsafe extern "C" fn(*mut c_void, c_double) -> *mut MpvEvent;
type FnRCreate = unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut MpvRenderParam) -> c_int;
type FnRUpdate = unsafe extern "C" fn(*mut c_void) -> u64;
type FnRRender = unsafe extern "C" fn(*mut c_void, *mut MpvRenderParam) -> c_int;
type FnRFree = unsafe extern "C" fn(*mut c_void);

struct ThumbReq {
    path: String,
    bucket_sec: i32,
}

struct ThumbRes {
    path: String,
    bucket_sec: i32,
    frame: DecodedFrame,
}

pub struct SeekThumbCache {
    tx: Option<Sender<ThumbReq>>,
    rx: Option<Receiver<ThumbRes>>,
    hwnd_raw: isize,
    cur_path: String,
    last_req_bucket: Option<i32>,
    entries: Vec<(i32, DecodedFrame)>,
}

impl SeekThumbCache {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            tx: None,
            rx: None,
            hwnd_raw: hwnd.0 as isize,
            cur_path: String::new(),
            last_req_bucket: None,
            entries: Vec::new(),
        }
    }

    pub fn reset_for_video(&mut self, path: &str) {
        if !self.cur_path.eq_ignore_ascii_case(path) {
            self.cur_path = path.to_string();
            self.entries.clear();
            self.last_req_bucket = None;
        }
    }

    pub fn clear(&mut self) {
        self.cur_path.clear();
        self.entries.clear();
        self.last_req_bucket = None;
    }

    fn ensure_worker(&mut self) {
        if self.tx.is_some() {
            return;
        }
        let (req_tx, req_rx) = mpsc::channel::<ThumbReq>();
        let (res_tx, res_rx) = mpsc::channel::<ThumbRes>();
        let hwnd_raw = self.hwnd_raw;
        let _ = thread::Builder::new()
            .name("vlapr-seekthumb".into())
            .spawn(move || worker_loop(req_rx, res_tx, hwnd_raw));
        self.tx = Some(req_tx);
        self.rx = Some(res_rx);
    }

    pub fn poll_ready(&mut self) -> bool {
        let Some(rx) = self.rx.as_ref() else {
            return false;
        };
        let mut got_any = false;
        while let Ok(res) = rx.try_recv() {
            if !res.path.eq_ignore_ascii_case(&self.cur_path) {
                continue;
            }
            if !self.entries.iter().any(|(b, _)| *b == res.bucket_sec) {
                if self.entries.len() >= 24 {
                    self.entries.remove(0);
                }
                self.entries.push((res.bucket_sec, res.frame));
                got_any = true;
            }
        }
        got_any
    }

    /// Returns a cached thumbnail near `sec` (quantized to 2s buckets), or schedules background extraction.
    pub fn get_or_request(&mut self, path: &str, sec: f64) -> Option<&DecodedFrame> {
        if path.starts_with("http://") || path.starts_with("https://") || path.starts_with("rtsp://") {
            return None;
        }
        self.reset_for_video(path);
        let bucket = ((sec / 2.0).round() as i32) * 2;
        if let Some(pos) = self.entries.iter().position(|(b, _)| *b == bucket) {
            return Some(&self.entries[pos].1);
        }
        if self.last_req_bucket != Some(bucket) {
            self.last_req_bucket = Some(bucket);
            self.ensure_worker();
            if let Some(tx) = self.tx.as_ref() {
                let _ = tx.send(ThumbReq {
                    path: path.to_string(),
                    bucket_sec: bucket,
                });
            }
        }
        // Return closest cached neighbor (within 6s) while exact bucket decodes
        self.entries
            .iter()
            .filter(|(b, _)| (*b - bucket).abs() <= 6)
            .min_by_key(|(b, _)| (*b - bucket).abs())
            .map(|(_, f)| f)
    }
}

fn load_mpv_mod() -> Option<HMODULE> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let p = exe_dir.join("libmpv-2.dll");
    if !p.exists() {
        return None;
    }
    let wide: Vec<u16> = p.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        LoadLibraryExW(
            PCWSTR(wide.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
        .ok()
        .filter(|m| !m.is_invalid())
    }
}

fn worker_loop(req_rx: Receiver<ThumbReq>, res_tx: Sender<ThumbRes>, hwnd_raw: isize) {
    let Some(module) = load_mpv_mod() else {
        return;
    };
    unsafe {
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let Some(p) = GetProcAddress(module, PCSTR(concat!($name, "\0").as_ptr())) else {
                    let _ = FreeLibrary(module);
                    return;
                };
                std::mem::transmute::<_, $ty>(p)
            }};
        }
        let f_create = sym!("mpv_create", FnCreate);
        let f_init = sym!("mpv_initialize", FnInit);
        let f_destroy = sym!("mpv_terminate_destroy", FnDestroy);
        let f_opt = sym!("mpv_set_option_string", FnSetOpt);
        let f_cmd = sym!("mpv_command", FnCmd);
        let f_wait = sym!("mpv_wait_event", FnWaitEv);
        let f_rcreate = sym!("mpv_render_context_create", FnRCreate);
        let f_rupdate = sym!("mpv_render_context_update", FnRUpdate);
        let f_rrender = sym!("mpv_render_context_render", FnRRender);
        let f_rfree = sym!("mpv_render_context_free", FnRFree);

        let handle = f_create();
        if handle.is_null() {
            let _ = FreeLibrary(module);
            return;
        }
        let set_opt = |k: &str, v: &str| {
            if let (Ok(ck), Ok(cv)) = (CString::new(k), CString::new(v)) {
                f_opt(handle, ck.as_ptr(), cv.as_ptr());
            }
        };
        set_opt("vo", "libmpv");
        set_opt("ao", "null");
        set_opt("aid", "no");
        set_opt("sid", "no");
        set_opt("hwdec", "no");
        set_opt("pause", "yes");
        set_opt("idle", "yes");
        set_opt("hr-seek", "no");
        set_opt("sws-fast", "yes");
        set_opt("vd-lavc-threads", "2");
        set_opt("demuxer-max-bytes", "8MiB");
        set_opt("config", "no");
        set_opt("ytdl", "no");

        if f_init(handle) < 0 {
            f_destroy(handle);
            let _ = FreeLibrary(module);
            return;
        }

        let api_sw = CString::new("sw").unwrap();
        let mut rctx: *mut c_void = std::ptr::null_mut();
        let mut rparams = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_sw.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: std::ptr::null_mut(),
            },
        ];
        if f_rcreate(&mut rctx, handle, rparams.as_mut_ptr()) < 0 || rctx.is_null() {
            f_destroy(handle);
            let _ = FreeLibrary(module);
            return;
        }

        let run_cmd = |args: &[&str]| {
            let cs: Vec<CString> = args.iter().filter_map(|s| CString::new(*s).ok()).collect();
            let mut ptrs: Vec<*const c_char> = cs.iter().map(|c| c.as_ptr()).collect();
            ptrs.push(std::ptr::null());
            f_cmd(handle, ptrs.as_ptr())
        };

        let mut loaded_path = String::new();
        let mut pixels = vec![0u8; (THUMB_W * THUMB_H * 4) as usize];
        let fmt = CString::new("bgr0").unwrap();

        while let Ok(mut req) = req_rx.recv() {
            // Drain queue to always decode ONLY the latest hovered timestamp
            while let Ok(newer) = req_rx.try_recv() {
                req = newer;
            }
            if !loaded_path.eq_ignore_ascii_case(&req.path) {
                loaded_path = req.path.clone();
                run_cmd(&["loadfile", &loaded_path, "replace"]);
                for _ in 0..40 {
                    let ev = f_wait(handle, 0.03);
                    if !ev.is_null() && (*ev).event_id == MPV_EVENT_FILE_LOADED {
                        break;
                    }
                }
            }
            let sec_s = format!("{}", req.bucket_sec.max(0));
            run_cmd(&["seek", &sec_s, "absolute+keyframes"]);
            for _ in 0..25 {
                let ev = f_wait(handle, 0.02);
                if ev.is_null() || (*ev).event_id == MPV_EVENT_NONE {
                    if (f_rupdate(rctx) & 1) != 0 {
                        break;
                    }
                    continue;
                }
                if (*ev).event_id == MPV_EVENT_PLAYBACK_RESTART {
                    break;
                }
            }
            let _ = f_rupdate(rctx);
            let mut size = [THUMB_W as c_int, THUMB_H as c_int];
            let mut stride = (THUMB_W * 4) as usize;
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
                    data: pixels.as_mut_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: std::ptr::null_mut(),
                },
            ];
            if f_rrender(rctx, params.as_mut_ptr()) >= 0 {
                // Ensure opaque alpha (bgr0 -> premultiplied BGRA)
                for chunk in pixels.chunks_exact_mut(4) {
                    chunk[3] = 255;
                }
                let frame = DecodedFrame {
                    width: THUMB_W,
                    height: THUMB_H,
                    pixels: pixels.clone(),
                    delay_ms: 0,
                };
                if res_tx
                    .send(ThumbRes {
                        path: req.path,
                        bucket_sec: req.bucket_sec,
                        frame,
                    })
                    .is_ok()
                {
                    let _ = InvalidateRect(HWND(hwnd_raw as *mut c_void), None, false);
                }
            }
        }

        f_rfree(rctx);
        f_destroy(handle);
        let _ = FreeLibrary(module);
    }
}
