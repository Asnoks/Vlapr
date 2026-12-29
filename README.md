# Vlapr

Ultra-lightweight native Windows media player for video, audio, and images — built in Rust with Direct2D, Direct3D 11, and `libmpv`.

مشغّل وسائط أصلي ومفتوح المصدر لنظام Windows (فيديو، صوت، وصور) مبني بلغة Rust ليفتح في لحظتها ويعمل بسلاسة حتى على أضعف الأجهزة.

## Download / التحميل المباشر

- **Direct Installer Download (Windows x64):**
  `https://github.com/Asnoks/vlapr/releases/latest/download/Vlapr-Setup-1.0.0.exe`
- **All Releases & SHA-256 Checksums:**
  https://github.com/Asnoks/vlapr/releases

## Key Features / أبرز المميزات

- **True Native Rust Core (`~1 MB`):** Direct2D UI + Direct3D 11 + `libmpv`, zero Electron overhead, runs smoothly even on older PCs.
- **All-in-One Media:** 44+ formats for video, audio, images, subtitles (`SRT`, `ASS`, `VTT`, `SSA`), and playlists (`M3U`, `M3U8`).
- **3D Surround, 8D Audio & Safe Boost:** Built-in spatial audio modes with a true-peak ceiling limiter so audio never clips.
- **Live Audio Visualizer:** Bars, Dots, and Wave modes + automatic embedded album cover art.
- **Smart Subtitles & Mini Player:** Auto-loads matching subtitles (including `.ar.srt` / `.en.srt`), seek bar thumbnails, and always-on-top Mini Player (`P`).
- **Bilingual & Themeable:** Native Arabic (RTL) & English (LTR) + 4 accent themes (Coral, Blue, Emerald, Violet).

## Project Structure / هيكل المشروع

- `src/` — Full Rust source code for `vlapr.exe`
- `installer/` — Open Inno Setup 7 script (`vlapr_setup.iss`) and build script (`build_installer.ps1`)
- `assets/` — Icons, logo, and Windows manifest

## Building from Source / البناء من الكود المصدري

Requirements: Windows 10/11 (x64), Rust toolchain (`cargo`), and `libmpv-2.dll` + `vulkan-1.dll` placed next to the compiled executable.

```powershell
# 1. Build release binary
cargo build --release

# 2. (Optional) Build Windows installer with Inno Setup 7
pwsh -File installer/build_installer.ps1
```

## License

Licensed under the GNU General Public License v3.0 (GPL-3.0).
