use std::path::PathBuf;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CLSCTX_ALL,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
    OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItem, SHChangeNotify, ShellExecuteW,
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SIGDN_FILESYSPATH,
};

pub fn today_key() -> String {
    let st = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
}

pub fn today_parts() -> (u16, u16, u16) {
    let st = unsafe { GetLocalTime() };
    (st.wYear, st.wMonth, st.wDay)
}

pub fn open_media_files_dialog(hwnd: HWND) -> Vec<PathBuf> {
    let mut filter: Vec<u16> = Vec::new();
    let push_pair = |buf: &mut Vec<u16>, label: &str, pattern: &str| {
        buf.extend(label.encode_utf16());
        buf.push(0);
        buf.extend(pattern.encode_utf16());
        buf.push(0);
    };
    push_pair(
        &mut filter,
        "All Media (Video, Audio, Images)",
        "*.mp4;*.m4v;*.mkv;*.avi;*.wmv;*.mov;*.webm;*.mpg;*.mpeg;*.3gp;*.ts;*.mp3;*.wav;*.flac;*.aac;*.m4a;*.wma;*.ogg;*.opus;*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.ico",
    );
    push_pair(
        &mut filter,
        "Videos",
        "*.mp4;*.m4v;*.mkv;*.avi;*.wmv;*.mov;*.webm;*.asf;*.3gp;*.ts;*.mts;*.m2ts;*.mpg;*.mpeg",
    );
    push_pair(
        &mut filter,
        "Audio",
        "*.mp3;*.wav;*.flac;*.aac;*.m4a;*.wma;*.ogg;*.opus;*.aiff;*.mka",
    );
    push_pair(
        &mut filter,
        "Images",
        "*.jpg;*.jpeg;*.png;*.bmp;*.gif;*.webp;*.tif;*.tiff;*.ico;*.jxr;*.heic",
    );
    push_pair(&mut filter, "All Files", "*.*");
    filter.push(0);

    let mut file_buf = vec![0u16; 32768];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_ALLOWMULTISELECT | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn) }.as_bool();
    if !ok {
        return Vec::new();
    }

    parse_multi_select(&file_buf)
}

pub fn open_subtitle_dialog(hwnd: HWND) -> Option<PathBuf> {
    let mut filter: Vec<u16> = Vec::new();
    for s in [
        "Subtitles (*.srt; *.ass; *.ssa; *.vtt)",
        "*.srt;*.ass;*.ssa;*.vtt",
        "All Files (*.*)",
        "*.*",
    ] {
        filter.extend(s.encode_utf16());
        filter.push(0);
    }
    filter.push(0);

    let mut file_buf = vec![0u16; 4096];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    if unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        parse_multi_select(&file_buf).into_iter().next()
    } else {
        None
    }
}

pub fn open_m3u_dialog(hwnd: HWND) -> Option<PathBuf> {
    let mut filter: Vec<u16> = Vec::new();
    for s in ["Playlists (*.m3u; *.m3u8)", "*.m3u;*.m3u8", "All Files (*.*)", "*.*"] {
        filter.extend(s.encode_utf16());
        filter.push(0);
    }
    filter.push(0);

    let mut file_buf = vec![0u16; 4096];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        parse_multi_select(&file_buf).into_iter().next()
    } else {
        None
    }
}

pub fn save_m3u_dialog(hwnd: HWND, default_name: &str) -> Option<PathBuf> {
    let mut filter: Vec<u16> = Vec::new();
    for s in ["M3U8 Playlist (*.m3u8)", "*.m3u8", "M3U Playlist (*.m3u)", "*.m3u"] {
        filter.extend(s.encode_utf16());
        filter.push(0);
    }
    filter.push(0);
    let def_ext: Vec<u16> = "m3u8".encode_utf16().chain(std::iter::once(0)).collect();

    let mut file_buf = vec![0u16; 4096];
    let init_name = format!("{default_name}.m3u8");
    for (dst, src) in file_buf.iter_mut().zip(init_name.encode_utf16()) {
        *dst = src;
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        if end > 0 {
            return Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..end])));
        }
    }
    None
}

pub fn save_image_as_dialog(hwnd: HWND, default_stem: &str) -> Option<PathBuf> {
    let mut filter: Vec<u16> = Vec::new();
    for s in [
        "PNG Image (*.png)",
        "*.png",
        "JPEG Image (*.jpg)",
        "*.jpg",
        "Bitmap Image (*.bmp)",
        "*.bmp",
    ] {
        filter.extend(s.encode_utf16());
        filter.push(0);
    }
    filter.push(0);
    let def_ext: Vec<u16> = "png".encode_utf16().chain(std::iter::once(0)).collect();

    let mut file_buf = vec![0u16; 4096];
    let init_name = format!("{default_stem}.png");
    for (dst, src) in file_buf.iter_mut().zip(init_name.encode_utf16()) {
        *dst = src;
    }
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrDefExt: PCWSTR(def_ext.as_ptr()),
        Flags: OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        if end > 0 {
            let mut path = PathBuf::from(String::from_utf16_lossy(&file_buf[..end]));
            if path.extension().is_none() {
                let ext = match ofn.nFilterIndex {
                    2 => "jpg",
                    3 => "bmp",
                    _ => "png",
                };
                path.set_extension(ext);
            }
            return Some(path);
        }
    }
    None
}

pub fn pick_folder_dialog(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let mut opts = dialog.GetOptions().ok()?;
        opts |= FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM;
        let _ = dialog.SetOptions(opts);
        let _ = dialog.SetTitle(w!("Vlapr"));
        if dialog.Show(hwnd).is_err() {
            return None;
        }
        let item: IShellItem = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let len = (0..).take_while(|&i| *pwstr.0.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(pwstr.0, len));
        CoTaskMemFree(Some(pwstr.0 as *const _));
        Some(PathBuf::from(s))
    }
}

fn parse_multi_select(buf: &[u16]) -> Vec<PathBuf> {
    let mut parts = Vec::new();
    let mut start = 0;
    while start < buf.len() {
        if buf[start] == 0 {
            break;
        }
        let mut end = start;
        while end < buf.len() && buf[end] != 0 {
            end += 1;
        }
        parts.push(String::from_utf16_lossy(&buf[start..end]));
        start = end + 1;
    }
    if parts.is_empty() {
        Vec::new()
    } else if parts.len() == 1 {
        vec![PathBuf::from(&parts[0])]
    } else {
        let dir = PathBuf::from(&parts[0]);
        parts[1..].iter().map(|name| dir.join(name)).collect()
    }
}

