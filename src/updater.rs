use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const GITHUB_LATEST_API: &str = "https://api.github.com/repos/Asnoks/Vlapr/releases/latest";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Available {
        version: String,
        download_url: String,
    },
    Downloading {
        version: String,
        percent: u8,
    },
    ReadyToRestart {
        version: String,
        installer_path: PathBuf,
    },
}

pub struct Updater {
    state: Arc<Mutex<UpdateState>>,
    last_error: Arc<Mutex<Option<String>>>,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(UpdateState::Idle)),
            last_error: Arc::new(Mutex::new(None)),
        }
    }

    pub fn state(&self) -> UpdateState {
        self.state
            .lock()
            .map(|g| g.clone())
            .unwrap_or(UpdateState::Idle)
    }

    pub fn take_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|mut g| g.take())
    }

    /// Starts a silent, non-blocking check against GitHub Releases after a short delay.
    pub fn spawn_background_check(&self) {
        let state = Arc::clone(&self.state);
        thread::spawn(move || {
            // Let the UI & playback settle first so startup stays instant.
            thread::sleep(Duration::from_millis(2500));

            let Ok(body) = http_get_bytes(GITHUB_LATEST_API) else {
                return;
            };
            let Ok(json) = serde_json::from_slice::<serde_json::Value>(&body) else {
                return;
            };

            let Some(tag) = json.get("tag_name").and_then(|v| v.as_str()) else {
                return;
            };
            let remote_ver = tag.trim_start_matches(['v', 'V']).trim();
            if !is_newer_version(remote_ver, CURRENT_VERSION) {
                return;
            }

            let Some(assets) = json.get("assets").and_then(|v| v.as_array()) else {
                return;
            };
            let download_url = assets.iter().find_map(|a| {
                let name = a.get("name")?.as_str()?;
                let url = a.get("browser_download_url")?.as_str()?;
                if name.to_ascii_lowercase().ends_with(".exe") {
                    Some(url.to_string())
                } else {
                    None
                }
            });

            if let Some(url) = download_url {
                if let Ok(mut g) = state.lock() {
                    if matches!(*g, UpdateState::Idle) {
                        *g = UpdateState::Available {
                            version: remote_ver.to_string(),
                            download_url: url,
                        };
                    }
                }
            }
        });
    }

    /// Begins downloading the update installer in the background with live progress.
    pub fn start_download(&self) {
        let (version, url) = match self.state() {
            UpdateState::Available {
                version,
                download_url,
            } => (version, download_url),
            _ => return,
        };

        if let Ok(mut g) = self.state.lock() {
            *g = UpdateState::Downloading {
                version: version.clone(),
                percent: 0,
            };
        }

        let state = Arc::clone(&self.state);
        let err_slot = Arc::clone(&self.last_error);

        thread::spawn(move || {
            let dest = std::env::temp_dir().join(format!("Vlapr-Setup-{version}.exe"));
            let res = http_download_to_file(&url, &dest, |pct| {
                if let Ok(mut g) = state.lock() {
                    if let UpdateState::Downloading { percent, .. } = &mut *g {
                        *percent = pct;
                    }
                }
            });

            match res {
                Ok(()) => {
                    if let Ok(mut g) = state.lock() {
                        *g = UpdateState::ReadyToRestart {
                            version,
                            installer_path: dest,
                        };
                    }
                }
                Err(msg) => {
                    let _ = std::fs::remove_file(&dest);
                    if let Ok(mut e) = err_slot.lock() {
                        *e = Some(msg);
                    }
                    if let Ok(mut g) = state.lock() {
                        *g = UpdateState::Available {
                            version,
                            download_url: url,
                        };
                    }
                }
            }
        });
    }

    /// Launches the downloaded installer silently with automatic relaunch.
    /// Returns true if the installer started successfully (caller should then close Vlapr).
    pub fn launch_installer_and_exit(&self) -> bool {
        let installer_path = match self.state() {
            UpdateState::ReadyToRestart { installer_path, .. } => installer_path,
            _ => return false,
        };

        if !installer_path.is_file() {
            return false;
        }

        std::process::Command::new(&installer_path)
            .args([
                "/SILENT",
                "/CLOSEAPPLICATIONS",
                "/VLAPR_RELAUNCH=1",
            ])
            .spawn()
            .is_ok()
    }
}

fn parse_semver(v: &str) -> Option<(u32, u32, u32)> {
    let core = v.split('-').next().unwrap_or(v).trim();
    let mut parts = core.split('.');
    let maj = parts.next()?.parse::<u32>().ok()?;
    let min = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    let pat = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    Some((maj, min, pat))
}

