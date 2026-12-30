use std::sync::atomic::{AtomicU8, Ordering};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum AccentTheme {
    #[default]
    Coral,
    Blue,
    Emerald,
    Violet,
}

impl AccentTheme {
    pub fn cycle(self) -> Self {
        match self {
            AccentTheme::Coral => AccentTheme::Blue,
            AccentTheme::Blue => AccentTheme::Emerald,
            AccentTheme::Emerald => AccentTheme::Violet,
            AccentTheme::Violet => AccentTheme::Coral,
        }
    }

    pub fn label(self, ar: bool) -> &'static str {
        match (self, ar) {
            (AccentTheme::Coral, true) => "مرجاني",
            (AccentTheme::Coral, false) => "Coral",
            (AccentTheme::Blue, true) => "أزرق",
            (AccentTheme::Blue, false) => "Blue",
            (AccentTheme::Emerald, true) => "زمردي",
            (AccentTheme::Emerald, false) => "Emerald",
            (AccentTheme::Violet, true) => "بنفسجي",
            (AccentTheme::Violet, false) => "Violet",
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            AccentTheme::Coral => 0,
            AccentTheme::Blue => 1,
            AccentTheme::Emerald => 2,
            AccentTheme::Violet => 3,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => AccentTheme::Blue,
            2 => AccentTheme::Emerald,
            3 => AccentTheme::Violet,
            _ => AccentTheme::Coral,
        }
    }
}

static ACTIVE_ACCENT: AtomicU8 = AtomicU8::new(0);

pub fn set_accent(theme: AccentTheme) {
    ACTIVE_ACCENT.store(theme.to_u8(), Ordering::Relaxed);
}

pub fn accent() -> D2D1_COLOR_F {
    match AccentTheme::from_u8(ACTIVE_ACCENT.load(Ordering::Relaxed)) {
        AccentTheme::Coral => rgb(0xE86E42),
        AccentTheme::Blue => rgb(0x4C9AFF),
        AccentTheme::Emerald => rgb(0x34B37E),
        AccentTheme::Violet => rgb(0x9B6BFF),
    }
}

pub fn accent_soft() -> D2D1_COLOR_F {
    match AccentTheme::from_u8(ACTIVE_ACCENT.load(Ordering::Relaxed)) {
        AccentTheme::Coral => rgb(0xF7AD88),
        AccentTheme::Blue => rgb(0x94C5FF),
        AccentTheme::Emerald => rgb(0x7ADBB0),
        AccentTheme::Violet => rgb(0xC6A8FF),
    }
}

pub fn accent_dim() -> D2D1_COLOR_F {
    match AccentTheme::from_u8(ACTIVE_ACCENT.load(Ordering::Relaxed)) {
        AccentTheme::Coral => rgba(0xE86E42, 0.22),
        AccentTheme::Blue => rgba(0x4C9AFF, 0.22),
        AccentTheme::Emerald => rgba(0x34B37E, 0.22),
        AccentTheme::Violet => rgba(0x9B6BFF, 0.22),
    }
}

pub const fn rgba(hex: u32, alpha: f32) -> D2D1_COLOR_F {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F { r, g, b, a: alpha }
}

pub const fn rgb(hex: u32) -> D2D1_COLOR_F {
    rgba(hex, 1.0)
}

// Warm espresso + coral/peach palette directly sampled from blockit screenshots & vlapr logo
pub const BG: D2D1_COLOR_F = rgb(0x1B1714);
#[allow(dead_code)]
pub const BG_GRID: D2D1_COLOR_F = rgba(0x3A322C, 0.34);
#[allow(dead_code)]
pub const BG_GRID_DOT: D2D1_COLOR_F = rgba(0x554940, 0.45);
pub const SURFACE: D2D1_COLOR_F = rgb(0x2A231F);
pub const SURFACE_DEEP: D2D1_COLOR_F = rgb(0x211C18);
pub const SURFACE_ELEVATED: D2D1_COLOR_F = rgb(0x352C26);
pub const SURFACE_HOVER: D2D1_COLOR_F = rgb(0x41362F);
pub const BORDER: D2D1_COLOR_F = rgb(0x463B33);
pub const BORDER_SUBTLE: D2D1_COLOR_F = rgba(0x5A4C42, 0.45);