pub fn open_windows_default_apps(hwnd: HWND) {
    unsafe {
        let _ = ShellExecuteW(
            hwnd,
            w!("open"),
            w!("ms-settings:defaultapps"),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

pub fn ensure_open_with_registered() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let expected = format!("\"{}\" \"%1\"", exe.to_string_lossy());
    let ok_open = get_hkcu_sz(r"Software\Classes\Applications\vlapr.exe\shell\open\command")
        .map(|c| c.eq_ignore_ascii_case(&expected))
        .unwrap_or(false);
    let ok_multi = get_hkcu_sz_named(r"Software\Classes\vlapr.Audio\shell\open", "MultiSelectModel")
        .map(|v| v.eq_ignore_ascii_case("Player"))
        .unwrap_or(false);
    let ok_name = get_hkcu_sz_named(r"Software\Classes\Applications\vlapr.exe", "FriendlyAppName")
        .map(|v| v == "Vlapr")
        .unwrap_or(false);
    if ok_open && ok_multi && ok_name {
        return;
    }
    let _ = register_open_with_current_user();
}

fn get_hkcu_sz(subkey: &str) -> Option<String> {
    get_hkcu_sz_named(subkey, "")
}

fn get_hkcu_sz_named(subkey: &str, value_name: &str) -> Option<String> {
    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
    let val_ptr = if value_name.is_empty() {
        PCWSTR::null()
    } else {
        PCWSTR(val_w.as_ptr())
    };
    let mut buf = [0u16; 1024];
    let mut cb = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            val_ptr,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut cb),
        )
    };
    if status.0 != 0 || cb < 2 {
        return None;
    }
    let chars = (cb as usize / 2).saturating_sub(1);
    Some(String::from_utf16_lossy(&buf[..chars]))
}

pub fn register_open_with_current_user() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe_str = exe.to_string_lossy().into_owned();
    register_open_with_for_exe(&exe_str)
}

pub fn register_open_with_for_exe(exe_str: &str) -> bool {
    let cmd_str = format!("\"{exe_str}\" \"%1\"");
    // Reference the embedded 7-size PE RT_GROUP_ICON directly inside vlapr.exe
    // so Windows 10/11 Open With dialog always renders the icon reliably.
    let icon_str = format!("\"{exe_str}\",0");

    // 1) Applications\vlapr.exe (classic Open With entry)
    let ok1 = set_hkcu_sz(
        r"Software\Classes\Applications\vlapr.exe\shell\open\command",
        None,
        &cmd_str,
    );
    let ok2 = set_hkcu_sz(
        r"Software\Classes\Applications\vlapr.exe\DefaultIcon",
        None,
        &icon_str,
    );
    let _ = set_hkcu_sz(
        r"Software\Classes\Applications\vlapr.exe\shell\open",
        Some("Icon"),
        &icon_str,
    );
    let ok3 = set_hkcu_sz(
        r"Software\Classes\Applications\vlapr.exe",
        Some("FriendlyAppName"),
        "Vlapr",
    );
    let _ = set_hkcu_sz(
        r"Software\Classes\Applications\vlapr.exe\shell\open",
        Some("FriendlyAppName"),
        "Vlapr",
    );
    let _ = set_hkcu_sz(
        r"Software\Classes\Applications\vlapr.exe\shell\open",
        Some("MultiSelectModel"),
        "Player",
    );

    // 2) Typed ProgIds for Windows 10/11 Default Apps & native "Open" (including multi-select!)
    for (progid, label) in [
        ("vlapr.Video", "Vlapr Video"),
        ("vlapr.Audio", "Vlapr Audio"),
        ("vlapr.Image", "Vlapr Image"),
    ] {
        let base = format!(r"Software\Classes\{progid}");
        let _ = set_hkcu_sz(&base, None, label);
        let _ = set_hkcu_sz(&base, Some("FriendlyTypeName"), label);
        let _ = set_hkcu_sz(&format!(r"{base}\DefaultIcon"), None, &icon_str);
        let _ = set_hkcu_sz(&format!(r"{base}\shell\open"), Some("Icon"), &icon_str);
        let _ = set_hkcu_sz(&format!(r"{base}\shell\open"), Some("MultiSelectModel"), "Player");
        let _ = set_hkcu_sz(&format!(r"{base}\shell\open\command"), None, &cmd_str);
    }

    // 3) Capabilities + RegisteredApplications (Windows Settings -> Default Apps)
    let cap_key = r"Software\vlapr\Capabilities";
    let _ = set_hkcu_sz(cap_key, Some("ApplicationName"), "Vlapr");
    let _ = set_hkcu_sz(cap_key, Some("ApplicationIcon"), &icon_str);
    let _ = set_hkcu_sz(
        cap_key,
        Some("ApplicationDescription"),
        "Vlapr - Ultra-lightweight Rust media player for video, audio, and images",
    );
    let _ = set_hkcu_sz(
        r"Software\RegisteredApplications",
        Some("vlapr"),
        r"Software\vlapr\Capabilities",
    );

    let assoc_key = r"Software\vlapr\Capabilities\FileAssociations";
    let supported_key = r"Software\Classes\Applications\vlapr.exe\SupportedTypes";

    let video_exts = [
        ".mp4", ".m4v", ".mkv", ".avi", ".wmv", ".mov", ".webm", ".asf", ".3gp", ".3g2", ".ts",
        ".mts", ".m2ts", ".mpg", ".mpeg", ".flv", ".ogv",
    ];
    let audio_exts = [
        ".mp3", ".wav", ".flac", ".aac", ".m4a", ".wma", ".ogg", ".opus", ".aiff", ".aif", ".mka",
        ".ac3",
    ];
    let image_exts = [
        ".jpg", ".jpeg", ".png", ".bmp", ".gif", ".webp", ".tif", ".tiff", ".ico", ".jxr", ".heic",
        ".heif", ".avif",
    ];

    for (exts, progid) in [
        (&video_exts[..], "vlapr.Video"),
        (&audio_exts[..], "vlapr.Audio"),
        (&image_exts[..], "vlapr.Image"),
    ] {
        for &ext in exts {
            let _ = set_hkcu_sz(&format!(r"Software\Classes\{ext}\OpenWithList\vlapr.exe"), None, "");
            let _ = set_hkcu_sz(&format!(r"Software\Classes\{ext}\OpenWithProgids"), Some(progid), "");
            let _ = set_hkcu_sz(supported_key, Some(ext), "");
            let _ = set_hkcu_sz(assoc_key, Some(ext), progid);
        }
    }

    // Clean up any legacy extra right-click verb so only the native "Open" menu item appears
    for kind_key in ["audio", "video", "image"] {
        delete_hkcu_tree(&format!(
            r"Software\Classes\SystemFileAssociations\{kind_key}\shell\vlapr.play"
        ));
    }

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }

    ok1 && ok2 && ok3
}

fn set_hkcu_dword(subkey: &str, value_name: &str, val: u32) -> bool {
    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Vec<u16> = value_name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    let created = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if created.0 != 0 {
        return false;
    }
    let bytes = val.to_le_bytes();
    let res = unsafe {
        RegSetValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
            0,
            windows::Win32::System::Registry::REG_DWORD,
            Some(&bytes),
        )
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    res.0 == 0
}