fn is_newer_version(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/* ======================== Native WinHTTP FFI (zero external crates) ======================== */

type HINTERNET = *mut c_void;

const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
const WINHTTP_QUERY_CONTENT_LENGTH: u32 = 5;
const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
const WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS: u32 = 2;

#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        psz_agent: *const u16,
        dw_access_type: u32,
        psz_proxy: *const u16,
        psz_proxy_bypass: *const u16,
        dw_flags: u32,
    ) -> HINTERNET;
    fn WinHttpSetTimeouts(
        h_internet: HINTERNET,
        n_resolve: i32,
        n_connect: i32,
        n_send: i32,
        n_receive: i32,
    ) -> i32;
    fn WinHttpSetOption(
        h_internet: HINTERNET,
        dw_option: u32,
        lp_buffer: *const c_void,
        dw_buffer_length: u32,
    ) -> i32;
    fn WinHttpConnect(
        h_session: HINTERNET,
        pswz_server_name: *const u16,
        n_server_port: u16,
        dw_reserved: u32,
    ) -> HINTERNET;
    fn WinHttpOpenRequest(
        h_connect: HINTERNET,
        pwsz_verb: *const u16,
        pwsz_object_name: *const u16,
        pwsz_version: *const u16,
        pwsz_referrer: *const u16,
        ppwsz_accept_types: *const *const u16,
        dw_flags: u32,
    ) -> HINTERNET;
    fn WinHttpSendRequest(
        h_request: HINTERNET,
        lpsz_headers: *const u16,
        dw_headers_length: u32,
        lp_optional: *const c_void,
        dw_optional_length: u32,
        dw_total_length: u32,
        dw_context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(h_request: HINTERNET, lp_reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        h_request: HINTERNET,
        dw_info_level: u32,
        pwsz_name: *const u16,
        lp_buffer: *mut c_void,
        lpdw_buffer_length: *mut u32,
        lpdw_index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(
        h_request: HINTERNET,
        lp_buffer: *mut c_void,
        dw_number_of_bytes_to_read: u32,
        lpdw_number_of_bytes_read: *mut u32,
    ) -> i32;
    fn WinHttpCloseHandle(h_internet: HINTERNET) -> i32;
}

struct WinHttpHandle(HINTERNET);
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn parse_https_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "Only HTTPS URLs are supported".to_string())?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(443)),
        None => (host_port.to_string(), 443),
    };
    Ok((host, port, path.to_string()))
}

fn open_request(url: &str, timeout_ms: i32) -> Result<(WinHttpHandle, WinHttpHandle, WinHttpHandle, u64), String> {
    let (host, port, path) = parse_https_url(url)?;
    let agent = to_wide(&format!("Vlapr/{CURRENT_VERSION}"));

    unsafe {
        let mut h_session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if h_session.is_null() {
            h_session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
        }
        if h_session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let session = WinHttpHandle(h_session);
        WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms);

        let host_w = to_wide(&host);
        let h_connect = WinHttpConnect(session.0, host_w.as_ptr(), port, 0);
        if h_connect.is_null() {
            return Err("WinHttpConnect failed".to_string());
        }
        let connect = WinHttpHandle(h_connect);

        let verb_w = to_wide("GET");
        let path_w = to_wide(&path);
        let h_request = WinHttpOpenRequest(
            connect.0,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_request.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }
        let request = WinHttpHandle(h_request);

        let policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        WinHttpSetOption(
            request.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &policy as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        let headers_w = to_wide("Accept: application/vnd.github+json\r\n");
        if WinHttpSendRequest(
            request.0,
            headers_w.as_ptr(),
            (headers_w.len() - 1) as u32,
            std::ptr::null(),
            0,
            0,
            0,
        ) == 0
        {
            return Err("WinHttpSendRequest failed".to_string());
        }

        if WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0 {
            return Err("WinHttpReceiveResponse failed".to_string());
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut status_len,
            std::ptr::null_mut(),
        ) == 0
            || status != 200
        {
            return Err(format!("HTTP status {status}"));
        }

        let mut content_len: u32 = 0;
        let mut len_sz = std::mem::size_of::<u32>() as u32;
        let total_bytes = if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut content_len as *mut u32 as *mut c_void,
            &mut len_sz,
            std::ptr::null_mut(),
        ) != 0
        {
            content_len as u64
        } else {
            0
        };

        Ok((session, connect, request, total_bytes))
    }
}

fn http_get_bytes(url: &str) -> Result<Vec<u8>, String> {
    let (_s, _c, req, _) = open_request(url, 8000)?;
    let mut out = Vec::with_capacity(16 * 1024);
    let mut buf = [0u8; 8192];
    loop {
        let mut read = 0u32;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            return Err("Read failed".to_string());
        }
        if read == 0 {
            break;
        }
        out.extend_from_slice(&buf[..read as usize]);
        if out.len() > 2 * 1024 * 1024 {
            return Err("Response too large".to_string());
        }
    }
    Ok(out)
}

fn http_download_to_file<F: Fn(u8)>(url: &str, dest: &PathBuf, on_progress: F) -> Result<(), String> {
    let (_s, _c, req, total) = open_request(url, 25000)?;
    let mut file = File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 32768];
    let mut downloaded: u64 = 0;
    let mut first_two = [0u8; 2];
    let mut have_header = 0usize;

    loop {
        let mut read = 0u32;
        let ok = unsafe {
            WinHttpReadData(
                req.0,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as u32,
                &mut read,
            )
        };
        if ok == 0 {
            return Err("Download interrupted".to_string());
        }
        if read == 0 {
            break;
        }
        let chunk = &buf[..read as usize];
        if have_header < 2 {
            for &b in chunk {
                if have_header < 2 {
                    first_two[have_header] = b;
                    have_header += 1;
                }
            }
        }
        file.write_all(chunk).map_err(|e| e.to_string())?;
        downloaded += read as u64;
        if total > 0 {
            let pct = ((downloaded.saturating_mul(100)) / total).min(99) as u8;
            on_progress(pct);
        }
    }

    file.flush().map_err(|e| e.to_string())?;

    // Sanity check: must be a valid Windows PE executable (> 1 MB, starts with "MZ")
    if downloaded < 1_000_000 || first_two != *b"MZ" {
        return Err("Downloaded file is not a valid installer".to_string());
    }

    on_progress(100);
    Ok(())
}
