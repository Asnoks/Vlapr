use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const MAX_READ_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct AudioMeta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub cover: Option<Vec<u8>>,
}

/// Extract embedded metadata (title, artist, album) and cover art in a single pass
/// for MP3 (ID3v2.2/2.3/2.4), FLAC, M4A/MP4, and OGG/Opus, falling back to sidecar cover art.
pub fn extract_audio_meta(path: &Path) -> AudioMeta {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let mut meta = match ext.as_str() {
        "mp3" => extract_id3v2_meta(path),
        "flac" => extract_flac_meta(path),
        "m4a" | "mp4" | "m4b" | "aac" | "alac" => extract_mp4_meta(path),
        "ogg" | "opus" => extract_ogg_meta(path),
        _ => {
            let m = extract_id3v2_meta(path);
            if m.cover.is_some() || m.title.is_some() {
                m
            } else {
                let m2 = extract_flac_meta(path);
                if m2.cover.is_some() || m2.title.is_some() {
                    m2
                } else {
                    extract_mp4_meta(path)
                }
            }
        }
    };

    if meta.cover.is_none() {
        meta.cover = find_sidecar_cover(path);
    }
    meta
}

fn read_up_to(f: &mut File, limit: usize) -> std::io::Result<Vec<u8>> {
    let mut buf = vec![0u8; limit];
    let mut filled = 0usize;
    while filled < limit {
        match f.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if filled > 0 {
                    break;
                }
                return Err(e);
            }
        }
    }
    buf.truncate(filled);
    Ok(buf)
}

fn decode_id3_text(frame: &[u8]) -> Option<String> {
    if frame.len() < 2 {
        return None;
    }
    let enc = frame[0];
    let data = &frame[1..];
    let s = match enc {
        0 => {
            // ISO-8859-1 (also handle null-terminated)
            let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            data[..end].iter().map(|&b| b as char).collect::<String>()
        }
        1 => {
            // UTF-16 with BOM
            if data.len() < 2 {
                return None;
            }
            let (be, rest) = if data[0] == 0xFE && data[1] == 0xFF {
                (true, &data[2..])
            } else if data[0] == 0xFF && data[1] == 0xFE {
                (false, &data[2..])
            } else {
                (false, data)
            };
            let mut u16s = Vec::with_capacity(rest.len() / 2);
            for chunk in rest.chunks_exact(2) {
                let u = if be {
                    u16::from_be_bytes([chunk[0], chunk[1]])
                } else {
                    u16::from_le_bytes([chunk[0], chunk[1]])
                };
                if u == 0 {
                    break;
                }
                u16s.push(u);
            }
            String::from_utf16_lossy(&u16s)
        }
        2 => {
            // UTF-16BE without BOM
            let mut u16s = Vec::with_capacity(data.len() / 2);
            for chunk in data.chunks_exact(2) {
                let u = u16::from_be_bytes([chunk[0], chunk[1]]);
                if u == 0 {
                    break;
                }
                u16s.push(u);
            }
            String::from_utf16_lossy(&u16s)
        }
        3 => {
            // UTF-8
            let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
            String::from_utf8_lossy(&data[..end]).into_owned()
        }
        _ => return None,
    };
    let clean = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}' || c == '\0').to_string();
    if clean.is_empty() { None } else { Some(clean) }
}

fn parse_vorbis_comment_block(buf: &[u8], meta: &mut AudioMeta) {
    if buf.len() < 8 {
        return;
    }
    let vendor_len = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    let mut pos = 4usize.saturating_add(vendor_len);
    if pos + 4 > buf.len() {
        return;
    }
    let count = u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]).min(256);
    pos += 4;
    for _ in 0..count {
        if pos + 4 > buf.len() {
            break;
        }
        let len = u32::from_le_bytes([buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]]) as usize;
        pos += 4;
        if pos + len > buf.len() {
            break;
        }
        if let Ok(entry) = std::str::from_utf8(&buf[pos..pos + len]) {
            if let Some((k, v)) = entry.split_once('=') {
                let v = v.trim();
                if !v.is_empty() {
                    if k.eq_ignore_ascii_case("TITLE") && meta.title.is_none() {
                        meta.title = Some(v.to_string());
                    } else if k.eq_ignore_ascii_case("ARTIST") && meta.artist.is_none() {
                        meta.artist = Some(v.to_string());
                    } else if k.eq_ignore_ascii_case("ALBUM") && meta.album.is_none() {
                        meta.album = Some(v.to_string());
                    }
                }
            }
        }
        pos += len;
    }
}