fn delete_hkcu_tree(subkey: &str) {
    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = windows::Win32::System::Registry::RegDeleteTreeW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
        );
    }
}

fn show_info_box(title: &str, msg: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let m: Vec<u16> = msg.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(HWND::default(), PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONINFORMATION);
    }
}

pub fn install_vlapr() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let Ok(cur_exe) = std::env::current_exe() else {
        return;
    };
    let local_app = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| cur_exe.parent().unwrap_or(std::path::Path::new(".")).to_path_buf());
    let install_dir = local_app.join("vlapr");
    let _ = std::fs::create_dir_all(&install_dir);
    let target_exe = install_dir.join("vlapr.exe");

    let cur_norm = cur_exe.to_string_lossy().to_ascii_lowercase();
    let tgt_norm = target_exe.to_string_lossy().to_ascii_lowercase();
    if cur_norm != tgt_norm {
        let _ = std::fs::copy(&cur_exe, &target_exe);
        // Also bundle libmpv-2.dll + vulkan-1.dll beside installed vlapr.exe if present
        if let Some(src_dir) = cur_exe.parent() {
            for dll in ["libmpv-2.dll", "vulkan-1.dll"] {
                let src_dll = src_dir.join(dll);
                if src_dll.exists() {
                    let _ = std::fs::copy(&src_dll, install_dir.join(dll));
                }
            }
        }
    }
    let final_exe = if target_exe.exists() { target_exe } else { cur_exe };
    let exe_str = final_exe.to_string_lossy().into_owned();
    let dir_str = final_exe
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    // 1) Register Open With + Default Apps pointing to installed binary
    register_open_with_for_exe(&exe_str);

    // 2) Add to Windows Apps & Features (HKCU Uninstall)
    let uninst_key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\vlapr";
    let _ = set_hkcu_sz(uninst_key, Some("DisplayName"), "Vlapr Media Player");
    let _ = set_hkcu_sz(uninst_key, Some("DisplayVersion"), env!("CARGO_PKG_VERSION"));
    let _ = set_hkcu_sz(uninst_key, Some("Publisher"), "Vlapr");
    let _ = set_hkcu_sz(uninst_key, Some("DisplayIcon"), &format!("\"{exe_str}\",0"));
    let _ = set_hkcu_sz(uninst_key, Some("InstallLocation"), &dir_str);
    let _ = set_hkcu_sz(uninst_key, Some("UninstallString"), &format!("\"{exe_str}\" --uninstall"));
    let _ = set_hkcu_dword(uninst_key, "EstimatedSize", 1024);
    let _ = set_hkcu_dword(uninst_key, "NoModify", 1);
    let _ = set_hkcu_dword(uninst_key, "NoRepair", 1);

    // 3) Create Start Menu shortcut
    if let Ok(appdata) = std::env::var("APPDATA") {
        let old_lnk = PathBuf::from(&appdata)
            .join(r"Microsoft\Windows\Start Menu\Programs\vlapr.lnk");
        let _ = std::fs::remove_file(old_lnk);
        let lnk = PathBuf::from(appdata)
            .join(r"Microsoft\Windows\Start Menu\Programs\Vlapr.lnk");
        let ps = format!(
            "$ws=New-Object -ComObject WScript.Shell;$s=$ws.CreateShortcut('{}');$s.TargetPath='{}';$s.WorkingDirectory='{}';$s.IconLocation='{},0';$s.Save()",
            lnk.to_string_lossy().replace('\'', "''"),
            exe_str.replace('\'', "''"),
            dir_str.replace('\'', "''"),
            exe_str.replace('\'', "''"),
        );
        let _ = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }

    show_info_box(
        "Vlapr",
        &format!(
            "تم تثبيت Vlapr بنجاح!\nInstalled successfully to:\n{exe_str}\n\n• Start Menu shortcut created\n• Open With & Apps & Features registered"
        ),
    );
}

pub fn unregister_open_with_current_user() {
    delete_hkcu_tree(r"Software\Classes\Applications\vlapr.exe");
    delete_hkcu_tree(r"Software\Classes\vlapr.Video");
    delete_hkcu_tree(r"Software\Classes\vlapr.Audio");
    delete_hkcu_tree(r"Software\Classes\vlapr.Image");
    delete_hkcu_tree(r"Software\Classes\SystemFileAssociations\audio\shell\vlapr.play");
    delete_hkcu_tree(r"Software\Classes\SystemFileAssociations\video\shell\vlapr.play");
    delete_hkcu_tree(r"Software\Classes\SystemFileAssociations\image\shell\vlapr.play");
    delete_hkcu_tree(r"Software\vlapr");

    // Remove RegisteredApplications\vlapr value cleanly
    let reg_sub: Vec<u16> = r"Software\RegisteredApplications"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val_name: Vec<u16> = "vlapr".encode_utf16().chain(std::iter::once(0)).collect();
    let mut hkey = HKEY::default();
    if unsafe {
        windows::Win32::System::Registry::RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(reg_sub.as_ptr()),
            0,
            KEY_WRITE,
            &mut hkey,
        )
    }
    .0 == 0
    {
        unsafe {
            let _ = windows::Win32::System::Registry::RegDeleteValueW(hkey, PCWSTR(val_name.as_ptr()));
            let _ = RegCloseKey(hkey);
        }
    }

    let all_exts = [
        (".mp4", "vlapr.Video"), (".m4v", "vlapr.Video"), (".mkv", "vlapr.Video"),
        (".avi", "vlapr.Video"), (".wmv", "vlapr.Video"), (".mov", "vlapr.Video"),
        (".webm", "vlapr.Video"), (".asf", "vlapr.Video"), (".3gp", "vlapr.Video"),
        (".3g2", "vlapr.Video"), (".ts", "vlapr.Video"), (".mts", "vlapr.Video"),
        (".m2ts", "vlapr.Video"), (".mpg", "vlapr.Video"), (".mpeg", "vlapr.Video"),
        (".flv", "vlapr.Video"), (".ogv", "vlapr.Video"),
        (".mp3", "vlapr.Audio"), (".wav", "vlapr.Audio"), (".flac", "vlapr.Audio"),
        (".aac", "vlapr.Audio"), (".m4a", "vlapr.Audio"), (".wma", "vlapr.Audio"),
        (".ogg", "vlapr.Audio"), (".opus", "vlapr.Audio"), (".aiff", "vlapr.Audio"),
        (".aif", "vlapr.Audio"), (".mka", "vlapr.Audio"), (".ac3", "vlapr.Audio"),
        (".jpg", "vlapr.Image"), (".jpeg", "vlapr.Image"), (".png", "vlapr.Image"),
        (".bmp", "vlapr.Image"), (".gif", "vlapr.Image"), (".webp", "vlapr.Image"),
        (".tif", "vlapr.Image"), (".tiff", "vlapr.Image"), (".ico", "vlapr.Image"),
        (".jxr", "vlapr.Image"), (".heic", "vlapr.Image"), (".heif", "vlapr.Image"),
        (".avif", "vlapr.Image"),
    ];
    for (ext, progid) in all_exts {
        delete_hkcu_tree(&format!(r"Software\Classes\{ext}\OpenWithList\vlapr.exe"));
        let owp: Vec<u16> = format!(r"Software\Classes\{ext}\OpenWithProgids")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let pv: Vec<u16> = progid.encode_utf16().chain(std::iter::once(0)).collect();
        let mut hk = HKEY::default();
        if unsafe {
            windows::Win32::System::Registry::RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(owp.as_ptr()),
                0,
                KEY_WRITE,
                &mut hk,
            )
        }
        .0 == 0
        {
            unsafe {
                let _ = windows::Win32::System::Registry::RegDeleteValueW(hk, PCWSTR(pv.as_ptr()));
                let _ = RegCloseKey(hk);
            }
        }
    }

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