#[allow(dead_code)]
pub const ACCENT_CORAL: D2D1_COLOR_F = rgb(0xE86E42);
#[allow(dead_code)]
pub const ACCENT_CORAL_BRIGHT: D2D1_COLOR_F = rgb(0xF27D52);
#[allow(dead_code)]
pub const ACCENT_PEACH: D2D1_COLOR_F = rgb(0xF7AD88);
#[allow(dead_code)]
pub const ACCENT_PEACH_SOFT: D2D1_COLOR_F = rgb(0xF49C78);
#[allow(dead_code)]
pub const ACCENT_DIM: D2D1_COLOR_F = rgba(0xE86E42, 0.22);

pub const CREAM: D2D1_COLOR_F = rgb(0xF5EBE1);
pub const CREAM_MUTED: D2D1_COLOR_F = rgb(0xC6B9AE);
pub const TEXT_MUTED: D2D1_COLOR_F = rgb(0x8D8177);
pub const TEXT_DARK: D2D1_COLOR_F = rgb(0x1B1714);
pub const TICK_INACTIVE: D2D1_COLOR_F = rgb(0x4D423A);
pub const NAV_PILL_BG: D2D1_COLOR_F = rgba(0x2D2520, 0.96);
pub const HUD_OVERLAY: D2D1_COLOR_F = rgba(0x1B1714, 0.80);
pub const SUB_BG: D2D1_COLOR_F = rgba(0x171310, 0.72);
pub const DANGER: D2D1_COLOR_F = rgb(0xDF5A47);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Language {
    Ar,
    En,
}

impl Language {
    pub fn is_rtl(self) -> bool {
        matches!(self, Language::Ar)
    }

