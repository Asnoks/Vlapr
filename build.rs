use std::env;
use std::fs;
use std::path::PathBuf;

/// Pure-Rust Windows x86-64 COFF `.rsrc` generator.
/// Embeds `assets/vlapr.ico` (RT_ICON + RT_GROUP_ICON), `VS_VERSION_INFO` (RT_VERSION),
/// and `assets/vlapr.manifest` (RT_MANIFEST) directly inside `vlapr.exe` without requiring
/// `windres.exe` or `rc.exe`.
fn main() {
    println!("cargo:rerun-if-changed=assets/vlapr.ico");
    println!("cargo:rerun-if-changed=assets/vlapr.manifest");
    println!("cargo:rerun-if-changed=Cargo.toml");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico_bytes = fs::read("assets/vlapr.ico").expect("failed to read assets/vlapr.ico");
    let manifest_bytes =
        fs::read("assets/vlapr.manifest").expect("failed to read assets/vlapr.manifest");

    let (group_icon, icon_payloads) = parse_ico(&ico_bytes).expect("invalid assets/vlapr.ico");
    let version_info = build_version_info(1, 0, 3, 0);

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let res_obj = out_dir.join("vlapr_res.o");

    let coff = build_rsrc_coff(&icon_payloads, &group_icon, &version_info, &manifest_bytes);
    fs::write(&res_obj, coff).expect("failed to write vlapr_res.o");

    println!("cargo:rustc-link-arg={}", res_obj.display());
}

fn push_utf16_nul(buf: &mut Vec<u8>, s: &str) -> usize {
    let mut words = 0usize;
    for u in s.encode_utf16() {
        buf.extend_from_slice(&u.to_le_bytes());
        words += 1;
    }
    buf.extend_from_slice(&0u16.to_le_bytes());
    words + 1
}