pub fn uninstall_vlapr() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // 1) Remove Start Menu shortcut
    if let Ok(appdata) = std::env::var("APPDATA") {
        let _ = std::fs::remove_file(PathBuf::from(&appdata).join(r"Microsoft\Windows\Start Menu\Programs\Vlapr.lnk"));
        let _ = std::fs::remove_file(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\vlapr.lnk"));
    }

    // 2) Clean HKCU registry keys
    delete_hkcu_tree(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\vlapr");
    unregister_open_with_current_user();

    // 3) Remove %LOCALAPPDATA%\vlapr\vlapr.exe after exit
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let install_dir = PathBuf::from(local_app).join("vlapr");
        let target_exe = install_dir.join("vlapr.exe");
        let target_dll = install_dir.join("libmpv-2.dll");
        let target_vk = install_dir.join("vulkan-1.dll");
        if target_exe.exists() || target_dll.exists() || target_vk.exists() {
            let cmd = format!(
                "ping -n 2 127.0.0.1 >nul & del /f /q \"{}\" & del /f /q \"{}\" & del /f /q \"{}\" & rmdir \"{}\"",
                target_exe.to_string_lossy(),
                target_dll.to_string_lossy(),
                target_vk.to_string_lossy(),
                install_dir.to_string_lossy()
            );
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", &cmd])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
        }
    }

    show_info_box(
        "Vlapr",
        "تم إلغاء تثبيت Vlapr بنجاح.\nVlapr has been uninstalled cleanly.",
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextChoice {
    None,
    PlayPause,
    Next,
    Prev,
    ToggleMute,
    TogglePin,
    ToggleMini,
    ToggleFullscreen,
    RotateImage,
    FlipH,
    FlipV,
    CopyImage,
    SaveImageAs,
    SetWallpaper,
    ToggleImageInfo,
    ToggleCrop,
    ToggleFilmstrip,
    TakeScreenshot,
    ToggleABRepeat,
    SubDelayMinus,
    SubDelayPlus,
    CycleSleepTimer,
    CycleAudioTrack,
    CycleSpatial,
    CycleEq,
    RotateVideo,
    ResetVideoZoom,
    VidBrightPlus,
    VidBrightMinus,
    VidContrastPlus,
    VidContrastMinus,
    VidSatPlus,
    VidSatMinus,
    VidColorReset,
    OpenFile,
    OpenFolder,
    ToggleBookmark,
    NextChapter,
    PrevChapter,
    RevealInExplorer,
    CopyPath,
    DeleteToRecycleBin,
    OpenDefaultApps,
}

#[derive(Clone, Copy, Debug)]
pub struct ContextMenuState {
    pub is_video: bool,
    pub is_audio: bool,
    pub is_image: bool,
    pub has_file: bool,
    pub is_playing: bool,
    pub is_muted: bool,
    pub is_pinned: bool,
    pub is_fullscreen: bool,
    pub is_ar: bool,
    pub has_subtitle: bool,
    pub ab_active: bool,
    pub sleep_mins_left: u32,
    pub audio_track_count: usize,
    pub audio_track_idx: usize,
    pub spatial_mode: u8,
    pub eq_preset: u8,
    pub vid_zoomed: bool,
}

pub fn show_context_menu(hwnd: HWND, st: ContextMenuState) -> ContextChoice {
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow,
        TrackPopupMenu, MF_CHECKED, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    };
    use windows::Win32::Foundation::POINT;

    const ID_PLAY_PAUSE: usize = 1;
    const ID_NEXT: usize = 2;
    const ID_PREV: usize = 3;
    const ID_MUTE: usize = 4;
    const ID_PIN: usize = 5;
    const ID_MINI: usize = 6;
    const ID_FS: usize = 7;
    const ID_ROTATE: usize = 8;
    const ID_OPEN_FILE: usize = 9;
    const ID_OPEN_FOLDER: usize = 10;
    const ID_REVEAL: usize = 11;
    const ID_COPY_PATH: usize = 12;
    const ID_DELETE: usize = 13;
    const ID_DEFAULT_APPS: usize = 14;
    const ID_FLIP_H: usize = 15;
    const ID_FLIP_V: usize = 16;
    const ID_COPY_IMG: usize = 17;
    const ID_WALLPAPER: usize = 18;
    const ID_IMG_INFO: usize = 19;
    const ID_SCREENSHOT: usize = 20;
    const ID_AB_REPEAT: usize = 21;
    const ID_SUB_MINUS: usize = 22;
    const ID_SUB_PLUS: usize = 23;
    const ID_SLEEP: usize = 24;
    const ID_AUDIO_TRACK: usize = 25;
    const ID_CROP: usize = 26;
    const ID_FILMSTRIP: usize = 27;
    const ID_V_BRIGHT_UP: usize = 28;
    const ID_V_BRIGHT_DN: usize = 29;
    const ID_V_CONTRAST_UP: usize = 30;
    const ID_V_CONTRAST_DN: usize = 31;
    const ID_V_SAT_UP: usize = 32;
    const ID_V_SAT_DN: usize = 33;
    const ID_V_COLOR_RST: usize = 34;
    const ID_SPATIAL: usize = 35;
    const ID_EQ: usize = 36;
    const ID_V_ROTATE: usize = 37;
    const ID_V_ZOOM_RST: usize = 38;
    const ID_BOOKMARK: usize = 40;
    const ID_NEXT_CHAP: usize = 41;
    const ID_PREV_CHAP: usize = 42;
    const ID_SAVE_IMG_AS: usize = 43;

    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return ContextChoice::None;
        };
        let add = |id: usize, txt: &str, checked: bool| {
            let w: Vec<u16> = txt.encode_utf16().chain(std::iter::once(0)).collect();
            let flags = MF_STRING | if checked { MF_CHECKED } else { Default::default() };
            let _ = AppendMenuW(menu, flags, id, PCWSTR(w.as_ptr()));
        };
        let sep = || {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        };

        let ar = st.is_ar;
        if st.is_video || st.is_audio {
            add(
                ID_PLAY_PAUSE,
                if st.is_playing {
                    if ar { "إيقاف مؤقت" } else { "Pause" }
                } else if ar {
                    "تشغيل"
                } else {
                    "Play"
                },
                false,
            );
            add(ID_PREV, if ar { "السابق" } else { "Previous" }, false);
            add(ID_NEXT, if ar { "التالي" } else { "Next" }, false);
            add(
                ID_MUTE,
                if st.is_muted {
                    if ar { "إلغاء الكتم" } else { "Unmute" }
                } else if ar {
                    "كتم الصوت"
                } else {
                    "Mute"
                },
                st.is_muted,
            );
            sep();
            if st.is_video {
                add(ID_SCREENSHOT, if ar { "لقطة شاشة PNG (S)" } else { "Screenshot PNG (S)" }, false);
                add(
                    ID_AB_REPEAT,
                    if ar { "تكرار مقطع A-B (L)" } else { "A-B Repeat (L)" },
                    st.ab_active,
                );
                if st.has_subtitle {
                    add(ID_SUB_MINUS, if ar { "تقديم الترجمة -0.5s ([)" } else { "Subtitle -0.5s ([)" }, false);
                    add(ID_SUB_PLUS, if ar { "تأخير الترجمة +0.5s (])" } else { "Subtitle +0.5s (])" }, false);
                }
                if st.audio_track_count > 1 {
                    let trk_lbl = if ar {
                        format!("المسار الصوتي ({}/{})", st.audio_track_idx + 1, st.audio_track_count)
                    } else {
                        format!("Audio Track ({}/{})", st.audio_track_idx + 1, st.audio_track_count)
                    };
                    add(ID_AUDIO_TRACK, &trk_lbl, false);
                }
                if let Ok(color_sub) = CreatePopupMenu() {
                    let add_sub = |id: usize, txt: &str| {
                        let w: Vec<u16> = txt.encode_utf16().chain(std::iter::once(0)).collect();
                        let _ = AppendMenuW(color_sub, MF_STRING, id, PCWSTR(w.as_ptr()));
                    };
                    add_sub(ID_V_BRIGHT_UP, if ar { "السطوع +10% (2)" } else { "Brightness +10% (2)" });
                    add_sub(ID_V_BRIGHT_DN, if ar { "السطوع -10% (1)" } else { "Brightness -10% (1)" });
                    add_sub(ID_V_CONTRAST_UP, if ar { "التباين +10% (4)" } else { "Contrast +10% (4)" });
                    add_sub(ID_V_CONTRAST_DN, if ar { "التباين -10% (3)" } else { "Contrast -10% (3)" });
                    add_sub(ID_V_SAT_UP, if ar { "التشبّع +20% (6)" } else { "Saturation +20% (6)" });
                    add_sub(ID_V_SAT_DN, if ar { "التشبّع -20% (5)" } else { "Saturation -20% (5)" });
                    let _ = AppendMenuW(color_sub, MF_SEPARATOR, 0, PCWSTR::null());
                    add_sub(ID_V_COLOR_RST, if ar { "إعادة ضبط الألوان (0)" } else { "Reset Colors (0)" });
                    let lbl: Vec<u16> = (if ar { "ألوان الفيديو" } else { "Video Color" })
                        .encode_utf16()
                        .chain(std::iter::once(0))
                        .collect();
                    let _ = AppendMenuW(
                        menu,
                        windows::Win32::UI::WindowsAndMessaging::MF_POPUP,
                        color_sub.0 as usize,
                        PCWSTR(lbl.as_ptr()),
                    );
                }
                add(ID_V_ROTATE, if ar { "تدوير الفيديو 90° (R)" } else { "Rotate Video 90° (R)" }, false);
                if st.vid_zoomed {
                    add(ID_V_ZOOM_RST, if ar { "إعادة ضبط تكبير الفيديو (0)" } else { "Reset Video Zoom (0)" }, false);
                }
                add(ID_BOOKMARK, if ar { "حفظ/حذف علامة مرجعية (K)" } else { "Toggle Bookmark (K)" }, false);
                add(ID_NEXT_CHAP, if ar { "الفصل/العلامة التالية (PgDn)" } else { "Next Chapter/Bookmark (PgDn)" }, false);
                add(ID_PREV_CHAP, if ar { "الفصل/العلامة السابقة (PgUp)" } else { "Prev Chapter/Bookmark (PgUp)" }, false);
                sep();
                add(ID_PIN, if ar { "تثبيت النافذة" } else { "Pin window" }, st.is_pinned);
                add(
                    ID_FS,
                    if st.is_fullscreen {
                        if ar { "إنهاء ملء الشاشة" } else { "Exit Fullscreen" }
                    } else if ar {
                        "ملء الشاشة"
                    } else {
                        "Fullscreen"
                    },
                    st.is_fullscreen,
                );
            } else {
                add(
                    ID_AB_REPEAT,
                    if ar { "تكرار مقطع A-B (L)" } else { "A-B Repeat (L)" },
                    st.ab_active,
                );
            }
            let sleep_lbl = if st.sleep_mins_left > 0 {
                if ar {
                    format!("مؤقت النوم ({} د متبقية)", st.sleep_mins_left)
                } else {
                    format!("Sleep Timer ({}m left)", st.sleep_mins_left)
                }
            } else if ar {
                "مؤقت النوم (15 / 30 / 60 د)".to_string()
            } else {
                "Sleep Timer (15 / 30 / 60m)".to_string()
            };
            add(ID_SLEEP, &sleep_lbl, st.sleep_mins_left > 0);
            let sp_lbl = match (st.spatial_mode, ar) {
                (1, true) => "الصوت المحيطي: محيطي 3D (D)",
                (1, false) => "Spatial Audio: 3D Surround (D)",
                (2, true) => "الصوت المحيطي: 8D (D)",
                (2, false) => "Spatial Audio: 8D (D)",
                (_, true) => "الصوت المحيطي: عادي (D)",
                (_, false) => "Spatial Audio: Stereo (D)",
            };
            add(ID_SPATIAL, sp_lbl, st.spatial_mode != 0);
            let eq_lbl = match (st.eq_preset, ar) {
                (1, true) => "معادل الصوت: بيز قوي (E)",
                (1, false) => "Equalizer: Bass Boost (E)",
                (2, true) => "معادل الصوت: صوت واضح (E)",
                (2, false) => "Equalizer: Vocal (E)",
                (3, true) => "معادل الصوت: سينما (E)",
                (3, false) => "Equalizer: Cinema (E)",
                (4, true) => "معادل الصوت: بوب (E)",
                (4, false) => "Equalizer: Pop (E)",
                (_, true) => "معادل الصوت: عادي (E)",
                (_, false) => "Equalizer: Flat (E)",
            };
            add(ID_EQ, eq_lbl, st.eq_preset != 0);
            add(ID_MINI, if ar { "نافذة مصغّرة" } else { "Mini Player" }, false);
            sep();
        } else if st.is_image {
            add(ID_PREV, if ar { "الصورة السابقة" } else { "Previous Image" }, false);
            add(ID_NEXT, if ar { "الصورة التالية" } else { "Next Image" }, false);
            sep();
            add(ID_ROTATE, if ar { "تدوير 90°" } else { "Rotate 90°" }, false);
            add(ID_FLIP_H, if ar { "قلب أفقي (H)" } else { "Flip Horizontal (H)" }, false);
            add(ID_FLIP_V, if ar { "قلب عمودي (V)" } else { "Flip Vertical (V)" }, false);
            sep();
            add(ID_COPY_IMG, if ar { "نسخ الصورة (Ctrl+C)" } else { "Copy Image (Ctrl+C)" }, false);
            add(ID_SAVE_IMG_AS, if ar { "حفظ الصورة بصيغة أخرى (Ctrl+S)" } else { "Save Image As (Ctrl+S)" }, false);
            add(ID_WALLPAPER, if ar { "تعيين كخلفية سطح المكتب" } else { "Set as Wallpaper" }, false);
            add(ID_CROP, if ar { "قصّ سريع للصورة (X)" } else { "Quick Crop (X)" }, false);
            add(ID_FILMSTRIP, if ar { "شريط المصغّرات (T)" } else { "Filmstrip (T)" }, false);
            add(ID_IMG_INFO, if ar { "معلومات الصورة (I)" } else { "Image Info (I)" }, false);
            sep();
            add(ID_PIN, if ar { "تثبيت النافذة" } else { "Pin window" }, st.is_pinned);
            add(
                ID_FS,
                if st.is_fullscreen {
                    if ar { "إنهاء ملء الشاشة" } else { "Exit Fullscreen" }
                } else if ar {
                    "ملء الشاشة"
                } else {
                    "Fullscreen"
                },
                st.is_fullscreen,
            );
            sep();
        }

        add(ID_OPEN_FILE, if ar { "فتح ملف" } else { "Open File..." }, false);
        add(ID_OPEN_FOLDER, if ar { "فتح مجلد" } else { "Open Folder..." }, false);

        if st.has_file {
            sep();
            add(
                ID_REVEAL,
                if ar { "فتح موقع الملف" } else { "Open File Location" },
                false,
            );
            add(ID_COPY_PATH, if ar { "نسخ مسار الملف" } else { "Copy File Path" }, false);
            add(
                ID_DELETE,
                if ar { "حذف إلى سلة المهملات" } else { "Move to Recycle Bin" },
                false,
            );
        } else {
            sep();
            add(
                ID_DEFAULT_APPS,
                if ar { "تعيين كافتراضي (Windows)" } else { "Set Default (Windows)" },
                false,
            );
        }

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None);
        let _ = DestroyMenu(menu);

        match cmd.0 as usize {
            ID_PLAY_PAUSE => ContextChoice::PlayPause,
            ID_NEXT => ContextChoice::Next,
            ID_PREV => ContextChoice::Prev,
            ID_MUTE => ContextChoice::ToggleMute,
            ID_PIN => ContextChoice::TogglePin,
            ID_MINI => ContextChoice::ToggleMini,
            ID_FS => ContextChoice::ToggleFullscreen,
            ID_ROTATE => ContextChoice::RotateImage,
            ID_FLIP_H => ContextChoice::FlipH,
            ID_FLIP_V => ContextChoice::FlipV,
            ID_COPY_IMG => ContextChoice::CopyImage,
            ID_SAVE_IMG_AS => ContextChoice::SaveImageAs,
            ID_WALLPAPER => ContextChoice::SetWallpaper,
            ID_IMG_INFO => ContextChoice::ToggleImageInfo,
            ID_CROP => ContextChoice::ToggleCrop,
            ID_FILMSTRIP => ContextChoice::ToggleFilmstrip,
            ID_SCREENSHOT => ContextChoice::TakeScreenshot,
            ID_AB_REPEAT => ContextChoice::ToggleABRepeat,
            ID_SUB_MINUS => ContextChoice::SubDelayMinus,
            ID_SUB_PLUS => ContextChoice::SubDelayPlus,
            ID_SLEEP => ContextChoice::CycleSleepTimer,
            ID_AUDIO_TRACK => ContextChoice::CycleAudioTrack,
            ID_SPATIAL => ContextChoice::CycleSpatial,
            ID_EQ => ContextChoice::CycleEq,
            ID_V_ROTATE => ContextChoice::RotateVideo,
            ID_V_ZOOM_RST => ContextChoice::ResetVideoZoom,
            ID_V_BRIGHT_UP => ContextChoice::VidBrightPlus,
            ID_V_BRIGHT_DN => ContextChoice::VidBrightMinus,
            ID_V_CONTRAST_UP => ContextChoice::VidContrastPlus,
            ID_V_CONTRAST_DN => ContextChoice::VidContrastMinus,
            ID_V_SAT_UP => ContextChoice::VidSatPlus,
            ID_V_SAT_DN => ContextChoice::VidSatMinus,
            ID_V_COLOR_RST => ContextChoice::VidColorReset,
            ID_OPEN_FILE => ContextChoice::OpenFile,
            ID_OPEN_FOLDER => ContextChoice::OpenFolder,
            ID_BOOKMARK => ContextChoice::ToggleBookmark,
            ID_NEXT_CHAP => ContextChoice::NextChapter,
            ID_PREV_CHAP => ContextChoice::PrevChapter,
            ID_REVEAL => ContextChoice::RevealInExplorer,
            ID_COPY_PATH => ContextChoice::CopyPath,
            ID_DELETE => ContextChoice::DeleteToRecycleBin,
            ID_DEFAULT_APPS => ContextChoice::OpenDefaultApps,
            _ => ContextChoice::None,
        }
    }
}