    pub fn toggle(self) -> Self {
        match self {
            Language::Ar => Language::En,
            Language::En => Language::Ar,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Strings {
    pub tab_player: &'static str,
    pub tab_playlist: &'static str,
    pub tab_library: &'static str,
    pub tab_stats: &'static str,

    pub drop_title: &'static str,
    pub drop_hint: &'static str,
    pub open_file: &'static str,
    pub open_folder: &'static str,
    pub load_sub: &'static str,
    pub clear_sub: &'static str,

    pub volume: &'static str,
    pub speed: &'static str,
    pub aspect: &'static str,
    pub zoom: &'static str,
    pub slideshow: &'static str,
    pub muted: &'static str,
    pub playing: &'static str,
    pub paused: &'static str,
    pub stopped: &'static str,
    pub ready: &'static str,
    pub error_open: &'static str,

    pub playlist_title: &'static str,
    pub add_files: &'static str,
    pub add_folder: &'static str,
    pub clear_list: &'static str,
    pub new_list: &'static str,
    pub empty_playlist: &'static str,
    pub items_label: &'static str,
    pub remove: &'static str,
    pub move_up: &'static str,
    pub move_down: &'static str,

    pub library_title: &'static str,
    pub filter_all: &'static str,
    pub filter_video: &'static str,
    pub filter_audio: &'static str,
    pub filter_image: &'static str,
    pub filter_playlist: &'static str,
    pub added_to_list: &'static str,
    pub search_hint: &'static str,
    pub empty_library: &'static str,
    pub scan_folder: &'static str,
    pub recent_files: &'static str,
    pub library_folders: &'static str,
    pub play_all: &'static str,

    pub stats_title: &'static str,
    pub today_label: &'static str,
    pub total_label: &'static str,
    pub minutes_short: &'static str,
    pub settings_title: &'static str,
    pub visualizer_mode: &'static str,
    pub vis_bars: &'static str,
    pub vis_dots: &'static str,
    pub vis_wave: &'static str,
    pub vis_off: &'static str,
    pub auto_subtitle: &'static str,
    pub sub_size: &'static str,
    pub size_sm: &'static str,
    pub size_md: &'static str,
    pub size_lg: &'static str,
    pub seek_step: &'static str,
    pub remember_pos: &'static str,
    pub open_image_mode: &'static str,
    pub open_video_mode: &'static str,
    pub startup_label: &'static str,
    pub startup_home: &'static str,
    pub startup_last: &'static str,
    pub same_window: &'static str,
    pub new_window: &'static str,
    pub sec_windows: &'static str,
    pub sec_playback: &'static str,
    pub sec_data: &'static str,
    pub set_default_btn: &'static str,
    pub recent_history: &'static str,
    pub saved_positions: &'static str,
    pub usage_stats: &'static str,
    pub clear_btn: &'static str,
    pub reset_btn: &'static str,
    pub cleared_recent_toast: &'static str,
    pub cleared_pos_toast: &'static str,
    pub reset_stats_toast: &'static str,
    pub stat_month: &'static str,
    pub stat_tracks: &'static str,
    pub stat_videos: &'static str,
    pub stat_photos: &'static str,
    pub hours_short: &'static str,
    pub pinned_toast: &'static str,
    pub unpinned_toast: &'static str,
    pub lang_label: &'static str,
    pub on: &'static str,
    pub off: &'static str,
    pub register_assoc: &'static str,
    pub assoc_done: &'static str,
    pub mini_player: &'static str,
    pub fullscreen: &'static str,
    pub shuffle: &'static str,
    pub repeat_off: &'static str,
    pub repeat_all: &'static str,
    pub repeat_one: &'static str,
    pub rotate: &'static str,
    pub reset_view: &'static str,
    pub aspect_auto: &'static str,
    pub aspect_fill: &'static str,
    pub aspect_stretch: &'static str,
    pub aspect_16_9: &'static str,
    pub aspect_4_3: &'static str,
    pub shortcuts_hint: &'static str,
    pub now_playing: &'static str,
    pub subtitle_loaded: &'static str,
    pub subtitle_none: &'static str,
    pub default_list_1: &'static str,
    pub default_list_2: &'static str,
    pub default_list_3: &'static str,
    pub image_kind: &'static str,
    pub video_kind: &'static str,
    pub audio_kind: &'static str,
    pub month_names: [&'static str; 12],
}

pub const STR_AR: Strings = Strings {
    tab_player: "المشغّل",
    tab_playlist: "القوائم",
    tab_library: "المكتبة",
    tab_stats: "الإعدادات",

    drop_title: "اسحب ملف فيديو أو صوت أو صورة هنا",
    drop_hint: "MP4 • MKV • AVI • MP3 • FLAC • WAV • PNG • JPG • GIF • WebP",
    open_file: "فتح ملف",
    open_folder: "فتح مجلد",
    load_sub: "تحميل ترجمة",
    clear_sub: "إزالة الترجمة",

    volume: "الصوت",
    speed: "السرعة",
    aspect: "الأبعاد",
    zoom: "التكبير",
    slideshow: "عرض تلقائي",
    muted: "كتم",
    playing: "يعمل الآن",
    paused: "موقوف",
    stopped: "متوقف",
    ready: "جاهز",
    error_open: "تعذّر تشغيل هذا الملف — تحقق من الصيغة أو الكودك",

    playlist_title: "قوائم التشغيل",
    add_files: "إضافة ملفات",
    add_folder: "إضافة مجلد",
    clear_list: "مسح القائمة",
    new_list: "قائمة +",
    empty_playlist: "القائمة فارغة — أضف ملفات أو اسحبها إلى النافذة",
    items_label: "ملف",
    remove: "حذف",
    move_up: "أعلى",
    move_down: "أسفل",

    library_title: "مكتبة الوسائط",
    filter_all: "الكل",
    filter_video: "فيديو",
    filter_audio: "صوت",
    filter_image: "صور",
    filter_playlist: "القوائم",
    added_to_list: "أُضيف إلى القائمة",
    search_hint: "ابحث في الملفات...",
    empty_library: "لا توجد ملفات مطابقة — أضف مجلد وسائط من الزر بالأعلى",
    scan_folder: "إضافة مجلد للمكتبة",
    recent_files: "تم تشغيله مؤخراً",
    library_folders: "المجلدات",
    play_all: "تشغيل الكل",

    stats_title: "نشاط المشاهدة والاستماع",
    today_label: "اليوم",
    total_label: "الإجمالي",
    minutes_short: "د",
    settings_title: "الإعدادات",
    visualizer_mode: "نمط الموجات الصوتية",
    vis_bars: "أعمدة",
    vis_dots: "نقاط",
    vis_wave: "موجة",
    vis_off: "إيقاف",
    auto_subtitle: "تحميل الترجمة تلقائياً",
    sub_size: "حجم الترجمة",
    size_sm: "صغير",
    size_md: "وسط",
    size_lg: "كبير",
    seek_step: "خطوة التقديم",
    remember_pos: "حفظ موضع المشاهدة",
    open_image_mode: "فتح الصور",
    open_video_mode: "فتح الفيديو",
    startup_label: "عند فتح البرنامج",
    startup_home: "الرئيسية",
    startup_last: "آخر ملف",
    same_window: "نفس النافذة",
    new_window: "نافذة جديدة",
    sec_windows: "النوافذ والفتح",
    sec_playback: "الصوت والفيديو",
    sec_data: "البيانات والتطبيق",
    set_default_btn: "تعيين كافتراضي (Windows)",
    recent_history: "السجل الأخير",
    saved_positions: "مواضع التوقف",
    usage_stats: "إحصائيات الاستخدام",
    clear_btn: "مسح",
    reset_btn: "تصفير",
    cleared_recent_toast: "تم مسح السجل الأخير",
    cleared_pos_toast: "تم مسح مواضع التوقف المحفوظة",
    reset_stats_toast: "تم تصفير الإحصائيات",
    stat_month: "الشهر",
    stat_tracks: "أغاني",
    stat_videos: "مقاطع",
    stat_photos: "صورة",
    hours_short: "س",
    pinned_toast: "مثبّت — الملف التالي يفتح في نافذة جديدة",
    unpinned_toast: "تم إلغاء التثبيت",
    lang_label: "اللغة",
    on: "مفعّل",
    off: "معطّل",
    register_assoc: "إضافة لقائمة فتح باستخدام (Open With)",
    assoc_done: "تم تسجيل Vlapr بنجاح",
    mini_player: "نافذة مصغّرة",
    fullscreen: "ملء الشاشة",
    shuffle: "خلط",
    repeat_off: "تكرار: لا",
    repeat_all: "تكرار: الكل",
    repeat_one: "تكرار: واحد",
    rotate: "تدوير",
    reset_view: "ملاءمة",
    aspect_auto: "تلقائي",
    aspect_fill: "ملء",
    aspect_stretch: "تمديد",
    aspect_16_9: "16:9",
    aspect_4_3: "4:3",
    shortcuts_hint: "Space تشغيل • ←/→ تقديم • ↑/↓ صوت • F11 ملء الشاشة • M كتم • P مصغّر",
    now_playing: "قيد التشغيل",
    subtitle_loaded: "ترجمة",
    subtitle_none: "بلا ترجمة",
    default_list_1: "القائمة 1",
    default_list_2: "القائمة 2",
    default_list_3: "القائمة 3",
    image_kind: "صورة",
    video_kind: "فيديو",
    audio_kind: "صوت",
    month_names: [
        "يناير", "فبراير", "مارس", "أبريل", "مايو", "يونيو",
        "يوليو", "أغسطس", "سبتمبر", "أكتوبر", "نوفمبر", "ديسمبر",
    ],
};

pub const STR_EN: Strings = Strings {
    tab_player: "Player",
    tab_playlist: "Playlists",
    tab_library: "Library",
    tab_stats: "Settings",

    drop_title: "Drop a video, audio, or image file here",
    drop_hint: "MP4 • MKV • AVI • MP3 • FLAC • WAV • PNG • JPG • GIF • WebP",
    open_file: "Open File",
    open_folder: "Open Folder",
    load_sub: "Load Sub",
    clear_sub: "Clear Sub",

    volume: "Volume",
    speed: "Speed",
    aspect: "Aspect",
    zoom: "Zoom",
    slideshow: "Slideshow",
    muted: "Muted",
    playing: "Playing",
    paused: "Paused",
    stopped: "Stopped",
    ready: "Ready",
    error_open: "Unable to play this file — check format or system codecs",

    playlist_title: "Playlists",
    add_files: "Add Files",
    add_folder: "Add Folder",
    clear_list: "Clear",
    new_list: "+ List",
    empty_playlist: "Playlist is empty — add files or drag them onto the window",
    items_label: "items",
    remove: "Remove",
    move_up: "Up",
    move_down: "Down",

    library_title: "Media Library",
    filter_all: "All",
    filter_video: "Video",
    filter_audio: "Audio",
    filter_image: "Images",
    filter_playlist: "Playlists",
    added_to_list: "Added to playlist",
    search_hint: "Search files...",
    empty_library: "No matching files — add a media folder above",
    scan_folder: "Add Folder",
    recent_files: "Recently Played",
    library_folders: "Folders",
    play_all: "Play All",

    stats_title: "Playback Activity",
    today_label: "Today",
    total_label: "Total",
    minutes_short: "min",
    settings_title: "Settings",
    visualizer_mode: "Audio Visualizer",
    vis_bars: "Bars",
    vis_dots: "Dots",
    vis_wave: "Wave",
    vis_off: "Off",
    auto_subtitle: "Auto subtitles",
    sub_size: "Subtitle size",
    size_sm: "Small",
    size_md: "Medium",
    size_lg: "Large",
    seek_step: "Seek step",
    remember_pos: "Remember position",
    open_image_mode: "Open images",
    open_video_mode: "Open videos",
    startup_label: "On startup",
    startup_home: "Home",
    startup_last: "Last file",
    same_window: "Same window",
    new_window: "New window",
    sec_windows: "Windows & Opening",
    sec_playback: "Audio & Video",
    sec_data: "Data & App",
    set_default_btn: "Set Default (Windows)",
    recent_history: "Recent history",
    saved_positions: "Saved positions",
    usage_stats: "Usage stats",
    clear_btn: "Clear",
    reset_btn: "Reset",
    cleared_recent_toast: "Recent history cleared",
    cleared_pos_toast: "Saved positions cleared",
    reset_stats_toast: "Stats reset",
    stat_month: "Month",
    stat_tracks: "tracks",
    stat_videos: "videos",
    stat_photos: "photos",
    hours_short: "h",
    pinned_toast: "Pinned — next file opens in new window",
    unpinned_toast: "Unpinned",
    lang_label: "Language",
    on: "On",
    off: "Off",
    register_assoc: "Register in Open With menu",
    assoc_done: "Vlapr registered successfully",
    mini_player: "Mini Player",
    fullscreen: "Fullscreen",
    shuffle: "Shuffle",
    repeat_off: "Repeat: Off",
    repeat_all: "Repeat: All",
    repeat_one: "Repeat: One",
    rotate: "Rotate",
    reset_view: "Fit",
    aspect_auto: "Auto",
    aspect_fill: "Fill",
    aspect_stretch: "Stretch",
    aspect_16_9: "16:9",
    aspect_4_3: "4:3",
    shortcuts_hint: "Space Play • ←/→ Seek • ↑/↓ Vol • F11 Fullscreen • M Mute • P Mini",
    now_playing: "Now Playing",
    subtitle_loaded: "Subs",
    subtitle_none: "No Subs",
    default_list_1: "List 1",
    default_list_2: "List 2",
    default_list_3: "List 3",
    image_kind: "Image",
    video_kind: "Video",
    audio_kind: "Audio",
    month_names: [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun",
        "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
};

pub fn strings(lang: Language) -> &'static Strings {
    match lang {
        Language::Ar => &STR_AR,
        Language::En => &STR_EN,
    }
}
