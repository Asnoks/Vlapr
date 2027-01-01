#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod cover_art;
mod media_player;
mod media_types;
mod mpv_player;
mod renderer;
mod seek_thumb;
mod smtc;
mod subtitle;
mod theme;
mod updater;
mod visualizer;
mod wic_image;
mod win_dialogs;

use app::{App, PendingCommand};
use std::cell::RefCell;
use std::path::PathBuf;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, IsZoomed, LoadCursorW,
    LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, SendMessageW, SetTimer, ShowWindow,
    TranslateMessage, CREATESTRUCTW, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW,
    MSG, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE,
    WM_NCLBUTTONDOWN, WM_NCHITTEST, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSW, WS_CLIPCHILDREN,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, MINMAXINFO,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, PAINTSTRUCT};

const TIMER_ID: usize = 1;
fn detect_timer_interval_ms() -> u32 {
    unsafe {
        let mut dm = windows::Win32::Graphics::Gdi::DEVMODEW {
            dmSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::DEVMODEW>() as u16,
            ..Default::default()
        };
        if windows::Win32::Graphics::Gdi::EnumDisplaySettingsW(
            PCWSTR::null(),
            windows::Win32::Graphics::Gdi::ENUM_CURRENT_SETTINGS,
            &mut dm,
        )
        .as_bool()
            && dm.dmDisplayFrequency >= 100
        {
            // High-refresh display (120/144/165/240Hz): 4ms pacing unlocks full native refresh rate.
            return 4;
        }
    }
    // Standard 60/75Hz display: 8ms pacing catches every 24/30/60fps VSync with minimal CPU wakeups.
    8
}
const WM_COPYDATA_MSG: u32 = 0x004A;
const WM_NCPAINT_MSG: u32 = 0x0085;
const WM_NCACTIVATE_MSG: u32 = 0x0086;
const WM_ACTIVATE_MSG: u32 = 0x0006;
const WM_RBUTTONUP_MSG: u32 = 0x0205;
const WM_SETCURSOR_MSG: u32 = 0x0020;
const WM_COMMAND_MSG: u32 = 0x0111;
const WM_ENTERSIZEMOVE_MSG: u32 = 0x0231;
const WM_EXITSIZEMOVE_MSG: u32 = 0x0232;
const WM_HOTKEY_MSG: u32 = 0x0312;
const WM_APPCOMMAND_MSG: u32 = 0x0319;
const THBN_CLICKED_HIWORD: usize = 0x1800;
const HK_MEDIA_PLAY_PAUSE: i32 = 101;
const HK_MEDIA_NEXT: i32 = 102;
const HK_MEDIA_PREV: i32 = 103;
const HK_MEDIA_STOP: i32 = 104;
const COPYDATA_MAGIC: usize = 0x564C_4150; // "VLAP"
const COPYDATA_MAGIC_SELECTION: usize = 0x564C_5345; // "VLSE"

#[repr(C)]
struct CopyDataStruct {
    dw_data: usize,
    cb_data: u32,
    lp_data: *mut core::ffi::c_void,
}

struct EnumSearch {
    target_kind: usize,
    require_unpinned: bool,
    exact_match: Option<HWND>,
    home_match: Option<HWND>,
}

unsafe extern "system" fn enum_find_vlapr(hwnd: HWND, lparam: LPARAM) -> windows::Win32::Foundation::BOOL {
    use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetPropW, IsWindowVisible};
    let search = &mut *(lparam.0 as *mut EnumSearch);
    if !IsWindowVisible(hwnd).as_bool() {
        return true.into();
    }
    let mut cls = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut cls);
    if len <= 0 {
        return true.into();
    }
    let name = String::from_utf16_lossy(&cls[..len as usize]);
    if name != "vlapr_main_window" {
        return true.into();
    }
    let kind_val = GetPropW(hwnd, w!("vlapr_kind")).0 as usize;
    let pinned = GetPropW(hwnd, w!("vlapr_pinned")).0 as usize != 0;

    if kind_val == search.target_kind && (!search.require_unpinned || !pinned) {
        search.exact_match = Some(hwnd);
        return false.into();
    }
    if kind_val == app::PROP_KIND_VAL_HOME && !pinned && search.home_match.is_none() {
        search.home_match = Some(hwnd);
    }
    true.into()
}