pub fn reveal_in_explorer(path: &std::path::Path) {
    let args = format!("/select,\"{}\"", path.to_string_lossy());
    let args_w: Vec<u16> = args.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            PCWSTR(args_w.as_ptr()),
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

pub fn copy_text_to_clipboard(hwnd: HWND, text: &str) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let ptr = GlobalLock(hmem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(hmem);
                // CF_UNICODETEXT = 13
                if SetClipboardData(13, HANDLE(hmem.0)).is_ok() {
                    true
                } else {
                    let _ = windows::Win32::Foundation::GlobalFree(hmem);
                    false
                }
            } else {
                let _ = windows::Win32::Foundation::GlobalFree(hmem);
                false
            }
        } else {
            false
        };
        let _ = CloseClipboard();
        ok
    }
}

pub fn move_to_recycle_bin(hwnd: HWND, path: &std::path::Path) -> bool {
    use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FO_DELETE, SHFILEOPSTRUCTW};

    let mut from: Vec<u16> = path.to_string_lossy().encode_utf16().collect();
    from.push(0);
    from.push(0); // double null terminator required by SHFileOperationW

    let mut op = SHFILEOPSTRUCTW {
        hwnd,
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: FOF_ALLOWUNDO.0 as u16,
        fAnyOperationsAborted: false.into(),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };
    let res = unsafe { SHFileOperationW(&mut op) };
    res == 0 && !op.fAnyOperationsAborted.as_bool() && !path.exists()
}