fn extract_id3v2_meta(path: &Path) -> AudioMeta {
    let mut meta = AudioMeta::default();
    let Ok(mut f) = File::open(path) else {
        return meta;
    };
    let mut hdr = [0u8; 10];
    if f.read_exact(&mut hdr).is_err() || &hdr[0..3] != b"ID3" {
        return meta;
    }
    let version = hdr[3];
    let tag_flags = hdr[5];
    let tag_size = (synchsafe_u32(&hdr[6..10]) as usize).min(MAX_READ_BYTES);
    if tag_size == 0 {
        return meta;
    }

    let Ok(raw) = read_up_to(&mut f, tag_size) else {
        return meta;
    };

    let tag_buf = if (tag_flags & 0x80) != 0 && version <= 3 {
        deunsync(&raw)
    } else {
        raw
    };

    let mut pos = 0usize;
    if (tag_flags & 0x40) != 0 && tag_buf.len() >= 10 {
        let ext_len = if version == 4 {
            synchsafe_u32(&tag_buf[0..4]) as usize
        } else {
            be_u32(&tag_buf[0..4]) as usize + 4
        };
        pos = ext_len.min(tag_buf.len());
    }

    let mut front_cover = false;

    if version == 2 {
        while pos + 6 <= tag_buf.len() {
            let id = &tag_buf[pos..pos + 3];
            if id[0] == 0 {
                break;
            }
            let size = ((tag_buf[pos + 3] as usize) << 16)
                | ((tag_buf[pos + 4] as usize) << 8)
                | (tag_buf[pos + 5] as usize);
            pos += 6;
            if size == 0 || pos + size > tag_buf.len() {
                break;
            }
            let frame = &tag_buf[pos..pos + size];
            pos += size;
            match id {
                b"TT2" if meta.title.is_none() => meta.title = decode_id3_text(frame),
                b"TP1" if meta.artist.is_none() => meta.artist = decode_id3_text(frame),
                b"TAL" if meta.album.is_none() => meta.album = decode_id3_text(frame),
                b"PIC" if frame.len() > 6 && !front_cover => {
                    let enc = frame[0];
                    let pic_type = frame[4];
                    if let Some(n) = skip_id3_string(&frame[5..], enc) {
                        if let Some(img) = trim_to_image_magic(&frame[5 + n..]) {
                            if pic_type == 3 {
                                meta.cover = Some(img);
                                front_cover = true;
                            } else if meta.cover.is_none() {
                                meta.cover = Some(img);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        return meta;
    }

    while pos + 10 <= tag_buf.len() {
        let id = &tag_buf[pos..pos + 4];
        if id[0] == 0 {
            break;
        }
        let sz_bytes = &tag_buf[pos + 4..pos + 8];
        let size = if version == 4 && sz_bytes.iter().all(|&b| b < 0x80) {
            synchsafe_u32(sz_bytes) as usize
        } else {
            be_u32(sz_bytes) as usize
        };
        let f_flags = [tag_buf[pos + 8], tag_buf[pos + 9]];
        pos += 10;
        if size == 0 || pos + size > tag_buf.len() {
            break;
        }
        let raw_frame = &tag_buf[pos..pos + size];
        pos += size;

        let owned_frame;
        let mut frame = raw_frame;
        if version == 4 && (f_flags[1] & 0x02) != 0 {
            owned_frame = deunsync(raw_frame);
            frame = &owned_frame;
        }
        if version == 4 && (f_flags[1] & 0x01) != 0 {
            if frame.len() <= 4 {
                continue;
            }
            frame = &frame[4..];
        }

        match id {
            b"TIT2" if meta.title.is_none() => meta.title = decode_id3_text(frame),
            b"TPE1" if meta.artist.is_none() => meta.artist = decode_id3_text(frame),
            b"TALB" if meta.album.is_none() => meta.album = decode_id3_text(frame),
            b"APIC" if !front_cover && frame.len() >= 5 => {
                let enc = frame[0];
                let Some(mime_end) = frame[1..].iter().position(|&b| b == 0) else {
                    continue;
                };
                if &frame[1..1 + mime_end] == b"-->" {
                    continue;
                }
                let pic_type_pos = 1 + mime_end + 1;
                if pic_type_pos >= frame.len() {
                    continue;
                }
                let pic_type = frame[pic_type_pos];
                let desc_start = pic_type_pos + 1;
                let Some(desc_len) = skip_id3_string(&frame[desc_start..], enc) else {
                    continue;
                };
                if let Some(img) = trim_to_image_magic(&frame[desc_start + desc_len..]) {
                    if pic_type == 3 {
                        meta.cover = Some(img);
                        front_cover = true;
                    } else if meta.cover.is_none() {
                        meta.cover = Some(img);
                    }
                }
            }
            _ => {}
        }
    }
    meta
}

fn extract_flac_meta(path: &Path) -> AudioMeta {
    let mut meta = AudioMeta::default();
    let Ok(mut f) = File::open(path) else {
        return meta;
    };
    let mut magic = [0u8; 4];
    if f.read_exact(&mut magic).is_err() || &magic != b"fLaC" {
        return meta;
    }
    let mut front_cover = false;
    loop {
        let mut blk_hdr = [0u8; 4];
        if f.read_exact(&mut blk_hdr).is_err() {
            break;
        }
        let is_last = (blk_hdr[0] & 0x80) != 0;
        let blk_type = blk_hdr[0] & 0x7F;
        let blk_len = ((blk_hdr[1] as usize) << 16)
            | ((blk_hdr[2] as usize) << 8)
            | (blk_hdr[3] as usize);

        if blk_type == 4 && blk_len <= 1024 * 1024 {
            let mut buf = vec![0u8; blk_len];
            if f.read_exact(&mut buf).is_ok() {
                parse_vorbis_comment_block(&buf, &mut meta);
            }
        } else if blk_type == 6 && blk_len <= MAX_READ_BYTES && !front_cover {
            let mut buf = vec![0u8; blk_len];
            if f.read_exact(&mut buf).is_ok() {
                if let Some((pic_type, img)) = parse_flac_picture(&buf) {
                    if pic_type == 3 {
                        meta.cover = Some(img);
                        front_cover = true;
                    } else if meta.cover.is_none() {
                        meta.cover = Some(img);
                    }
                }
            }
        } else if f.seek(SeekFrom::Current(blk_len as i64)).is_err() {
            break;
        }

        if is_last {
            break;
        }
    }
    meta
}

fn extract_mp4_meta(path: &Path) -> AudioMeta {
    let mut meta = AudioMeta::default();
    let Ok(mut f) = File::open(path) else {
        return meta;
    };
    let Ok(md) = f.metadata() else {
        return meta;
    };
    let file_len = md.len();
    if file_len >= 16 {
        scan_mp4_meta(&mut f, 0, file_len, 0, None, &mut meta);
    }
    meta
}

fn scan_mp4_meta(
    f: &mut File,
    start: u64,
    end: u64,
    depth: usize,
    parent_tag: Option<[u8; 4]>,
    meta: &mut AudioMeta,
) {
    if depth > 6 {
        return;
    }
    let mut pos = start;
    while pos + 8 <= end {
        if f.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let mut hdr = [0u8; 8];
        if f.read_exact(&mut hdr).is_err() {
            break;
        }
        let mut box_size = be_u32(&hdr[0..4]) as u64;
        let box_type = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let mut header_len = 8u64;
        if box_size == 1 {
            if pos + 16 > end {
                break;
            }
            let mut ext = [0u8; 8];
            if f.read_exact(&mut ext).is_err() {
                break;
            }
            box_size = u64::from_be_bytes(ext);
            header_len = 16;
        } else if box_size == 0 {
            box_size = end - pos;
        }
        if box_size < header_len || pos + box_size > end {
            break;
        }
        let body_start = pos + header_len;
        let body_end = pos + box_size;

        match &box_type {
            b"moov" | b"udta" | b"ilst" => {
                scan_mp4_meta(f, body_start, body_end, depth + 1, None, meta);
            }
            b"meta" => {
                if body_start + 4 < body_end {
                    scan_mp4_meta(f, body_start + 4, body_end, depth + 1, None, meta);
                }
            }
            b"covr" | b"\xA9nam" | b"\xA9ART" | b"\xA9alb" => {
                scan_mp4_meta(f, body_start, body_end, depth + 1, Some(box_type), meta);
            }
            b"data" => {
                if body_start + 8 < body_end {
                    let payload_len = (body_end - (body_start + 8)) as usize;
                    if payload_len <= MAX_READ_BYTES && f.seek(SeekFrom::Start(body_start + 8)).is_ok() {
                        let mut buf = vec![0u8; payload_len];
                        if f.read_exact(&mut buf).is_ok() {
                            match parent_tag.as_ref() {
                                Some(b"covr") if meta.cover.is_none() => {
                                    meta.cover = trim_to_image_magic(&buf);
                                }
                                Some(b"\xA9nam") if meta.title.is_none() => {
                                    let t = String::from_utf8_lossy(&buf).trim().to_string();
                                    if !t.is_empty() { meta.title = Some(t); }
                                }
                                Some(b"\xA9ART") if meta.artist.is_none() => {
                                    let t = String::from_utf8_lossy(&buf).trim().to_string();
                                    if !t.is_empty() { meta.artist = Some(t); }
                                }
                                Some(b"\xA9alb") if meta.album.is_none() => {
                                    let t = String::from_utf8_lossy(&buf).trim().to_string();
                                    if !t.is_empty() { meta.album = Some(t); }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        pos = body_end;
    }
}

fn extract_ogg_meta(path: &Path) -> AudioMeta {
    let mut meta = AudioMeta::default();
    let Ok(mut f) = File::open(path) else {
        return meta;
    };
    let Ok(md) = f.metadata() else {
        return meta;
    };
    let limit = md.len().min(2 * 1024 * 1024) as usize;
    let Ok(buf) = read_up_to(&mut f, limit) else {
        return meta;
    };
    if !buf.starts_with(b"OggS") {
        return meta;
    }
    // Look for OpusTags or Vorbis comment header (\x03vorbis)
    if let Some(idx) = buf.windows(8).position(|w| w == b"OpusTags") {
        parse_vorbis_comment_block(&buf[idx + 8..], &mut meta);
    } else if let Some(idx) = buf.windows(7).position(|w| w == b"\x03vorbis") {
        parse_vorbis_comment_block(&buf[idx + 7..], &mut meta);
    }
    let key = b"METADATA_BLOCK_PICTURE=";
    if let Some(idx) = buf.windows(key.len()).position(|w| w == key) {
        let start = idx + key.len();
        let mut b64 = Vec::new();
        for &b in &buf[start..] {
            if b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=' {
                b64.push(b);
            } else {
                break;
            }
        }
        if let Some(decoded) = decode_base64(&b64) {
            meta.cover = parse_flac_picture(&decoded).map(|(_, img)| img);
        }
    }
    meta
}

fn looks_like_image(data: &[u8]) -> bool {
    if data.len() < 12 {
        return false;
    }
    data.starts_with(&[0xFF, 0xD8, 0xFF]) // JPEG
        || data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) // PNG
        || data.starts_with(b"GIF87a")
        || data.starts_with(b"GIF89a")
        || (data.starts_with(b"RIFF") && &data[8..12] == b"WEBP")
        || data.starts_with(b"BM")
}

fn trim_to_image_magic(data: &[u8]) -> Option<Vec<u8>> {
    if looks_like_image(data) {
        return Some(data.to_vec());
    }
    let scan_end = data.len().min(64);
    for i in 1..scan_end {
        if looks_like_image(&data[i..]) {
            return Some(data[i..].to_vec());
        }
    }
    None
}

fn synchsafe_u32(b: &[u8]) -> u32 {
    ((b[0] as u32 & 0x7F) << 21)
        | ((b[1] as u32 & 0x7F) << 14)
        | ((b[2] as u32 & 0x7F) << 7)
        | (b[3] as u32 & 0x7F)
}

fn be_u32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn deunsync(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        out.push(data[i]);
        if data[i] == 0xFF && i + 1 < data.len() && data[i + 1] == 0x00 {
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn skip_id3_string(data: &[u8], enc: u8) -> Option<usize> {
    if enc == 1 || enc == 2 {
        // UTF-16: double-null terminator on 2-byte boundary
        let mut i = 0;
        while i + 1 < data.len() {
            if data[i] == 0 && data[i + 1] == 0 {
                return Some(i + 2);
            }
            i += 2;
        }
        None
    } else {
        // ISO-8859-1 or UTF-8: single-null terminator
        data.iter().position(|&b| b == 0).map(|i| i + 1)
    }
}

fn parse_flac_picture(buf: &[u8]) -> Option<(u32, Vec<u8>)> {
    if buf.len() < 32 {
        return None;
    }
    let pic_type = be_u32(&buf[0..4]);
    let mime_len = be_u32(&buf[4..8]) as usize;
    let mut pos = 8 + mime_len;
    if pos + 4 > buf.len() {
        return None;
    }
    let desc_len = be_u32(&buf[pos..pos + 4]) as usize;
    pos += 4 + desc_len + 16; // skip w, h, bpp, colors
    if pos + 4 > buf.len() {
        return None;
    }
    let data_len = be_u32(&buf[pos..pos + 4]) as usize;
    pos += 4;
    if pos + data_len > buf.len() || data_len == 0 {
        return None;
    }
    let img = trim_to_image_magic(&buf[pos..pos + data_len])?;
    Some((pic_type, img))
}

fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut val = 0u32;
    let mut bits = -8i32;
    for &c in input {
        let d = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        } as u32;
        val = (val << 6) | d;
        bits += 6;
        if bits >= 0 {
            out.push(((val >> bits) & 0xFF) as u8);
            bits -= 8;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn find_sidecar_cover(path: &Path) -> Option<Vec<u8>> {
    let parent = path.parent()?;
    let stem_low = path.file_stem()?.to_str()?.to_lowercase();
    let img_exts = ["jpg", "jpeg", "png", "webp", "bmp"];

    // 1) Exact same stem image (e.g., song.mp3 + song.jpg)
    for ext in img_exts {
        let cand = parent.join(format!(
            "{}.{}",
            path.file_stem()?.to_string_lossy(),
            ext
        ));
        if cand.is_file() {
            if let Ok(bytes) = fs::read(&cand) {
                if looks_like_image(&bytes) {
                    return Some(bytes);
                }
            }
        }
    }

    // 2) Standard album art filenames in same folder (case-insensitive)
    let names = [
        "cover", "folder", "front", "album", "artwork", "albumart",
    ];
    if let Ok(entries) = fs::read_dir(parent) {
        let mut fallback: Option<Vec<u8>> = None;
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !img_exts.contains(&ext.as_str()) {
                continue;
            }
            let fname_stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();
            if fname_stem == stem_low {
                if let Ok(bytes) = fs::read(&p) {
                    if looks_like_image(&bytes) {
                        return Some(bytes);
                    }
                }
            }
            if fallback.is_none() && names.contains(&fname_stem.as_str()) {
                if let Ok(bytes) = fs::read(&p) {
                    if looks_like_image(&bytes) {
                        fallback = Some(bytes);
                    }
                }
            }
        }
        return fallback;
    }
    None
}