fn try_forward_to_existing(args: &[PathBuf], is_selection: bool) -> bool {
    let first_kind = args.iter().find_map(|p| media_types::classify_path(p));
    let Some(kind) = first_kind else {
        return false;
    };

    let cfg = config::AppConfig::load();

    let (target_kind, require_unpinned) = if is_selection {
        // Multi-select from Explorer always groups into one shared selection queue
        match kind {
            media_types::MediaKind::Audio => (app::PROP_KIND_VAL_AUDIO, false),
            media_types::MediaKind::Image => (app::PROP_KIND_VAL_IMAGE, false),
            media_types::MediaKind::Video => (app::PROP_KIND_VAL_VIDEO, false),
        }
    } else {
        match kind {
            // Audio ALWAYS shares one window so two songs never play on top of each other.
            media_types::MediaKind::Audio => (app::PROP_KIND_VAL_AUDIO, false),
            media_types::MediaKind::Image => {
                if cfg.image_new_window {
                    return false;
                }
                (app::PROP_KIND_VAL_IMAGE, true)
            }
            media_types::MediaKind::Video => {
                if cfg.video_new_window {
                    return false;
                }
                (app::PROP_KIND_VAL_VIDEO, true)
            }
        }
    };

    unsafe {
        let mut search = EnumSearch {
            target_kind,
            require_unpinned,
            exact_match: None,
            home_match: None,
        };
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(
            Some(enum_find_vlapr),
            LPARAM(&mut search as *mut _ as isize),
        );
        let Some(target) = search.exact_match.or(search.home_match) else {
            return false;
        };

        let payload = args
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        let bytes = payload.as_bytes();
        let cds = CopyDataStruct {
            dw_data: if is_selection { COPYDATA_MAGIC_SELECTION } else { COPYDATA_MAGIC },
            cb_data: bytes.len() as u32,
            lp_data: bytes.as_ptr() as *mut core::ffi::c_void,
        };
        let res = SendMessageW(
            target,
            WM_COPYDATA_MSG,
            WPARAM(0),
            LPARAM(&cds as *const CopyDataStruct as isize),
        );
        if res.0 != 0 {
            if windows::Win32::UI::WindowsAndMessaging::IsIconic(target).as_bool() {
                let _ = ShowWindow(target, SW_RESTORE);
            }
            let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(target);
            return true;
        }
    }
    false
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static TASKBAR_MSG: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static TASKBAR_CTRL: RefCell<Option<win_dialogs::TaskbarThumbControls>> = const { RefCell::new(None) };
}

fn install_panic_log() {
    std::panic::set_hook(Box::new(|info| {
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        let dir = base.join("vlapr");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("crash.log"), format!("{info}\n"));
    }));
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        let app = guard.as_mut()?;
        Some(f(app))
    })
}

fn execute_toggle_fullscreen(hwnd: HWND) {
    let Some(op) = with_app(|app| app.take_fullscreen_op()) else {
        return;
    };
    unsafe {
        use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowLongPtrW, SetWindowPlacement, SetWindowPos, GWL_STYLE, HWND_NOTOPMOST,
            HWND_TOP, SWP_FRAMECHANGED, SWP_NOZORDER, SWP_SHOWWINDOW, WS_VISIBLE,
        };
        if op.enter {
            if op.restore_zoomed {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let fs_style = (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN | WS_SYSMENU | WS_MINIMIZEBOX).0 as isize;
            SetWindowLongPtrW(hwnd, GWL_STYLE, fs_style);
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(mon, &mut mi).as_bool() {
                let mr = mi.rcMonitor;
                let _ = SetWindowPos(
                    hwnd,
                    HWND_TOP,
                    mr.left,
                    mr.top,
                    mr.right - mr.left,
                    mr.bottom - mr.top,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            }
        } else {
            if let Some(st) = op.restore_style {
                SetWindowLongPtrW(hwnd, GWL_STYLE, st);
            }
            if op.restore_zoomed {
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let wr = mi.rcWork;
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_NOTOPMOST,
                        wr.left,
                        wr.top,
                        wr.right - wr.left,
                        wr.bottom - wr.top,
                        SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                    );
                }
                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            } else if let Some(r) = op.restore_rect {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    r.left,
                    r.top,
                    (r.right - r.left).max(480),
                    (r.bottom - r.top).max(360),
                    SWP_NOZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            } else if let Some(mut wp) = op.restore_wp {
                let _ = SetWindowPlacement(hwnd, &mut wp);
            }
        }
    }
    with_app(|app| app.request_repaint());
}