/// Copies a decoded 32bpp PBGRA frame to the Windows clipboard as a 32-bit bottom-up CF_DIB.
pub fn copy_image_to_clipboard(hwnd: HWND, width: u32, height: u32, pbgra: &[u8]) -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    if width == 0 || height == 0 || pbgra.len() < (width * height * 4) as usize {
        return false;
    }
    let row_bytes = (width * 4) as usize;
    let img_bytes = row_bytes * height as usize;
    let hdr_bytes = 40usize; // BITMAPINFOHEADER
    let total = hdr_bytes + img_bytes;

    unsafe {
        if OpenClipboard(hwnd).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let ok = if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, total) {
            let ptr = GlobalLock(hmem) as *mut u8;
            if !ptr.is_null() {
                let dst = std::slice::from_raw_parts_mut(ptr, total);
                dst[..hdr_bytes].fill(0);
                dst[0..4].copy_from_slice(&(40u32).to_le_bytes()); // biSize
                dst[4..8].copy_from_slice(&(width as i32).to_le_bytes()); // biWidth
                dst[8..12].copy_from_slice(&(height as i32).to_le_bytes()); // biHeight (bottom-up)
                dst[12..14].copy_from_slice(&(1u16).to_le_bytes()); // biPlanes
                dst[14..16].copy_from_slice(&(32u16).to_le_bytes()); // biBitCount
                dst[20..24].copy_from_slice(&(img_bytes as u32).to_le_bytes()); // biSizeImage

                for y in 0..height as usize {
                    let src_y = height as usize - 1 - y;
                    let src_row = &pbgra[src_y * row_bytes..(src_y + 1) * row_bytes];
                    let dst_row = &mut dst[hdr_bytes + y * row_bytes..hdr_bytes + (y + 1) * row_bytes];
                    // Un-premultiply over dark espresso? Copy BGR cleanly with opaque alpha so
                    // Paint / WhatsApp / browsers paste accurately.
                    for x in 0..width as usize {
                        let i = x * 4;
                        let a = src_row[i + 3];
                        if a == 255 || a == 0 {
                            dst_row[i] = src_row[i];
                            dst_row[i + 1] = src_row[i + 1];
                            dst_row[i + 2] = src_row[i + 2];
                            dst_row[i + 3] = 255;
                        } else {
                            let inv = 255.0 / a as f32;
                            dst_row[i] = (src_row[i] as f32 * inv).clamp(0.0, 255.0) as u8;
                            dst_row[i + 1] = (src_row[i + 1] as f32 * inv).clamp(0.0, 255.0) as u8;
                            dst_row[i + 2] = (src_row[i + 2] as f32 * inv).clamp(0.0, 255.0) as u8;
                            dst_row[i + 3] = 255;
                        }
                    }
                }
                let _ = GlobalUnlock(hmem);
                // CF_DIB = 8
                if SetClipboardData(8, HANDLE(hmem.0)).is_ok() {
                    true
                } else {
                    let _ = windows::Win32::Foundation::GlobalFree(hmem);
                    false
                }
            } else {
                let _ = windows::Win32::Foundation::GlobalFree(hmem);
                false
            }
        } else {
            false
        };
        let _ = CloseClipboard();
        ok
    }
}