fn align4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn build_ver_node(key: &str, w_type: u16, w_val_len: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = Vec::with_capacity(64 + value.len() + children.iter().map(|c| c.len() + 4).sum::<usize>());
    b.extend_from_slice(&0u16.to_le_bytes()); // wLength placeholder
    b.extend_from_slice(&w_val_len.to_le_bytes());
    b.extend_from_slice(&w_type.to_le_bytes());
    push_utf16_nul(&mut b, key);
    if !value.is_empty() || !children.is_empty() {
        align4(&mut b);
    }
    b.extend_from_slice(value);
    for child in children {
        align4(&mut b);
        b.extend_from_slice(child);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn build_ver_string(key: &str, val: &str) -> Vec<u8> {
    let mut v = Vec::new();
    let words = push_utf16_nul(&mut v, val);
    build_ver_node(key, 1, words as u16, &v, &[])
}

fn build_version_info(maj: u16, min: u16, pat: u16, bld: u16) -> Vec<u8> {
    let ver_str = format!("{maj}.{min}.{pat}.{bld}");
    let ver_ms = ((maj as u32) << 16) | (min as u32);
    let ver_ls = ((pat as u32) << 16) | (bld as u32);

    // VS_FIXEDFILEINFO (52 bytes)
    let mut fixed = Vec::with_capacity(52);
    for word in [
        0xFEEF_04BDu32, // dwSignature
        0x0001_0000u32, // dwStrucVersion
        ver_ms,         // dwFileVersionMS
        ver_ls,         // dwFileVersionLS
        ver_ms,         // dwProductVersionMS
        ver_ls,         // dwProductVersionLS
        0x0000_003Fu32, // dwFileFlagsMask
        0x0000_0000u32, // dwFileFlags
        0x0004_0004u32, // dwFileOS = VOS_NT_WINDOWS32
        0x0000_0001u32, // dwFileType = VFT_APP
        0x0000_0000u32, // dwFileSubtype
        0x0000_0000u32, // dwFileDateMS
        0x0000_0000u32, // dwFileDateLS
    ] {
        fixed.extend_from_slice(&word.to_le_bytes());
    }
    assert_eq!(fixed.len(), 52);

    let strings = vec![
        build_ver_string("CompanyName", "Vlapr"),
        build_ver_string("FileDescription", "Vlapr Media Player"),
        build_ver_string("FileVersion", &ver_str),
        build_ver_string("InternalName", "vlapr"),
        build_ver_string("LegalCopyright", "Copyright (C) 2026 Vlapr"),
        build_ver_string("OriginalFilename", "vlapr.exe"),
        build_ver_string("ProductName", "Vlapr"),
        build_ver_string("ProductVersion", &ver_str),
    ];
    let str_table = build_ver_node("040904B0", 1, 0, &[], &strings);
    let str_file_info = build_ver_node("StringFileInfo", 1, 0, &[], &[str_table]);

    let mut trans = Vec::with_capacity(4);
    trans.extend_from_slice(&0x0409u16.to_le_bytes()); // English (US)
    trans.extend_from_slice(&0x04B0u16.to_le_bytes()); // Unicode (1200)
    let var_node = build_ver_node("Translation", 0, 4, &trans, &[]);
    let var_file_info = build_ver_node("VarFileInfo", 1, 0, &[], &[var_node]);

    build_ver_node(
        "VS_VERSION_INFO",
        0,
        fixed.len() as u16,
        &fixed,
        &[str_file_info, var_file_info],
    )
}

fn parse_ico(bytes: &[u8]) -> Result<(Vec<u8>, Vec<Vec<u8>>), &'static str> {
    if bytes.len() < 6 {
        return Err("ico too short");
    }
    let reserved = u16::from_le_bytes([bytes[0], bytes[1]]);
    let ico_type = u16::from_le_bytes([bytes[2], bytes[3]]);
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if reserved != 0 || ico_type != 1 || count == 0 {
        return Err("bad ico header");
    }
    if bytes.len() < 6 + count * 16 {
        return Err("ico directory truncated");
    }

    let mut grp = Vec::with_capacity(6 + count * 14);
    grp.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    grp.extend_from_slice(&1u16.to_le_bytes()); // idType = ICON
    grp.extend_from_slice(&(count as u16).to_le_bytes()); // idCount

    let mut payloads = Vec::with_capacity(count);
    for i in 0..count {
        let off = 6 + i * 16;
        let width = bytes[off];
        let height = bytes[off + 1];
        let color_count = bytes[off + 2];
        let resv = bytes[off + 3];
        let planes = u16::from_le_bytes([bytes[off + 4], bytes[off + 5]]);
        let bit_count = u16::from_le_bytes([bytes[off + 6], bytes[off + 7]]);
        let size = u32::from_le_bytes([
            bytes[off + 8],
            bytes[off + 9],
            bytes[off + 10],
            bytes[off + 11],
        ]) as usize;
        let img_off = u32::from_le_bytes([
            bytes[off + 12],
            bytes[off + 13],
            bytes[off + 14],
            bytes[off + 15],
        ]) as usize;
        if img_off + size > bytes.len() {
            return Err("ico image out of bounds");
        }
        payloads.push(bytes[img_off..img_off + size].to_vec());

        // GRPICONDIRENTRY (14 bytes)
        grp.push(width);
        grp.push(height);
        grp.push(color_count);
        grp.push(resv);
        grp.extend_from_slice(&planes.to_le_bytes());
        grp.extend_from_slice(&bit_count.to_le_bytes());
        grp.extend_from_slice(&(size as u32).to_le_bytes());
        grp.extend_from_slice(&((i + 1) as u16).to_le_bytes()); // nID (1..=count)
    }

    Ok((grp, payloads))
}

fn push_dir(buf: &mut Vec<u8>, id_entries: u16) {
    buf.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    buf.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    buf.extend_from_slice(&0u16.to_le_bytes()); // MajorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // MinorVersion
    buf.extend_from_slice(&0u16.to_le_bytes()); // NumberOfNamedEntries
    buf.extend_from_slice(&id_entries.to_le_bytes()); // NumberOfIdEntries
}

fn push_entry(buf: &mut Vec<u8>, id: u32, offset: u32, is_subdir: bool) {
    buf.extend_from_slice(&id.to_le_bytes());
    let val = if is_subdir { offset | 0x8000_0000 } else { offset };
    buf.extend_from_slice(&val.to_le_bytes());
}

fn build_rsrc_coff(
    icons: &[Vec<u8>],
    group_icon: &[u8],
    version_info: &[u8],
    manifest: &[u8],
) -> Vec<u8> {
    const LANG_EN_US: u32 = 0x0409;
    const RT_ICON: u32 = 3;
    const RT_GROUP_ICON: u32 = 14;
    const RT_VERSION: u32 = 16;
    const RT_MANIFEST: u32 = 24;

    let n_icons = icons.len();
    let n_leaves = n_icons + 3; // icons + group_icon + version_info + manifest

    // Precompute exact .rsrc layout offsets!
    // Level 1: root dir (4 types in ascending ID order: 3, 14, 16, 24)
    let type_icon_dir_off = 16 + 4 * 8; // 48
    let type_grp_dir_off = type_icon_dir_off + 16 + n_icons * 8;
    let type_ver_dir_off = type_grp_dir_off + 16 + 8;
    let type_man_dir_off = type_ver_dir_off + 16 + 8;

    // Level 3: language directories (one per leaf)
    let mut lang_dir_offs = Vec::with_capacity(n_leaves);
    let mut cur = type_man_dir_off + 16 + 8;
    for _ in 0..n_leaves {
        lang_dir_offs.push(cur);
        cur += 16 + 8;
    }

    // Data entries (16 bytes each)
    let mut data_entry_offs = Vec::with_capacity(n_leaves);
    for _ in 0..n_leaves {
        data_entry_offs.push(cur);
        cur += 16;
    }

    // Build .rsrc bytes
    let mut rsrc = Vec::with_capacity(cur + 65536);

    // Root dir
    push_dir(&mut rsrc, 4);
    push_entry(&mut rsrc, RT_ICON, type_icon_dir_off as u32, true);
    push_entry(&mut rsrc, RT_GROUP_ICON, type_grp_dir_off as u32, true);
    push_entry(&mut rsrc, RT_VERSION, type_ver_dir_off as u32, true);
    push_entry(&mut rsrc, RT_MANIFEST, type_man_dir_off as u32, true);
    assert_eq!(rsrc.len(), type_icon_dir_off);

    // RT_ICON name/id dir
    push_dir(&mut rsrc, n_icons as u16);
    for i in 0..n_icons {
        push_entry(&mut rsrc, (i + 1) as u32, lang_dir_offs[i] as u32, true);
    }
    assert_eq!(rsrc.len(), type_grp_dir_off);

    // RT_GROUP_ICON name/id dir (ID 1)
    push_dir(&mut rsrc, 1);
    push_entry(&mut rsrc, 1, lang_dir_offs[n_icons] as u32, true);
    assert_eq!(rsrc.len(), type_ver_dir_off);

    // RT_VERSION name/id dir (ID 1)
    push_dir(&mut rsrc, 1);
    push_entry(&mut rsrc, 1, lang_dir_offs[n_icons + 1] as u32, true);
    assert_eq!(rsrc.len(), type_man_dir_off);

    // RT_MANIFEST name/id dir (ID 1)
    push_dir(&mut rsrc, 1);
    push_entry(&mut rsrc, 1, lang_dir_offs[n_icons + 2] as u32, true);

    // Language dirs
    for i in 0..n_leaves {
        assert_eq!(rsrc.len(), lang_dir_offs[i]);
        push_dir(&mut rsrc, 1);
        push_entry(&mut rsrc, LANG_EN_US, data_entry_offs[i] as u32, false);
    }

    // Collect payload slices in leaf order
    let mut payloads: Vec<&[u8]> = Vec::with_capacity(n_leaves);
    for ic in icons {
        payloads.push(ic.as_slice());
    }
    payloads.push(group_icon);
    payloads.push(version_info);
    payloads.push(manifest);

    // Reserve IMAGE_RESOURCE_DATA_ENTRY slots
    let data_entry_start = rsrc.len();
    for i in 0..n_leaves {
        assert_eq!(rsrc.len(), data_entry_offs[i]);
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // OffsetToData (patched by RVA relocation)
        rsrc.extend_from_slice(&(payloads[i].len() as u32).to_le_bytes()); // Size
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // CodePage
        rsrc.extend_from_slice(&0u32.to_le_bytes()); // Reserved
    }

    // Append raw payloads (4-byte aligned) and record offsets
    let mut payload_offs = Vec::with_capacity(n_leaves);
    for p in &payloads {
        align4(&mut rsrc);
        payload_offs.push(rsrc.len() as u32);
        rsrc.extend_from_slice(p);
    }
    align4(&mut rsrc);

    // Build relocations: IMAGE_REL_AMD64_ADDR32NB (type 3) for each DataEntry.OffsetToData
    let reloc_size = n_leaves * 10;
    let ptr_to_raw = 20 + 40;
    let ptr_to_relocs = ptr_to_raw + rsrc.len();
    let ptr_to_symtab = ptr_to_relocs + reloc_size;
    let num_syms = 1 + n_leaves; // .rsrc section symbol + 1 static symbol per payload

    let mut out = Vec::with_capacity(ptr_to_symtab + num_syms * 18 + 4);

    // COFF File Header (20 bytes)
    out.extend_from_slice(&0x8664u16.to_le_bytes()); // Machine: AMD64
    out.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    out.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    out.extend_from_slice(&(ptr_to_symtab as u32).to_le_bytes());
    out.extend_from_slice(&(num_syms as u32).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    out.extend_from_slice(&0u16.to_le_bytes()); // Characteristics

    // Section Header ".rsrc" (40 bytes)
    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    out.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    out.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // SizeOfRawData
    out.extend_from_slice(&(ptr_to_raw as u32).to_le_bytes()); // PointerToRawData
    out.extend_from_slice(&(ptr_to_relocs as u32).to_le_bytes()); // PointerToRelocations
    out.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    out.extend_from_slice(&(n_leaves as u16).to_le_bytes()); // NumberOfRelocations
    out.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    out.extend_from_slice(&0x4000_0040u32.to_le_bytes()); // CNT_INITIALIZED_DATA | MEM_READ

    // Section data
    out.extend_from_slice(&rsrc);

    // Relocations (10 bytes each)
    for i in 0..n_leaves {
        let va = (data_entry_start + i * 16) as u32;
        let sym_idx = (1 + i) as u32;
        out.extend_from_slice(&va.to_le_bytes());
        out.extend_from_slice(&sym_idx.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }

    // Symbol table (18 bytes each)
    // Sym 0: ".rsrc"
    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&1i16.to_le_bytes()); // Section 1
    out.extend_from_slice(&0u16.to_le_bytes());
    out.push(3); // IMAGE_SYM_CLASS_STATIC
    out.push(0);

    // Syms 1..=n_leaves: "rs0", "rs1", ...
    for (i, &off) in payload_offs.iter().enumerate() {
        let mut name = [0u8; 8];
        let s = format!("rs{i}");
        name[..s.len()].copy_from_slice(s.as_bytes());
        out.extend_from_slice(&name);
        out.extend_from_slice(&off.to_le_bytes());
        out.extend_from_slice(&1i16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.push(3); // IMAGE_SYM_CLASS_STATIC
        out.push(0);
    }

    // Empty string table (4 bytes = total size 4)
    out.extend_from_slice(&4u32.to_le_bytes());

    out
}
