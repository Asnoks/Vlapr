use crate::theme::{AccentTheme, Language};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use windows::core::w;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

#[derive(Clone, Debug, Default)]
pub struct StatsDelta {
    pub date_key: String,
    pub video_sec: f64,
    pub audio_sec: f64,
    pub video_plays: u32,
    pub audio_plays: u32,
    pub image_views: u32,
    pub reset_stats: bool,
    pub clear_recent: bool,
    pub clear_positions: bool,
    pub recent_push: Vec<String>,
    pub pos_updates: Vec<(String, f64)>,
    pub pos_removes: Vec<String>,
}

impl StatsDelta {
    pub fn is_empty(&self) -> bool {
        self.video_sec < 0.01
            && self.audio_sec < 0.01
            && self.video_plays == 0
            && self.audio_plays == 0
            && self.image_views == 0
            && !self.reset_stats
            && !self.clear_recent
            && !self.clear_positions
            && self.recent_push.is_empty()
            && self.pos_updates.is_empty()
            && self.pos_removes.is_empty()
    }
}

struct ConfigFileLock(HANDLE);

impl ConfigFileLock {
    fn acquire() -> Option<Self> {
        unsafe {
            let h = CreateMutexW(None, false, w!("Local\\vlapr_config_mutex")).ok()?;
            let _ = WaitForSingleObject(h, 500);
            Some(Self(h))
        }
    }
}