fn run_pending_commands(hwnd: HWND) {
    let cmds = with_app(|app| app.take_pending_commands()).unwrap_or_default();
    for cmd in cmds {
        match cmd {
            PendingCommand::OpenFile { autoplay } => {
                let files = win_dialogs::open_media_files_dialog(hwnd);
                if !files.is_empty() {
                    with_app(|app| app.handle_open_paths(files, autoplay));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::OpenFolder { autoplay } => {
                if let Some(dir) = win_dialogs::pick_folder_dialog(hwnd) {
                    with_app(|app| app.handle_open_paths(vec![dir], autoplay));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::LoadSubtitle => {
                if let Some(sub) = win_dialogs::open_subtitle_dialog(hwnd) {
                    with_app(|app| app.load_subtitle_from_dialog(&sub));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::LibAddFolder => {
                if let Some(dir) = win_dialogs::pick_folder_dialog(hwnd) {
                    with_app(|app| app.add_library_folder(dir));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::ImportM3u => {
                if let Some(path) = win_dialogs::open_m3u_dialog(hwnd) {
                    with_app(|app| app.import_m3u_file(&path));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::ExportM3u => {
                let def_name = with_app(|app| app.active_playlist_name()).unwrap_or_else(|| "playlist".to_string());
                if let Some(path) = win_dialogs::save_m3u_dialog(hwnd, &def_name) {
                    with_app(|app| app.export_m3u_file(&path));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::SaveImageAs => {
                let stem = with_app(|app| app.current_image_stem()).unwrap_or_else(|| "image".to_string());
                if let Some(path) = win_dialogs::save_image_as_dialog(hwnd, &stem) {
                    with_app(|app| app.save_current_image_as(&path));
                }
                unsafe { let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd); }
            }
            PendingCommand::WinMin => unsafe {
                let _ = ShowWindow(hwnd, SW_MINIMIZE);
            },
            PendingCommand::WinMax => unsafe {
                let is_fs = with_app(|app| app.is_fullscreen()).unwrap_or(false);
                if is_fs {
                    execute_toggle_fullscreen(hwnd);
                } else if IsZoomed(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                } else {
                    let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                }
            },
            PendingCommand::WinClose => unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            PendingCommand::ToggleFullscreen => {
                execute_toggle_fullscreen(hwnd);
            }
            PendingCommand::ToggleMini => {
                let is_fs = with_app(|app| app.is_fullscreen()).unwrap_or(false);
                if is_fs {
                    execute_toggle_fullscreen(hwnd);
                }
                with_app(|app| app.toggle_mini_mode());
            }
            PendingCommand::DragCaption => unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
            },
            PendingCommand::OpenDefaultApps => {
                let _ = win_dialogs::register_open_with_current_user();
                win_dialogs::open_windows_default_apps(hwnd);
            }
            PendingCommand::ShowContextMenu => {
                let state = with_app(|app| app.context_menu_state());
                if let Some(st) = state {
                    let choice = win_dialogs::show_context_menu(hwnd, st);
                    with_app(|app| app.handle_context_choice(choice));
                    run_pending_commands(hwnd);
                }
            }
            PendingCommand::SetMediaHotkeys(enable) => unsafe {
                use windows::Win32::UI::Input::KeyboardAndMouse::{
                    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
                };
                const MOD_NOREPEAT: u32 = 0x4000;
                const VK_MEDIA_NEXT_TRACK: u32 = 0xB0;
                const VK_MEDIA_PREV_TRACK: u32 = 0xB1;
                const VK_MEDIA_STOP: u32 = 0xB2;
                const VK_MEDIA_PLAY_PAUSE: u32 = 0xB3;
                if enable {
                    let mods = HOT_KEY_MODIFIERS(MOD_NOREPEAT);
                    let _ = RegisterHotKey(hwnd, HK_MEDIA_PLAY_PAUSE, mods, VK_MEDIA_PLAY_PAUSE);
                    let _ = RegisterHotKey(hwnd, HK_MEDIA_NEXT, mods, VK_MEDIA_NEXT_TRACK);
                    let _ = RegisterHotKey(hwnd, HK_MEDIA_PREV, mods, VK_MEDIA_PREV_TRACK);
                    let _ = RegisterHotKey(hwnd, HK_MEDIA_STOP, mods, VK_MEDIA_STOP);
                } else {
                    let _ = UnregisterHotKey(hwnd, HK_MEDIA_PLAY_PAUSE);
                    let _ = UnregisterHotKey(hwnd, HK_MEDIA_NEXT);
                    let _ = UnregisterHotKey(hwnd, HK_MEDIA_PREV);
                    let _ = UnregisterHotKey(hwnd, HK_MEDIA_STOP);
                }
            },
            PendingCommand::ResizeWindow(tw, th) => unsafe {
                if !IsZoomed(hwnd).as_bool() {
                    let scr_w = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                        windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
                    );
                    let scr_h = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
                        windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
                    );
                    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                    let pw = ((tw as f32) * dpi / 96.0).round() as i32;
                    let ph = ((th as f32) * dpi / 96.0).round() as i32;
                    let px = ((scr_w - pw) / 2).max(0);
                    let py = ((scr_h - ph) / 2).max(0);
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                        hwnd,
                        None,
                        px,
                        py,
                        pw,
                        ph,
                        windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                            | windows::Win32::UI::WindowsAndMessaging::SWP_FRAMECHANGED,
                    );
                }
            },
        }
    }
}

fn harden_dll_search_order() {
    // Restrict implicit DLL loading to the application directory and System32
    // to prevent DLL search-order hijacking when opening files from Downloads/Desktop.
    const LOAD_LIBRARY_SEARCH_APPLICATION_DIR: u32 = 0x0000_0200;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    #[link(name = "kernel32")]
    extern "system" {
        fn SetDefaultDllDirectories(directory_flags: u32) -> i32;
        fn SetDllDirectoryW(path_name: *const u16) -> i32;
    }
    unsafe {
        let _ = SetDefaultDllDirectories(
            LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        let empty = [0u16];
        let _ = SetDllDirectoryW(empty.as_ptr());
    }
}

fn main() {
    harden_dll_search_order();
    install_panic_log();
    if std::env::args().skip(1).any(|a| a == "--register") {
        let _ = win_dialogs::register_open_with_current_user();
        return;
    }
    if std::env::args().skip(1).any(|a| a == "--unregister") {
        win_dialogs::unregister_open_with_current_user();
        return;
    }
    if std::env::args().skip(1).any(|a| a == "--init-prefs") {
        let mut chosen_lang = None;
        let mut chosen_accent = None;
        for arg in std::env::args().skip(1) {
            if let Some(v) = arg.strip_prefix("--lang=") {
                chosen_lang = match v.to_ascii_lowercase().as_str() {
                    "ar" | "arabic" => Some(theme::Language::Ar),
                    "en" | "english" => Some(theme::Language::En),
                    _ => None,
                };
            } else if let Some(v) = arg.strip_prefix("--accent=") {
                chosen_accent = match v.to_ascii_lowercase().as_str() {
                    "coral" => Some(theme::AccentTheme::Coral),
                    "blue" => Some(theme::AccentTheme::Blue),
                    "emerald" => Some(theme::AccentTheme::Emerald),
                    "violet" => Some(theme::AccentTheme::Violet),
                    _ => None,
                };
            }
        }
        config::AppConfig::apply_initial_prefs(chosen_lang, chosen_accent);
        return;
    }
    if std::env::args().skip(1).any(|a| a == "--install") {
        win_dialogs::install_vlapr();
        return;
    }
    if std::env::args().skip(1).any(|a| a == "--uninstall") {
        win_dialogs::uninstall_vlapr();
        return;
    }

    // Collect valid CLI media paths early so we can forward to an existing window before creating one.
    let is_selection = std::env::args().skip(1).any(|a| a == "--selection");
    let cli_args: Vec<PathBuf> = std::env::args_os()
        .skip(1)
        .filter(|a| a != "--selection")
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect();

    // Serialize simultaneous Explorer multi-select launches with a named mutex so Process #1
    // finishes creating its window before Processes #2..N forward their files via WM_COPYDATA.
    let launch_mutex = if !cli_args.is_empty() {
        unsafe {
            windows::Win32::System::Threading::CreateMutexW(
                None,
                false,
                w!("Local\\vlapr_launch_mutex"),
            )
            .ok()
        }
    } else {
        None
    };
    if let Some(m) = launch_mutex {
        unsafe {
            let _ = windows::Win32::System::Threading::WaitForSingleObject(m, 3500);
        }
    }

    if !cli_args.is_empty() && try_forward_to_existing(&cli_args, is_selection) {
        if let Some(m) = launch_mutex {
            unsafe {
                let _ = windows::Win32::System::Threading::ReleaseMutex(m);
                let _ = windows::Win32::Foundation::CloseHandle(m);
            }
        }
        return;
    }

    // Always ensure vlapr is registered in Windows "Open With" automatically (fast check).
    win_dialogs::ensure_open_with_registered();

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let class_name = w!("vlapr_main_window");

        let icon = LoadIconW(hinstance, PCWSTR(1 as *const u16))
            .unwrap_or_else(|_| LoadIconW(None, windows::Win32::UI::WindowsAndMessaging::IDI_APPLICATION).unwrap_or_default());

        let bg_brush = windows::Win32::Graphics::Gdi::CreateSolidBrush(
            windows::Win32::Foundation::COLORREF(0x0014_171B), // #1B1714 in BGR
        );
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: bg_brush,
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let win_w = 1080i32;
        let win_h = 690i32;
        let scr_w = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN,
        );
        let scr_h = windows::Win32::UI::WindowsAndMessaging::GetSystemMetrics(
            windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN,
        );
        let pos_x = ((scr_w - win_w) / 2).max(0);
        let pos_y = ((scr_h - win_h) / 2).max(0);

        let hwnd = CreateWindowExW(
            Default::default(),
            class_name,
            w!("Vlapr"),
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
            pos_x,
            pos_y,
            win_w,
            win_h,
            None,
            None,
            hinstance,
            None,
        )
        .expect("Failed to create vlapr window");

        DragAcceptFiles(hwnd, true);

        // Tell Windows DWM this is a dark-mode window so it never flashes a white backing plate on show/resize.
        if let Ok(dwm) = windows::Win32::System::LibraryLoader::LoadLibraryW(w!("dwmapi.dll")) {
            if let Some(p) = windows::Win32::System::LibraryLoader::GetProcAddress(
                dwm,
                windows::core::s!("DwmSetWindowAttribute"),
            ) {
                let f: unsafe extern "system" fn(HWND, u32, *const core::ffi::c_void, u32) -> i32 =
                    std::mem::transmute(p);
                let dark_val: i32 = 1;
                let _ = f(
                    hwnd,
                    20, // DWMWA_USE_IMMERSIVE_DARK_MODE
                    &dark_val as *const i32 as *const core::ffi::c_void,
                    std::mem::size_of::<i32>() as u32,
                );
            }
            let _ = windows::Win32::Foundation::FreeLibrary(dwm);
        }

        let dpi = GetDpiForWindow(hwnd).max(96) as f32;
        let mut app = App::new(hwnd, dpi).expect("Failed to initialize renderer");

        // Open any media files passed via CLI (Open With / multi-select / drag onto exe)
        if !cli_args.is_empty() {
            if is_selection {
                app.handle_open_selection(cli_args);
            } else {
                app.handle_open_paths_ex(cli_args, true, true);
            }
        } else if app.cfg.open_last_on_start {
            if let Some(last) = app
                .cfg
                .recent
                .iter()
                .map(PathBuf::from)
                .find(|p| p.exists())
            {
                app.handle_open_paths_ex(vec![last], true, true);
            }
        }

        // Apply any initial window sizing (e.g., compact cozy audio window when launched with an MP3!)
        let init_cmds = app.take_pending_commands();
        APP.with(|cell| {
            *cell.borrow_mut() = Some(app);
        });
        for cmd in init_cmds {
            if let PendingCommand::ResizeWindow(tw, th) = cmd {
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let pw = ((tw as f32) * dpi / 96.0).round() as i32;
                let ph = ((th as f32) * dpi / 96.0).round() as i32;
                let px = ((scr_w - pw) / 2).max(0);
                let py = ((scr_h - ph) / 2).max(0);
                let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                    hwnd,
                    None,
                    px,
                    py,
                    pw,
                    ph,
                    windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                        | windows::Win32::UI::WindowsAndMessaging::SWP_FRAMECHANGED,
                );
            }
        }

        // Present our dark #1B1714 UI frame to DXGI *before* ShowWindow so DWM never flashes white
        // while libmpv initializes/decodes the very first video frame.
        with_app(|app| app.render_initial());
        let _ = ShowWindow(hwnd, SW_SHOW);
        // Release the multi-select launch lock ONLY after the window is visible and ready for WM_COPYDATA!
        if let Some(m) = launch_mutex {
            let _ = windows::Win32::System::Threading::ReleaseMutex(m);
            let _ = windows::Win32::Foundation::CloseHandle(m);
        }
        let tb_msg = windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW(w!("TaskbarButtonCreated"));
        TASKBAR_MSG.with(|c| c.set(tb_msg));
        let _ = SetTimer(hwnd, TIMER_ID, detect_timer_interval_ms(), None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        APP.with(|cell| {
            if let Ok(mut guard) = cell.try_borrow_mut() {
                if let Some(mut app) = guard.take() {
                    app.shutdown();
                }
            }
        });

        CoUninitialize();
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
                hwnd,
                windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
            );
            let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
                cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                ..Default::default()
            };
            if windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
                let is_fs = APP.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|a| a.is_fullscreen()))
                        .unwrap_or(false)
                });
                let is_mini = windows::Win32::UI::WindowsAndMessaging::GetPropW(hwnd, w!("vlapr_mini")).0 as usize != 0;
                let area = if is_fs { mi.rcMonitor } else { mi.rcWork };
                mmi.ptMaxPosition.x = area.left - mi.rcMonitor.left;
                mmi.ptMaxPosition.y = area.top - mi.rcMonitor.top;
                mmi.ptMaxSize.x = area.right - area.left;
                mmi.ptMaxSize.y = area.bottom - area.top;
                if is_mini {
                    mmi.ptMinTrackSize.x = 260;
                    mmi.ptMinTrackSize.y = 86;
                } else {
                    mmi.ptMinTrackSize.x = 420;
                    mmi.ptMinTrackSize.y = 280;
                }
            }
            LRESULT(0)
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                let is_fs = APP.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|a| a.is_fullscreen()))
                        .unwrap_or(false)
                });
                if !is_fs && IsZoomed(hwnd).as_bool() {
                    let params = &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::NCCALCSIZE_PARAMS);
                    let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
                        hwnd,
                        windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                    );
                    let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
                        cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
                        params.rgrc[0] = mi.rcWork;
                    }
                }
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_NCPAINT_MSG => LRESULT(0),
        WM_NCACTIVATE_MSG => {
            // lParam = -1 updates internal activation state without letting DefWindowProcW paint
            // the classic white/grey Windows non-client border over our frameless window.
            DefWindowProcW(hwnd, msg, wparam, LPARAM(-1))
        }
        WM_ACTIVATE_MSG => {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCHITTEST => {
            let is_fs = APP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|g| g.as_ref().map(|a| a.is_fullscreen()))
                    .unwrap_or(false)
            });
            if !is_fs && !IsZoomed(hwnd).as_bool() {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut wr = RECT::default();
                let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut wr);
                let border = 7;
                let left = x - wr.left < border;
                let right = wr.right - x < border;
                let top = y - wr.top < border;
                let bottom = wr.bottom - y < border;
                if top && left { return LRESULT(HTTOPLEFT as isize); }
                if top && right { return LRESULT(HTTOPRIGHT as isize); }
                if bottom && left { return LRESULT(HTBOTTOMLEFT as isize); }
                if bottom && right { return LRESULT(HTBOTTOMRIGHT as isize); }
                if left { return LRESULT(HTLEFT as isize); }
                if right { return LRESULT(HTRIGHT as isize); }
                if top { return LRESULT(HTTOP as isize); }
                if bottom { return LRESULT(HTBOTTOM as isize); }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ENTERSIZEMOVE_MSG => {
            with_app(|app| app.set_in_size_move(true));
            LRESULT(0)
        }
        WM_EXITSIZEMOVE_MSG => {
            with_app(|app| app.set_in_size_move(false));
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with_app(|app| app.cancel_drag());
            LRESULT(0)
        }
        WM_SIZE => {
            if wparam.0 != 1 {
                // Ignore SIZE_MINIMIZED (0x0 client size); on restore/resize, present a crisp 1:1 frame
                // immediately so DWM never flashes or stretches a stale backbuffer.
                let pw = (lparam.0 & 0xFFFF) as u32;
                let ph = ((lparam.0 >> 16) & 0xFFFF) as u32;
                if pw > 0 && ph > 0 {
                    let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                    with_app(|app| {
                        app.on_resize(pw, ph, dpi);
                        app.render_immediate();
                    });
                }
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let dpi = (wparam.0 & 0xFFFF) as f32;
            let suggested = &*(lparam.0 as *const RECT);
            let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                windows::Win32::UI::WindowsAndMessaging::SWP_NOZORDER
                    | windows::Win32::UI::WindowsAndMessaging::SWP_NOACTIVATE,
            );
            with_app(|app| {
                app.on_resize(
                    (suggested.right - suggested.left).max(1) as u32,
                    (suggested.bottom - suggested.top).max(1) as u32,
                    dpi,
                );
            });
            LRESULT(0)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            if !windows::Win32::UI::WindowsAndMessaging::IsIconic(hwnd).as_bool() {
                with_app(|app| app.render());
            }
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ID {
                let playing_opt = with_app(|app| {
                    app.tick();
                    app.is_playing_media()
                });
                if let Some(playing) = playing_opt {
                    TASKBAR_CTRL.with(|c| {
                        if let Ok(mut g) = c.try_borrow_mut() {
                            if let Some(ctrl) = g.as_mut() {
                                ctrl.update_playing(playing);
                            }
                        }
                    });
                }
                run_pending_commands(hwnd);
            }
            LRESULT(0)
        }
        WM_SETCURSOR_MSG => {
            let hit_code = (lparam.0 & 0xFFFF) as u32;
            if hit_code == HTCLIENT {
                let hide = APP.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|g| g.as_ref().map(|a| a.should_hide_cursor()))
                        .unwrap_or(false)
                });
                if hide {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(None);
                } else if let Ok(arrow) = LoadCursorW(None, IDC_ARROW) {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(arrow);
                }
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app(|app| app.on_mouse_move(px, py));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app(|app| app.on_mouse_down(px, py));
            run_pending_commands(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app(|app| app.on_mouse_up(px, py));
            LRESULT(0)
        }
        WM_RBUTTONUP_MSG => {
            with_app(|app| app.on_right_click());
            run_pending_commands(hwnd);
            LRESULT(0)
        }
        WM_HOTKEY_MSG => {
            let cmd_id = wparam.0 as i32;
            with_app(|app| app.handle_media_key(cmd_id));
            run_pending_commands(hwnd);
            LRESULT(0)
        }
        WM_APPCOMMAND_MSG => {
            let cmd = ((lparam.0 >> 16) & 0x0FFF) as u32;
            let handled = with_app(|app| app.handle_app_command(cmd)).unwrap_or(false);
            if handled {
                run_pending_commands(hwnd);
                return LRESULT(1);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        smtc::WM_SMTC_CMD => {
            if let Some(kind) = smtc::smtc_button_kind(wparam.0) {
                with_app(|app| app.handle_smtc_button(kind));
                run_pending_commands(hwnd);
            }
            LRESULT(0)
        }
        mpv_player::WM_MPV_UPDATE => {
            with_app(|app| app.on_mpv_frame_ready());
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            with_app(|app| app.on_double_click(px, py));
            run_pending_commands(hwnd);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
            with_app(|app| app.on_wheel(delta));
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u32;
            with_app(|app| app.on_key_down(vk));
            run_pending_commands(hwnd);
            LRESULT(0)
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                with_app(|app| app.on_char(ch));
            }
            LRESULT(0)
        }
        WM_DROPFILES => {
            let hdrop = HDROP(wparam.0 as *mut _);
            let count = DragQueryFileW(hdrop, 0xFFFFFFFF, None);
            let mut paths = Vec::with_capacity(count as usize);
            let mut buf = vec![0u16; 1024];
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, Some(&mut buf));
                if len > 0 {
                    paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])));
                }
            }
            DragFinish(hdrop);
            with_app(|app| app.handle_open_paths(paths, true));
            LRESULT(0)
        }
        WM_COPYDATA_MSG => {
            if lparam.0 != 0 {
                let cds = &*(lparam.0 as *const CopyDataStruct);
                let is_sel = cds.dw_data == COPYDATA_MAGIC_SELECTION;
                if (cds.dw_data == COPYDATA_MAGIC || is_sel) && !cds.lp_data.is_null() && cds.cb_data > 0 {
                    let slice = std::slice::from_raw_parts(cds.lp_data as *const u8, cds.cb_data as usize);
                    if let Ok(text) = std::str::from_utf8(slice) {
                        let paths: Vec<PathBuf> = text
                            .lines()
                            .filter(|l| !l.is_empty())
                            .map(PathBuf::from)
                            .filter(|p| p.exists())
                            .collect();
                        if !paths.is_empty() {
                            if is_sel {
                                with_app(|app| app.handle_open_selection(paths));
                            } else {
                                with_app(|app| app.handle_open_paths_ex(paths, true, true));
                            }
                            run_pending_commands(hwnd);
                            return LRESULT(1);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND_MSG => {
            let hi = (wparam.0 >> 16) & 0xFFFF;
            let lo = (wparam.0 & 0xFFFF) as u32;
            if hi == THBN_CLICKED_HIWORD {
                with_app(|app| app.handle_taskbar_btn(lo));
                run_pending_commands(hwnd);
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DESTROY => {
            TASKBAR_CTRL.with(|c| {
                if let Ok(mut g) = c.try_borrow_mut() {
                    *g = None;
                }
            });
            use windows::Win32::UI::Input::KeyboardAndMouse::UnregisterHotKey;
            let _ = UnregisterHotKey(hwnd, HK_MEDIA_PLAY_PAUSE);
            let _ = UnregisterHotKey(hwnd, HK_MEDIA_NEXT);
            let _ = UnregisterHotKey(hwnd, HK_MEDIA_PREV);
            let _ = UnregisterHotKey(hwnd, HK_MEDIA_STOP);
            let _ = windows::Win32::UI::WindowsAndMessaging::RemovePropW(hwnd, w!("vlapr_kind"));
            let _ = windows::Win32::UI::WindowsAndMessaging::RemovePropW(hwnd, w!("vlapr_pinned"));
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(hwnd, TIMER_ID);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => {
            let tb_msg = TASKBAR_MSG.with(|c| c.get());
            if tb_msg != 0 && msg == tb_msg {
                TASKBAR_CTRL.with(|c| {
                    if let Ok(mut g) = c.try_borrow_mut() {
                        *g = win_dialogs::TaskbarThumbControls::attach(hwnd);
                    }
                });
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

pub fn _keep_createstruct(_: *const CREATESTRUCTW) {}
