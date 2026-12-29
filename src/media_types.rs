use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mkv", "avi", "wmv", "mov", "webm", "asf", "3gp", "3g2", "ts", "mts", "m2ts",
    "mpg", "mpeg", "flv", "ogv",
];

const AUDIO_EXTS: &[&str] = &[
    "mp3", "wav", "flac", "aac", "m4a", "wma", "ogg", "opus", "aiff", "aif", "mka", "ac3", "amr",
];

const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "bmp", "gif", "webp", "tif", "tiff", "ico", "jxr", "wdp", "heic", "heif",
    "avif",
];

pub fn classify_path(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if VIDEO_EXTS.contains(&ext.as_str()) {
        Some(MediaKind::Video)
    } else if AUDIO_EXTS.contains(&ext.as_str()) {
        Some(MediaKind::Audio)
    } else if IMAGE_EXTS.contains(&ext.as_str()) {
        Some(MediaKind::Image)
    } else {
        None
    }
}

pub fn is_subtitle_path(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("srt") | Some("vtt") | Some("ass") | Some("ssa")
    )
}

pub fn is_playlist_path(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("m3u") | Some("m3u8")
    )
}

pub fn parse_m3u(path: &Path) -> Vec<PathBuf> {
    let Ok(raw) = fs::read(path) else {
        return Vec::new();
    };
    let text = if raw.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&raw[3..]).into_owned()
    } else {
        String::from_utf8_lossy(&raw).into_owned()
    };
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cand = PathBuf::from(trimmed);
        let resolved = if cand.is_absolute() {
            cand
        } else {
            base.join(cand)
        };
        if resolved.is_file() && classify_path(&resolved).is_some() {
            out.push(resolved);
        }
    }
    out
}

pub fn write_m3u(path: &Path, items: &[String]) -> bool {
    let mut out = String::from("#EXTM3U\n");
    for item in items {
        out.push_str(item);
        out.push('\n');
    }
    fs::write(path, out.as_bytes()).is_ok()
}

pub fn display_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

pub fn file_ext_upper(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|s| s.to_string_lossy().to_ascii_uppercase())
        .unwrap_or_default()
}

pub fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "00:00".to_string();
    }
    let total = seconds.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn scan_folder_media(dir: &Path, max_depth: usize, max_items: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    scan_inner(dir, 0, max_depth, max_items, &mut out);
    out.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));
    out
}

pub fn list_siblings_of_kind(file: &Path, kind: MediaKind, max_items: usize) -> Vec<PathBuf> {
    let Some(parent) = file.parent() else {
        return vec![file.to_path_buf()];
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return vec![file.to_path_buf()];
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        if out.len() >= max_items {
            break;
        }
        let path = entry.path();
        if path.is_file() && classify_path(&path) == Some(kind) {
            out.push(path);
        }
    }
    out.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));
    if out.is_empty() {
        out.push(file.to_path_buf());
    }
    out
}

fn scan_inner(dir: &Path, depth: usize, max_depth: usize, max_items: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth || out.len() >= max_items {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        if out.len() >= max_items {
            return;
        }
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            subdirs.push(path);
        } else if ft.is_file() && classify_path(&path).is_some() {
            out.push(path);
        }
    }
    for sd in subdirs {
        if out.len() >= max_items {
            return;
        }
        scan_inner(&sd, depth + 1, max_depth, max_items, out);
    }
}

pub fn find_matching_subtitle(media_path: &Path) -> Option<PathBuf> {
    let stem = media_path.file_stem()?.to_str()?;
    let parent = media_path.parent()?;
    for ext in ["srt", "ass", "vtt", "ssa", "ar.srt", "en.srt", "ar.ass", "en.ass", "ar.vtt", "en.vtt"] {
        let candidate = parent.join(format!("{stem}.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    // Case-insensitive scan in the same folder
    if let Ok(entries) = fs::read_dir(parent) {
        let stem_low = stem.to_lowercase();
        for e in entries.flatten() {
            let p = e.path();
            if p.is_file() && is_subtitle_path(&p) {
                if let Some(ps) = p.file_stem().and_then(|s| s.to_str()) {
                    if ps.to_lowercase() == stem_low || ps.to_lowercase().starts_with(&format!("{stem_low}.")) {
                        return Some(p);
                    }
                }
            }
        }
    }
    None
}

pub fn file_uri_from_path(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut s = abs.to_string_lossy().into_owned();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    let s = s.replace('\\', "/");
    let mut encoded = String::with_capacity(s.len() + 16);
    encoded.push_str("file:///");
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' | b':' | b'~' => {
                encoded.push(byte as char);
            }
            _ => {
                encoded.push('%');
                let hex = b"0123456789ABCDEF";
                encoded.push(hex[(byte >> 4) as usize] as char);
                encoded.push(hex[(byte & 0x0F) as usize] as char);
            }
        }
    }
    encoded
}