/// Sets the desktop wallpaper using SystemParametersInfoW.
/// Converts unsupported extensions (WebP/GIF/HEIC/etc.) cleanly to a 24-bit BMP in %APPDATA%\vlapr.
pub fn set_desktop_wallpaper(
    path: &std::path::Path,
    width: u32,
    height: u32,
    pbgra: &[u8],
) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *const u16,
            f_win_ini: u32,
        ) -> i32;
    }
    const SPI_SETDESKWALLPAPER: u32 = 0x0014;
    const SPIF_UPDATEINIFILE: u32 = 0x01;
    const SPIF_SENDCHANGE: u32 = 0x02;

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let target_path = if matches!(ext.as_str(), "jpg" | "jpeg" | "bmp" | "png") {
        path.to_path_buf()
    } else {
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."));
        let dir = base.join("vlapr");
        let _ = std::fs::create_dir_all(&dir);
        let bmp_path = dir.join("wallpaper.bmp");
        if !write_bmp_24(&bmp_path, width, height, pbgra) {
            return false;
        }
        bmp_path
    };

    let wide: Vec<u16> = target_path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            wide.as_ptr(),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        ) != 0
    }
}

fn write_bmp_24(path: &std::path::Path, width: u32, height: u32, pbgra: &[u8]) -> bool {
    if width == 0 || height == 0 || pbgra.len() < (width * height * 4) as usize {
        return false;
    }
    let row_stride = ((width * 3 + 3) & !3) as usize;
    let img_size = row_stride * height as usize;
    let file_size = 54 + img_size;
    let mut out = vec![0u8; file_size];
    out[0..2].copy_from_slice(b"BM");
    out[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
    out[10..14].copy_from_slice(&(54u32).to_le_bytes());
    out[14..18].copy_from_slice(&(40u32).to_le_bytes());
    out[18..22].copy_from_slice(&(width as i32).to_le_bytes());
    out[22..26].copy_from_slice(&(height as i32).to_le_bytes());
    out[26..28].copy_from_slice(&(1u16).to_le_bytes());
    out[28..30].copy_from_slice(&(24u16).to_le_bytes());
    out[34..38].copy_from_slice(&(img_size as u32).to_le_bytes());

    let src_stride = (width * 4) as usize;
    for y in 0..height as usize {
        let sy = height as usize - 1 - y;
        let srow = &pbgra[sy * src_stride..(sy + 1) * src_stride];
        let drow = &mut out[54 + y * row_stride..54 + (y + 1) * row_stride];
        for x in 0..width as usize {
            drow[x * 3] = srow[x * 4];
            drow[x * 3 + 1] = srow[x * 4 + 1];
            drow[x * 3 + 2] = srow[x * 4 + 2];
        }
    }
    std::fs::write(path, out).is_ok()
}

pub fn format_file_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

pub fn modified_date_string(path: &std::path::Path) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::Storage::FileSystem::{
        GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
    };

    #[link(name = "kernel32")]
    extern "system" {
        fn FileTimeToLocalFileTime(src: *const FILETIME, dst: *mut FILETIME) -> i32;
        fn FileTimeToSystemTime(src: *const FILETIME, dst: *mut SYSTEMTIME) -> i32;
    }

    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    unsafe {
        if GetFileAttributesExW(
            PCWSTR(wide.as_ptr()),
            GetFileExInfoStandard,
            &mut data as *mut _ as *mut _,
        )
        .is_ok()
        {
            let mut local_ft = FILETIME::default();
            if FileTimeToLocalFileTime(&data.ftLastWriteTime, &mut local_ft) != 0 {
                let mut st = SYSTEMTIME::default();
                if FileTimeToSystemTime(&local_ft, &mut st) != 0 {
                    return format!(
                        "{:04}-{:02}-{:02}  {:02}:{:02}",
                        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute
                    );
                }
            }
        }
    }
    "-".to_string()
}