impl Drop for ConfigFileLock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepeatMode {
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectMode {
    Auto,
    Fill,
    Stretch,
    Ratio16x9,
    Ratio4x3,
}

impl AspectMode {
    pub fn cycle(self) -> Self {
        match self {
            AspectMode::Auto => AspectMode::Fill,
            AspectMode::Fill => AspectMode::Stretch,
            AspectMode::Stretch => AspectMode::Ratio16x9,
            AspectMode::Ratio16x9 => AspectMode::Ratio4x3,
            AspectMode::Ratio4x3 => AspectMode::Auto,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisualizerMode {
    Bars,
    Dots,
    Wave,
    Off,
}

impl VisualizerMode {
    pub fn cycle(self) -> Self {
        match self {
            VisualizerMode::Bars => VisualizerMode::Dots,
            VisualizerMode::Dots => VisualizerMode::Wave,
            VisualizerMode::Wave => VisualizerMode::Off,
            VisualizerMode::Off => VisualizerMode::Bars,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SpatialMode {
    #[default]
    Off,
    Surround,
    Audio8D,
}

impl SpatialMode {
    pub fn cycle(self) -> Self {
        match self {
            SpatialMode::Off => SpatialMode::Surround,
            SpatialMode::Surround => SpatialMode::Audio8D,
            SpatialMode::Audio8D => SpatialMode::Off,
        }
    }

    pub fn label(self, ar: bool) -> &'static str {
        match (self, ar) {
            (SpatialMode::Off, true) => "عادي",
            (SpatialMode::Off, false) => "Stereo",
            (SpatialMode::Surround, true) => "محيطي 3D",
            (SpatialMode::Surround, false) => "3D Surround",
            (SpatialMode::Audio8D, _) => "8D",
        }
    }

    pub fn chip_label(self, ar: bool) -> &'static str {
        match (self, ar) {
            (SpatialMode::Off, _) => "3D",
            (SpatialMode::Surround, true) => "محيطي",
            (SpatialMode::Surround, false) => "3D ON",
            (SpatialMode::Audio8D, _) => "8D",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EqPreset {
    #[default]
    Flat,
    BassBoost,
    Vocal,
    Cinema,
    Pop,
}

impl EqPreset {
    pub fn cycle(self) -> Self {
        match self {
            Self::Flat => Self::BassBoost,
            Self::BassBoost => Self::Vocal,
            Self::Vocal => Self::Cinema,
            Self::Cinema => Self::Pop,
            Self::Pop => Self::Flat,
        }
    }

    pub fn label(self, ar: bool) -> &'static str {
        match (self, ar) {
            (Self::Flat, true) => "عادي",
            (Self::Flat, false) => "Flat",
            (Self::BassBoost, true) => "بيز قوي",
            (Self::BassBoost, false) => "Bass Boost",
            (Self::Vocal, true) => "صوت واضح",
            (Self::Vocal, false) => "Vocal",
            (Self::Cinema, true) => "سينما",
            (Self::Cinema, false) => "Cinema",
            (Self::Pop, true) => "بوب",
            (Self::Pop, false) => "Pop",
        }
    }

    pub fn chip_label(self, ar: bool) -> &'static str {
        match (self, ar) {
            (Self::Flat, _) => "EQ",
            (Self::BassBoost, true) => "بيز",
            (Self::BassBoost, false) => "Bass",
            (Self::Vocal, true) => "واضح",
            (Self::Vocal, false) => "Vocal",
            (Self::Cinema, true) => "سينما",
            (Self::Cinema, false) => "Cine",
            (Self::Pop, true) => "بوب",
            (Self::Pop, false) => "Pop",
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::Flat => 0,
            Self::BassBoost => 1,
            Self::Vocal => 2,
            Self::Cinema => 3,
            Self::Pop => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VideoQuality {
    #[default]
    Auto,
    Eco,
    High,
}

impl VideoQuality {
    pub fn cycle(self) -> Self {
        match self {
            VideoQuality::Auto => VideoQuality::High,
            VideoQuality::High => VideoQuality::Eco,
            VideoQuality::Eco => VideoQuality::Auto,
        }
    }

    pub fn label(self, ar: bool) -> &'static str {
        match (self, ar) {
            (VideoQuality::Auto, true) => "تلقائي",
            (VideoQuality::Auto, false) => "Auto",
            (VideoQuality::High, true) => "عالي",
            (VideoQuality::High, false) => "High",
            (VideoQuality::Eco, true) => "خفيف",
            (VideoQuality::Eco, false) => "Eco",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SubtitleSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl SubtitleSize {
    pub fn cycle(self) -> Self {
        match self {
            SubtitleSize::Small => SubtitleSize::Medium,
            SubtitleSize::Medium => SubtitleSize::Large,
            SubtitleSize::Large => SubtitleSize::Small,
        }
    }
}

fn default_seek_step() -> u32 {
    5
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Playlist {
    pub name: String,
    pub items: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    pub language: Language,
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub aspect: AspectMode,
    pub visualizer: VisualizerMode,
    pub slideshow_secs: f32,
    pub auto_subtitle: bool,
    pub remember_position: bool,
    #[serde(default)]
    pub image_new_window: bool,
    #[serde(default)]
    pub video_new_window: bool,
    #[serde(default)]
    pub video_bar_full_width: bool,
    #[serde(default)]
    pub video_quality: VideoQuality,
    #[serde(default)]
    pub open_last_on_start: bool,
    #[serde(default = "default_seek_step")]
    pub seek_step_secs: u32,
    #[serde(default)]
    pub subtitle_size: SubtitleSize,
    #[serde(default)]
    pub accent: AccentTheme,
    #[serde(default)]
    pub spatial: SpatialMode,
    #[serde(default)]
    pub eq_preset: EqPreset,
    #[serde(default)]
    pub bookmarks: BTreeMap<String, Vec<f64>>,
    pub active_playlist: usize,
    pub playlists: Vec<Playlist>,
    pub library_folders: Vec<String>,
    pub recent: Vec<String>,
    pub positions: BTreeMap<String, f64>,
    pub daily_minutes: BTreeMap<String, f64>,
    #[serde(default)]
    pub daily_video_minutes: BTreeMap<String, f64>,
    #[serde(default)]
    pub daily_audio_minutes: BTreeMap<String, f64>,
    #[serde(default)]
    pub daily_video_plays: BTreeMap<String, u32>,
    #[serde(default)]
    pub daily_audio_plays: BTreeMap<String, u32>,
    #[serde(default)]
    pub daily_image_views: BTreeMap<String, u32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut library_folders = Vec::new();
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let p = PathBuf::from(profile);
            for sub in ["Videos", "Music", "Pictures"] {
                let dir = p.join(sub);
                if dir.is_dir() {
                    library_folders.push(dir.to_string_lossy().into_owned());
                }
            }
        }
        Self {
            language: Language::En,
            volume: 0.78,
            muted: false,
            speed: 1.0,
            shuffle: false,
            repeat: RepeatMode::Off,
            aspect: AspectMode::Auto,
            visualizer: VisualizerMode::Bars,
            slideshow_secs: 4.0,
            auto_subtitle: true,
            remember_position: true,
            image_new_window: false,
            video_new_window: false,
            video_bar_full_width: false,
            video_quality: VideoQuality::Auto,
            open_last_on_start: false,
            seek_step_secs: 5,
            subtitle_size: SubtitleSize::Medium,
            accent: AccentTheme::Coral,
            spatial: SpatialMode::Off,
            eq_preset: EqPreset::Flat,
            bookmarks: BTreeMap::new(),
            active_playlist: 0,
            playlists: vec![
                Playlist {
                    name: "Playlist 1".to_string(),
                    items: Vec::new(),
                },
                Playlist {
                    name: "Playlist 2".to_string(),
                    items: Vec::new(),
                },
                Playlist {
                    name: "Playlist 3".to_string(),
                    items: Vec::new(),
                },
            ],
            library_folders,
            recent: Vec::new(),
            positions: BTreeMap::new(),
            daily_minutes: BTreeMap::new(),
            daily_video_minutes: BTreeMap::new(),
            daily_audio_minutes: BTreeMap::new(),
            daily_video_plays: BTreeMap::new(),
            daily_audio_plays: BTreeMap::new(),
            daily_image_views: BTreeMap::new(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = std::env::var("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
        let dir = base.join("vlapr");
        let _ = fs::create_dir_all(&dir);
        dir.join("config.json")
    }

    pub fn load() -> Self {
        let _lock = ConfigFileLock::acquire();
        Self::load_unlocked()
    }

    fn load_unlocked() -> Self {
        let path = Self::config_path();
        if let Ok(data) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&data) {
                if cfg.playlists.is_empty() {
                    cfg.playlists.push(Playlist {
                        name: "Playlist 1".to_string(),
                        items: Vec::new(),
                    });
                }
                if cfg.active_playlist >= cfg.playlists.len() {
                    cfg.active_playlist = 0;
                }
                cfg.volume = cfg.volume.clamp(0.0, 2.0);
                // Always start a new session at normal 1.0x speed so files never open showing a stale rate.
                cfg.speed = 1.0;
                if !matches!(cfg.seek_step_secs, 5 | 10 | 15) {
                    cfg.seek_step_secs = 5;
                }
                return cfg;
            }
        }
        Self::default()
    }

    /// Called silently by the Windows Setup installer to persist the user's chosen
    /// language & accent theme before first launch.
    pub fn apply_initial_prefs(lang: Option<Language>, accent: Option<AccentTheme>) {
        let _lock = ConfigFileLock::acquire();
        let existed = Self::config_path().exists();
        let mut cfg = Self::load_unlocked();
        if let Some(l) = lang {
            cfg.language = l;
            if !existed && l == Language::Ar {
                for (i, pl) in cfg.playlists.iter_mut().enumerate() {
                    if pl.items.is_empty() && pl.name == format!("Playlist {}", i + 1) {
                        pl.name = format!("القائمة {}", i + 1);
                    }
                }
            }
        }
        if let Some(a) = accent {
            cfg.accent = a;
        }
        cfg.write_atomic_unlocked();
    }

    fn write_atomic_unlocked(&self) {
        let path = Self::config_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &json).is_ok() {
                if fs::rename(&tmp, &path).is_err() {
                    let _ = fs::write(&path, &json);
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::write(&path, &json);
            }
        }
    }

    /// Safely merges this window's incremental stats/positions/recent deltas (and optionally
    /// changed preferences/playlists) with the latest on-disk config.json, then pulls back
    /// the combined totals so multiple open vlapr windows (Audio/Video/Image) stay in sync
    /// without overwriting each other.
    pub fn sync_with_disk(&mut self, delta: &mut StatsDelta, push_settings: bool) {
        let _lock = ConfigFileLock::acquire();
        let had_delta = !delta.is_empty();
        let mut disk = Self::load_unlocked();

        if push_settings {
            disk.language = self.language;
            disk.volume = self.volume;
            disk.muted = self.muted;
            disk.shuffle = self.shuffle;
            disk.repeat = self.repeat;
            disk.aspect = self.aspect;
            disk.visualizer = self.visualizer;
            disk.slideshow_secs = self.slideshow_secs;
            disk.auto_subtitle = self.auto_subtitle;
            disk.remember_position = self.remember_position;
            disk.image_new_window = self.image_new_window;
            disk.video_new_window = self.video_new_window;
            disk.video_bar_full_width = self.video_bar_full_width;
            disk.video_quality = self.video_quality;
            disk.open_last_on_start = self.open_last_on_start;
            disk.seek_step_secs = self.seek_step_secs;
            disk.subtitle_size = self.subtitle_size;
            disk.accent = self.accent;
            disk.spatial = self.spatial;
            disk.active_playlist = self.active_playlist;
            disk.playlists = self.playlists.clone();
            disk.library_folders = self.library_folders.clone();
        }

        if delta.reset_stats {
            disk.reset_stats();
        } else if !delta.date_key.is_empty() {
            if delta.video_sec >= 0.01 {
                disk.record_video_seconds(&delta.date_key, delta.video_sec);
            }
            if delta.audio_sec >= 0.01 {
                disk.record_audio_seconds(&delta.date_key, delta.audio_sec);
            }
            for _ in 0..delta.video_plays {
                disk.record_video_play(&delta.date_key);
            }
            for _ in 0..delta.audio_plays {
                disk.record_audio_play(&delta.date_key);
            }
            for _ in 0..delta.image_views {
                disk.record_image_view(&delta.date_key);
            }
        }

        if delta.clear_recent {
            disk.recent.clear();
        }
        for p in delta.recent_push.drain(..) {
            disk.push_recent(&p);
        }

        if delta.clear_positions {
            disk.positions.clear();
        }
        for p in delta.pos_removes.drain(..) {
            disk.positions.remove(&p);
        }
        for (p, pos) in delta.pos_updates.drain(..) {
            disk.positions.insert(p, pos);
        }

        if push_settings || had_delta {
            disk.write_atomic_unlocked();
        }

        // Always pull combined stats/recent/positions back into memory so Settings stays accurate.
        self.daily_minutes = disk.daily_minutes;
        self.daily_video_minutes = disk.daily_video_minutes;
        self.daily_audio_minutes = disk.daily_audio_minutes;
        self.daily_video_plays = disk.daily_video_plays;
        self.daily_audio_plays = disk.daily_audio_plays;
        self.daily_image_views = disk.daily_image_views;
        self.recent = disk.recent;
        self.positions = disk.positions;

        if !push_settings {
            // Pull preference toggles updated in other windows (keep live per-window speed intact).
            self.language = disk.language;
            self.visualizer = disk.visualizer;
            self.auto_subtitle = disk.auto_subtitle;
            self.remember_position = disk.remember_position;
            self.image_new_window = disk.image_new_window;
            self.video_new_window = disk.video_new_window;
            self.video_bar_full_width = disk.video_bar_full_width;
            self.video_quality = disk.video_quality;
            self.open_last_on_start = disk.open_last_on_start;
            self.seek_step_secs = disk.seek_step_secs;
            self.subtitle_size = disk.subtitle_size;
            self.accent = disk.accent;
            self.spatial = disk.spatial;
        }

        *delta = StatsDelta::default();
    }

    pub fn push_recent(&mut self, path: &str) {
        self.recent.retain(|p| !p.eq_ignore_ascii_case(path));
        self.recent.insert(0, path.to_string());
        if self.recent.len() > 60 {
            self.recent.truncate(60);
        }
    }

    pub fn record_playback_seconds(&mut self, date_key: &str, secs: f64) {
        if secs <= 0.0 || !secs.is_finite() {
            return;
        }
        let entry = self.daily_minutes.entry(date_key.to_string()).or_insert(0.0);
        *entry += secs / 60.0;
        trim_map(&mut self.daily_minutes);
    }

    pub fn record_video_seconds(&mut self, date_key: &str, secs: f64) {
        if secs <= 0.0 || !secs.is_finite() {
            return;
        }
        let entry = self.daily_video_minutes.entry(date_key.to_string()).or_insert(0.0);
        *entry += secs / 60.0;
        trim_map(&mut self.daily_video_minutes);
        self.record_playback_seconds(date_key, secs);
    }

    pub fn record_audio_seconds(&mut self, date_key: &str, secs: f64) {
        if secs <= 0.0 || !secs.is_finite() {
            return;
        }
        let entry = self.daily_audio_minutes.entry(date_key.to_string()).or_insert(0.0);
        *entry += secs / 60.0;
        trim_map(&mut self.daily_audio_minutes);
        self.record_playback_seconds(date_key, secs);
    }

    pub fn record_video_play(&mut self, date_key: &str) {
        let entry = self.daily_video_plays.entry(date_key.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        trim_map(&mut self.daily_video_plays);
    }

    pub fn record_audio_play(&mut self, date_key: &str) {
        let entry = self.daily_audio_plays.entry(date_key.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        trim_map(&mut self.daily_audio_plays);
    }

    pub fn record_image_view(&mut self, date_key: &str) {
        let entry = self.daily_image_views.entry(date_key.to_string()).or_insert(0);
        *entry = entry.saturating_add(1);
        trim_map(&mut self.daily_image_views);
    }

    pub fn reset_stats(&mut self) {
        self.daily_minutes.clear();
        self.daily_video_minutes.clear();
        self.daily_audio_minutes.clear();
        self.daily_video_plays.clear();
        self.daily_audio_plays.clear();
        self.daily_image_views.clear();
    }
}

fn trim_map<V>(map: &mut BTreeMap<String, V>) {
    while map.len() > 180 {
        if let Some(first_key) = map.keys().next().cloned() {
            map.remove(&first_key);
        } else {
            break;
        }
    }
}