pub fn timestamp_filename_stamp() -> String {
    let st = unsafe { GetLocalTime() };
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond
    )
}

pub fn set_window_title(hwnd: HWND, title: &str) {
    use windows::Win32::UI::WindowsAndMessaging::SetWindowTextW;
    let w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
    }
}

pub const TB_BTN_PREV: u32 = 201;
pub const TB_BTN_PLAY_PAUSE: u32 = 202;
pub const TB_BTN_NEXT: u32 = 203;

pub struct TaskbarThumbControls {
    list: windows::Win32::UI::Shell::ITaskbarList3,
    hwnd: HWND,
    ic_prev: windows::Win32::UI::WindowsAndMessaging::HICON,
    ic_play: windows::Win32::UI::WindowsAndMessaging::HICON,
    ic_pause: windows::Win32::UI::WindowsAndMessaging::HICON,
    ic_next: windows::Win32::UI::WindowsAndMessaging::HICON,
    last_playing: Option<bool>,
}

impl TaskbarThumbControls {
    pub fn attach(hwnd: HWND) -> Option<Self> {
        use windows::Win32::UI::Shell::{
            ITaskbarList3, TaskbarList, THBF_ENABLED, THB_FLAGS, THB_ICON, THB_TOOLTIP,
            THUMBBUTTON,
        };
        unsafe {
            let list: ITaskbarList3 =
                CoCreateInstance(&TaskbarList, None, CLSCTX_ALL).ok()?;
            list.HrInit().ok()?;
            let ic_prev = make_glyph_icon(0)?;
            let ic_play = make_glyph_icon(1)?;
            let ic_pause = make_glyph_icon(2)?;
            let ic_next = make_glyph_icon(3)?;

            let make_btn = |id: u32, icon, tip: &str| -> THUMBBUTTON {
                let mut b = THUMBBUTTON {
                    dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
                    iId: id,
                    hIcon: icon,
                    dwFlags: THBF_ENABLED,
                    ..Default::default()
                };
                for (dst, src) in b.szTip.iter_mut().zip(tip.encode_utf16()) {
                    *dst = src;
                }
                b
            };
            let btns = [
                make_btn(TB_BTN_PREV, ic_prev, "Previous"),
                make_btn(TB_BTN_PLAY_PAUSE, ic_play, "Play / Pause"),
                make_btn(TB_BTN_NEXT, ic_next, "Next"),
            ];
            let _ = list.ThumbBarAddButtons(hwnd, &btns);
            Some(Self {
                list,
                hwnd,
                ic_prev,
                ic_play,
                ic_pause,
                ic_next,
                last_playing: None,
            })
        }
    }

    pub fn update_playing(&mut self, is_playing: bool) {
        use windows::Win32::UI::Shell::{
            THBF_ENABLED, THB_FLAGS, THB_ICON, THB_TOOLTIP, THUMBBUTTON,
        };
        if self.last_playing == Some(is_playing) {
            return;
        }
        self.last_playing = Some(is_playing);
        let tip = if is_playing { "Pause" } else { "Play" };
        let mut b = THUMBBUTTON {
            dwMask: THB_ICON | THB_TOOLTIP | THB_FLAGS,
            iId: TB_BTN_PLAY_PAUSE,
            hIcon: if is_playing { self.ic_pause } else { self.ic_play },
            dwFlags: THBF_ENABLED,
            ..Default::default()
        };
        for (dst, src) in b.szTip.iter_mut().zip(tip.encode_utf16()) {
            *dst = src;
        }
        unsafe {
            let _ = self.list.ThumbBarUpdateButtons(self.hwnd, &[b]);
        }
    }
}

impl Drop for TaskbarThumbControls {
    fn drop(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::DestroyIcon;
        unsafe {
            let _ = DestroyIcon(self.ic_prev);
            let _ = DestroyIcon(self.ic_play);
            let _ = DestroyIcon(self.ic_pause);
            let _ = DestroyIcon(self.ic_next);
        }
    }
}

/// Generates crisp 16x16 white ARGB HICON glyphs for the Windows Taskbar thumbnail toolbar.
/// kind: 0 = Prev, 1 = Play, 2 = Pause, 3 = Next.
fn make_glyph_icon(kind: u8) -> Option<windows::Win32::UI::WindowsAndMessaging::HICON> {
    use windows::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, ICONINFO};

    const S: usize = 16;
    let mut px = [0u32; S * S];
    let set = |px: &mut [u32; S * S], x: usize, y: usize| {
        if x < S && y < S {
            px[y * S + x] = 0xFFFF_F3E8; // warm cream ARGB
        }
    };
    match kind {
        0 => {
            // Prev: |◀
            for y in 3..13 {
                set(&mut px, 3, y);
                set(&mut px, 4, y);
            }
            for x in 6..13 {
                let half = ((x - 6) * 5) / 6;
                for y in (8 - half)..=(7 + half) {
                    set(&mut px, x, y);
                }
            }
        }
        1 => {
            // Play: ▶
            for x in 4..13 {
                let half = ((12 - x) * 5) / 8;
                for y in (8 - half)..=(7 + half) {
                    set(&mut px, x, y);
                }
            }
        }
        2 => {
            // Pause: ||
            for y in 3..13 {
                for x in [4, 5, 6, 9, 10, 11] {
                    set(&mut px, x, y);
                }
            }
        }
        _ => {
            // Next: ▶|
            for y in 3..13 {
                set(&mut px, 11, y);
                set(&mut px, 12, y);
            }
            for x in 3..10 {
                let half = ((9 - x) * 5) / 6;
                for y in (8 - half)..=(7 + half) {
                    set(&mut px, x, y);
                }
            }
        }
    }

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: S as i32,
                biHeight: -(S as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color_bmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, S * S);
        }
        let mask_bmp = CreateBitmap(S as i32, S as i32, 1, 1, None);
        let ii = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        hicon
    }
}

fn set_hkcu_sz(subkey: &str, value_name: Option<&str>, data: &str) -> bool {
    let subkey_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let name_w: Option<Vec<u16>> =
        value_name.map(|n| n.encode_utf16().chain(std::iter::once(0)).collect());
    let data_w: Vec<u16> = data.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return false;
        }
        let name_ptr = name_w
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let byte_slice = std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2);
        let res = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(byte_slice));
        let _ = RegCloseKey(hkey);
        res.is_ok()
    }
}

pub fn _unused(_: LPARAM) {}
