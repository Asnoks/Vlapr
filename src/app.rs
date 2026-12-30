use crate::config::{AppConfig, AspectMode, EqPreset, Playlist, RepeatMode, SpatialMode, StatsDelta, SubtitleSize, VisualizerMode};
use crate::cover_art::{extract_audio_meta, AudioMeta};
use crate::media_types::{
    classify_path, display_name, file_ext_upper, find_matching_subtitle, format_time,
    is_playlist_path, is_subtitle_path, list_siblings_of_kind, parse_m3u, scan_folder_media,
    write_m3u, MediaKind,
};
use crate::media_player::MediaPlayer;
use crate::renderer::{cover_rect, fit_rect, FontKind, RectF, Renderer, TextAlign};
use crate::seek_thumb::SeekThumbCache;
use crate::smtc::SmtcController;
use crate::subtitle::SubtitleTrack;
use crate::theme::{self, strings, Language};
use crate::updater::{UpdateState, Updater};
use crate::visualizer::{AudioVisualizer, BAND_COUNT};
use crate::wic_image::{
    create_wic_factory, decode_image_file, decode_image_memory, decode_png_memory, save_bgra_image,
    save_bgra_png, DecodedFrame, LoadedImage,
};
use crate::win_dialogs::{
    copy_image_to_clipboard, copy_text_to_clipboard, format_file_size, modified_date_string,
    move_to_recycle_bin, reveal_in_explorer, set_desktop_wallpaper, set_window_title,
    timestamp_filename_stamp, today_key, today_parts, ContextChoice, ContextMenuState,
    TB_BTN_NEXT, TB_BTN_PLAY_PAUSE, TB_BTN_PREV,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Instant;
use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::Graphics::Imaging::IWICImagingFactory;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, VK_BACK, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_OEM_MINUS, VK_OEM_PLUS,
    VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, GetWindowPlacement, GetWindowRect, IsZoomed, SendMessageW,
    SetPropW, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_STYLE, HWND_NOTOPMOST, HWND_TOP,
    HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MAXIMIZE, SW_RESTORE,
    WINDOWPLACEMENT, WS_CLIPCHILDREN, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_VISIBLE,
};

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(u_period: u32) -> u32;
    fn timeEndPeriod(u_period: u32) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
const ES_DISPLAY_REQUIRED: u32 = 0x0000_0002;
const ES_CONTINUOUS: u32 = 0x8000_0000;

pub const PROP_KIND_VAL_HOME: usize = 1;
pub const PROP_KIND_VAL_VIDEO: usize = 2;
pub const PROP_KIND_VAL_AUDIO: usize = 3;
pub const PROP_KIND_VAL_IMAGE: usize = 4;

const BANANA_PNG: &[u8] = include_bytes!("../assets/banana_mark.png");
const WORDMARK_PNG: &[u8] = include_bytes!("../assets/vlapr_wordmark.png");
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/vlapr_icon.png");

pub const HUB_W: i32 = 1080;
pub const HUB_H: i32 = 690;
pub const AUDIO_W: i32 = 420;
pub const AUDIO_H: i32 = 481;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Player = 0,
    Browse = 1,
    Stats = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BrowseFilter {
    All,
    Video,
    Audio,
    Image,
    Playlists,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibSort {
    Name,
    Newest,
    Size,
}

impl LibSort {
    fn cycle(self) -> Self {
        match self {
            LibSort::Name => LibSort::Newest,
            LibSort::Newest => LibSort::Size,
            LibSort::Size => LibSort::Name,
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum FadeState {
    None,
    FadeOutToPause(f32),
    FadeIn(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    WinMin,
    WinMax,
    WinClose,
    AppUpdate,
    ToggleLang,
    CycleAccent,
    ToggleMini,
    ToggleFullscreen,
    GoHub,
    ToggleQueue,
    TogglePin,
    Tab(Tab),

    OpenFile,
    OpenFolder,

    PlayPause,
    Stop,
    Prev,
    Next,
    ToggleMute,
    ToggleShuffle,
    CycleRepeat,
    CycleSpeed,
    CycleSpatial,
    CycleEq,
    CycleAspect,
    CycleVisualizer,
    ZoomIn,
    ZoomOut,
    RotateImage,
    FlipH,
    FlipV,
    ToggleImgInfo,
    ToggleCrop,
    ToggleFilmstrip,
    JumpImgSibling(usize),
    ResetImage,
    #[allow(dead_code)]
    ToggleSlideshow,
    Noop,

    SeekBar,
    VolumeDial,
    ImageCanvas,

    SelectPlaylist(usize),
    NewPlaylist,
    RenamePlaylistStart,
    DeleteActivePlaylist,
    PlaylistAddFiles,
    PlaylistAddFolder,
    ImportM3u,
    ExportM3u,
    PlaylistClear,
    PlaylistPlay(usize),
    PlaylistDragHandle(usize),
    QueueSearchBox,
    PlaylistRemove(usize),
    PlaylistMoveUp(usize),
    PlaylistMoveDown(usize),

    LibFilter(BrowseFilter),
    CycleLibSort,
    LibAddFolder,
    LibPlayAll,
    LibSearchBox,
    LibOpenItem(usize),
    LibAddToPlaylist(usize),
    LibRemoveFolder(usize),

    ToggleAutoSub,
    CycleSubSize,
    CycleSeekStep,
    ToggleRememberPos,
    ToggleImageNewWin,
    ToggleVideoNewWin,
    ToggleVideoBarWidth,
    CycleVideoQuality,
    ToggleOpenLast,
    ClearRecent,
    ClearPositions,
    ResetStats,
    OpenDefaultApps,
}

#[derive(Clone, Debug)]
struct HitZone {
    rect: RectF,
    action: Action,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PendingCommand {
    OpenFile { autoplay: bool },
    OpenFolder { autoplay: bool },
    #[allow(dead_code)]
    LoadSubtitle,
    LibAddFolder,
    ImportM3u,
    ExportM3u,
    SaveImageAs,
    WinMin,
    WinMax,
    WinClose,
    ToggleFullscreen,
    ToggleMini,
    DragCaption,
    OpenDefaultApps,
    ResizeWindow(i32, i32),
    ShowContextMenu,
    SetMediaHotkeys(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragMode {
    None,
    Seek,
    Volume,
    PanImage,
    PanVideo,
    CropImage,
    ReorderPlaylist(usize),
}

pub struct App {
    hwnd: HWND,
    renderer: Renderer,
    wic: IWICImagingFactory,
    player: Option<MediaPlayer>,
    smtc: Option<SmtcController>,
    visualizer: AudioVisualizer,
    pub cfg: AppConfig,

    tab: Tab,
    current_path: Option<String>,
    current_kind: Option<MediaKind>,
    current_index: Option<usize>,
    loaded_image: Option<LoadedImage>,
    subtitle: Option<SubtitleTrack>,
    seek_thumbs: SeekThumbCache,
    audio_meta: AudioMeta,
    sub_offset_sec: f64,
    ab_start: Option<f64>,
    ab_end: Option<f64>,
    sleep_until: Option<Instant>,
    renaming_playlist: bool,
    rename_buf: String,
    chapters: Vec<(f64, String)>,

    // Per-mode UI state
    show_audio_queue: bool,
    compact_audio_window: bool,
    pinned: bool,

    // Image & Video folder browse state
    img_siblings: Vec<String>,
    img_sib_index: usize,
    vid_siblings: Vec<String>,
    vid_sib_index: usize,
    img_zoom: f32,
    img_pan_x: f32,
    img_pan_y: f32,
    img_rotation: f32,
    img_flip_h: bool,
    img_flip_v: bool,
    show_img_info: bool,
    crop_mode: bool,
    crop_start: (f32, f32),
    crop_end: (f32, f32),
    crop_has_sel: bool,
    show_filmstrip: bool,
    slideshow_active: bool,
    slideshow_elapsed: f32,

    // Video color adjustments + rotate/zoom/pan
    vid_brightness: f32,
    vid_contrast: f32,
    vid_saturation: f32,
    vid_rotate: i32,
    vid_zoom: f32,
    vid_pan_x: f32,
    vid_pan_y: f32,

    // Library state
    lib_filter: BrowseFilter,
    lib_sort: LibSort,
    lib_items: Vec<(String, u64, u64)>, // (path, size_bytes, mtime_secs)
    lib_search: String,
    lib_search_focused: bool,
    queue_search: String,
    queue_search_focused: bool,
    playlist_scroll: f32,
    lib_scroll: f32,
    fade: FadeState,

    // Interaction & window state
    hits: Vec<HitZone>,
    mouse_x: f32,
    mouse_y: f32,
    drag: DragMode,
    pan_last_x: f32,
    pan_last_y: f32,
    fullscreen: bool,
    mini_mode: bool,
    saved_rect: Option<RECT>,
    saved_wp: Option<WINDOWPLACEMENT>,
    saved_style: Option<isize>,
    saved_was_zoomed: bool,
    mini_saved_rect: Option<RECT>,
    mini_saved_was_zoomed: bool,
    last_mouse_move: Instant,
    last_video_poll: Instant,
    last_seek_time: Instant,
    scrub_target: Option<f64>,
    last_tick: Instant,
    last_save: Instant,
    last_stats_refresh: Instant,
    status_toast: Option<(String, Instant)>,
    play_anim: Option<(Instant, bool)>,
    video_ended: bool,
    error_banner: Option<String>,
    bars: [f32; BAND_COUNT],
    dirty: bool,
    needs_save: bool,
    playback_accum_sec: f64,
    pending_delta: StatsDelta,
    pending_resume_seek: Option<f64>,
    pending_cmds: Vec<PendingCommand>,
    high_res_timer: bool,
    exec_state_mode: u8,
    media_hotkeys_on: bool,
    tooltip_drawn_for_move: bool,
    cursor_hidden: bool,
    in_size_move: bool,
    last_hud_redraw: Instant,
    last_hud_hover_paint: Instant,
    last_hovered_action: Option<Action>,
    last_selection_batch: Option<Instant>,
    last_direct_open: Option<(Instant, String)>,
    selection_locked: bool,
    updater: Updater,
    last_update_state: UpdateState,
}

impl App {
    pub fn new(hwnd: HWND, dpi: f32) -> windows::core::Result<Self> {
        let mut renderer = Renderer::new(hwnd, dpi)?;
        let wic = create_wic_factory()?;
        let banana = decode_png_memory(&wic, BANANA_PNG);
        let wordmark = decode_png_memory(&wic, WORDMARK_PNG);
        renderer.load_brand_assets(banana.as_ref(), wordmark.as_ref());
        if let Some(icon_frame) = decode_png_memory(&wic, APP_ICON_PNG) {
            set_window_icon(hwnd, &icon_frame);
        }

        let mut player = Some(MediaPlayer::new(&renderer.d3d_device, &renderer.d3d_ctx, hwnd));
        let smtc = SmtcController::new(hwnd);
        let cfg = AppConfig::load();
        theme::set_accent(cfg.accent);
        renderer.set_video_quality(cfg.video_quality);
        let gpu_tier = crate::mpv_player::GpuTier::resolve(renderer.gpu_vram_mb, cfg.video_quality);
        if let Some(p) = player.as_mut() {
            p.set_gpu_tier(gpu_tier);
            p.set_spatial(cfg.spatial);
            p.set_eq(cfg.eq_preset);
        }

        let mut app = Self {
            hwnd,
            renderer,
            wic,
            player,
            smtc,
            visualizer: AudioVisualizer::new(),
            cfg,
            tab: Tab::Player,
            current_path: None,
            current_kind: None,
            current_index: None,
            loaded_image: None,
            subtitle: None,
            seek_thumbs: SeekThumbCache::new(hwnd),
            audio_meta: AudioMeta::default(),
            sub_offset_sec: 0.0,
            ab_start: None,
            ab_end: None,
            sleep_until: None,
            renaming_playlist: false,
            rename_buf: String::new(),
            chapters: Vec::new(),
            show_audio_queue: false,
            compact_audio_window: false,
            pinned: false,
            img_siblings: Vec::new(),
            img_sib_index: 0,
            vid_siblings: Vec::new(),
            vid_sib_index: 0,
            img_zoom: 1.0,
            img_pan_x: 0.0,
            img_pan_y: 0.0,
            img_rotation: 0.0,
            img_flip_h: false,
            img_flip_v: false,
            show_img_info: false,
            crop_mode: false,
            crop_start: (0.0, 0.0),
            crop_end: (0.0, 0.0),
            crop_has_sel: false,
            show_filmstrip: false,
            slideshow_active: false,
            slideshow_elapsed: 0.0,
            vid_brightness: 0.0,
            vid_contrast: 1.0,
            vid_saturation: 1.0,
            vid_rotate: 0,
            vid_zoom: 1.0,
            vid_pan_x: 0.0,
            vid_pan_y: 0.0,
            lib_filter: BrowseFilter::All,
            lib_sort: LibSort::Name,
            lib_items: Vec::new(),
            lib_search: String::new(),
            lib_search_focused: false,
            queue_search: String::new(),
            queue_search_focused: false,
            playlist_scroll: 0.0,
            lib_scroll: 0.0,
            fade: FadeState::None,
            hits: Vec::with_capacity(80),
            mouse_x: 0.0,
            mouse_y: 0.0,
            drag: DragMode::None,
            pan_last_x: 0.0,
            pan_last_y: 0.0,
            fullscreen: false,
            mini_mode: false,
            saved_rect: None,
            saved_wp: None,
            saved_style: None,
            saved_was_zoomed: false,
            mini_saved_rect: None,
            mini_saved_was_zoomed: false,
            last_mouse_move: Instant::now(),
            last_video_poll: Instant::now(),
            last_seek_time: Instant::now(),
            scrub_target: None,
            last_tick: Instant::now(),
            last_save: Instant::now(),
            last_stats_refresh: Instant::now(),
            status_toast: None,
            play_anim: None,
            video_ended: false,
            error_banner: None,
            bars: [0.0; BAND_COUNT],
            dirty: true,
            needs_save: false,
            playback_accum_sec: 0.0,
            pending_delta: StatsDelta::default(),
            pending_resume_seek: None,
            pending_cmds: Vec::new(),
            high_res_timer: false,
            exec_state_mode: 0,
            media_hotkeys_on: false,
            tooltip_drawn_for_move: false,
            cursor_hidden: false,
            in_size_move: false,
            last_hud_redraw: Instant::now(),
            last_hud_hover_paint: Instant::now(),
            last_hovered_action: None,
            last_selection_batch: None,
            last_direct_open: None,
            selection_locked: false,
            updater: Updater::new(),
            last_update_state: UpdateState::Idle,
        };
        app.rescan_library();
        app.sync_window_props();
        app.updater.spawn_background_check();
        Ok(app)
    }

    pub fn sync_window_props(&self) {
        let kind_val = match self.current_kind {
            None => PROP_KIND_VAL_HOME,
            Some(MediaKind::Video) => PROP_KIND_VAL_VIDEO,
            Some(MediaKind::Audio) => PROP_KIND_VAL_AUDIO,
            Some(MediaKind::Image) => PROP_KIND_VAL_IMAGE,
        };
        let pin_val: usize = if self.pinned && matches!(self.current_kind, Some(MediaKind::Image | MediaKind::Video)) {
            1
        } else {
            0
        };
        unsafe {
            let _ = SetPropW(
                self.hwnd,
                windows::core::w!("vlapr_kind"),
                HANDLE(kind_val as *mut _),
            );
            let _ = SetPropW(
                self.hwnd,
                windows::core::w!("vlapr_pinned"),
                HANDLE(pin_val as *mut _),
            );
        }
    }

    pub fn take_pending_commands(&mut self) -> Vec<PendingCommand> {
        std::mem::take(&mut self.pending_cmds)
    }

    pub fn active_playlist_name(&self) -> String {
        self.cfg.playlists[self.cfg.active_playlist].name.clone()
    }

    pub fn current_image_stem(&self) -> String {
        self.current_path
            .as_deref()
            .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
            .filter(|s| !s.is_empty())
            .unwrap_or("image")
            .to_string()
    }

    fn current_image_frame_owned(&self) -> Option<DecodedFrame> {
        let img = self.loaded_image.as_ref()?;
        let cur = img.current();
        if !cur.pixels.is_empty() {
            return Some(cur.clone());
        }
        let path_str = self.current_path.as_deref()?;
        let decoded = decode_image_file(&self.wic, Path::new(path_str), 4096)?;
        decoded.frames.into_iter().next()
    }

    pub fn save_current_image_as(&mut self, dest: &Path) {
        let ar = self.cfg.language.is_rtl();
        let Some(f) = self.current_image_frame_owned() else {
            return;
        };
        if save_bgra_image(&self.wic, dest, f.width, f.height, &f.pixels) {
            let fname = dest
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("image");
            self.toast(if ar {
                format!("تم حفظ الصورة: {fname}")
            } else {
                format!("Image saved: {fname}")
            });
        } else {
            self.toast(if ar { "تعذّر حفظ الصورة" } else { "Failed to save image" });
        }
        self.request_repaint();
    }

    pub fn import_m3u_file(&mut self, path: &Path) {
        let ar = self.cfg.language.is_rtl();
        let items = parse_m3u(path);
        if items.is_empty() {
            self.toast(if ar { "القائمة فارغة أو المسارات غير موجودة" } else { "Playlist empty or files missing" });
            return;
        }
        let pl = &mut self.cfg.playlists[self.cfg.active_playlist].items;
        let mut added = 0usize;
        for p in items {
            let s = p.to_string_lossy().into_owned();
            if !pl.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                pl.push(s);
                added += 1;
            }
        }
        self.needs_save = true;
        self.flush_position_and_stats();
        self.toast(if ar {
            format!("تم استيراد {added} ملف من M3U")
        } else {
            format!("Imported {added} items from M3U")
        });
        self.request_repaint();
    }

    pub fn export_m3u_file(&mut self, path: &Path) {
        let ar = self.cfg.language.is_rtl();
        let items = &self.cfg.playlists[self.cfg.active_playlist].items;
        if write_m3u(path, items) {
            self.toast(if ar { "تم تصدير القائمة بنجاح" } else { "Playlist exported" });
        } else {
            self.toast(if ar { "تعذّر تصدير القائمة" } else { "Failed to export playlist" });
        }
        self.request_repaint();
    }

    pub fn add_library_folder(&mut self, dir: PathBuf) {
        let s = dir.to_string_lossy().into_owned();
        if !self
            .cfg
            .library_folders
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&s))
        {
            self.cfg.library_folders.push(s);
            self.rescan_library();
            self.needs_save = true;
        }
        self.request_repaint();
    }

    pub fn load_subtitle_from_dialog(&mut self, path: &Path) {
        self.load_subtitle_path(path);
    }

    pub fn set_in_size_move(&mut self, active: bool) {
        self.in_size_move = active;
        if !active {
            self.request_repaint();
        }
    }

    pub fn is_in_size_move(&self) -> bool {
        self.in_size_move
    }

    pub fn is_fullscreen(&self) -> bool {
        self.fullscreen
    }

    pub fn should_hide_cursor(&self) -> bool {
        self.fullscreen
            && self.tab == Tab::Player
            && self.current_kind == Some(MediaKind::Video)
            && self.drag == DragMode::None
            && self.player.as_ref().map(|p| p.is_playing).unwrap_or(false)
            && self.last_mouse_move.elapsed().as_secs_f32() > 2.3
    }

    fn sync_cursor_visibility(&mut self) {
        let hide = self.should_hide_cursor();
        if hide != self.cursor_hidden {
            self.cursor_hidden = hide;
            unsafe {
                if hide {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(None);
                } else if let Ok(arrow) = windows::Win32::UI::WindowsAndMessaging::LoadCursorW(
                    None,
                    windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
                ) {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(arrow);
                }
            }
        }
    }

    pub fn is_playing_media(&self) -> bool {
        self.player.as_ref().map(|p| p.is_playing).unwrap_or(false)
    }

    pub fn handle_taskbar_btn(&mut self, btn_id: u32) {
        match btn_id {
            TB_BTN_PREV => self.execute_action(Action::Prev),
            TB_BTN_PLAY_PAUSE => self.execute_action(Action::PlayPause),
            TB_BTN_NEXT => self.execute_action(Action::Next),
            _ => {}
        }
        self.request_repaint();
    }

    pub fn handle_smtc_button(&mut self, kind: &str) {
        match kind {
            "play" => {
                if let Some(p) = self.player.as_mut() {
                    p.play();
                }
            }
            "pause" => {
                if let Some(p) = self.player.as_mut() {
                    p.pause();
                }
            }
            "stop" => self.execute_action(Action::Stop),
            "next" => self.execute_action(Action::Next),
            "prev" => self.execute_action(Action::Prev),
            _ => {}
        }
        self.request_repaint();
    }

    pub fn cancel_drag(&mut self) {
        self.drag = DragMode::None;
    }

    pub fn shutdown(&mut self) {
        self.set_high_res_timer(false);
        self.set_exec_state(0);
        if let Some(s) = self.smtc.as_mut() {
            s.clear();
        }
        self.flush_position_and_stats();
        if let Some(p) = self.player.as_mut() {
            p.stop();
        }
        self.renderer.clear_video_cache();
    }

    fn flush_position_and_stats(&mut self) {
        let key = today_key();
        if self.playback_accum_sec >= 0.25 {
            if self.pending_delta.date_key.is_empty() {
                self.pending_delta.date_key = key.clone();
            }
            match self.current_kind {
                Some(MediaKind::Video) => self.pending_delta.video_sec += self.playback_accum_sec,
                Some(MediaKind::Audio) => self.pending_delta.audio_sec += self.playback_accum_sec,
                _ => {}
            }
            self.playback_accum_sec = 0.0;
        }
        if self.cfg.remember_position {
            if let (Some(path), Some(MediaKind::Video | MediaKind::Audio), Some(p)) = (
                self.current_path.as_ref(),
                self.current_kind,
                self.player.as_ref(),
            ) {
                if p.loaded
                    && p.duration > 15.0
                    && p.position > 3.0
                    && p.position < p.duration - 5.0
                {
                    self.pending_delta.pos_updates.push((path.clone(), p.position));
                }
            }
        }
        if !self.pending_delta.is_empty() && self.pending_delta.date_key.is_empty() {
            self.pending_delta.date_key = key;
        }
        self.cfg.sync_with_disk(&mut self.pending_delta, self.needs_save);
        theme::set_accent(self.cfg.accent);
        self.renderer.set_video_quality(self.cfg.video_quality);
        let gpu_tier = crate::mpv_player::GpuTier::resolve(self.renderer.gpu_vram_mb, self.cfg.video_quality);
        if let Some(p) = self.player.as_mut() {
            p.set_gpu_tier(gpu_tier);
            p.set_spatial(self.cfg.spatial);
        }
        self.needs_save = false;
        self.last_save = Instant::now();
        self.last_stats_refresh = Instant::now();
    }

    fn set_high_res_timer(&mut self, enable: bool) {
        if self.high_res_timer == enable {
            return;
        }
        unsafe {
            if enable {
                let _ = timeBeginPeriod(1);
            } else {
                let _ = timeEndPeriod(1);
            }
        }
        self.high_res_timer = enable;
    }

    fn set_exec_state(&mut self, mode: u8) {
        if self.exec_state_mode == mode {
            return;
        }
        let flags = match mode {
            2 => ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED,
            1 => ES_CONTINUOUS | ES_SYSTEM_REQUIRED,
            _ => ES_CONTINUOUS,
        };
        unsafe {
            let _ = SetThreadExecutionState(flags);
        }
        self.exec_state_mode = mode;
    }

    fn sync_media_hotkeys(&mut self) {
        let want = matches!(self.current_kind, Some(MediaKind::Audio | MediaKind::Video));
        if want != self.media_hotkeys_on {
            self.media_hotkeys_on = want;
            self.pending_cmds.push(PendingCommand::SetMediaHotkeys(want));
        }
    }

    pub fn on_right_click(&mut self) {
        self.pending_cmds.push(PendingCommand::ShowContextMenu);
    }

    pub fn context_menu_state(&self) -> ContextMenuState {
        let is_playing = self.player.as_ref().map(|p| p.is_playing).unwrap_or(false);
        let sleep_mins_left = self
            .sleep_until
            .map(|t| {
                let rem = t.saturating_duration_since(Instant::now()).as_secs();
                ((rem + 59) / 60) as u32
            })
            .unwrap_or(0);
        let tracks = if self.current_kind == Some(MediaKind::Video) {
            self.player.as_ref().map(|p| p.audio_tracks()).unwrap_or_default()
        } else {
            Vec::new()
        };
        let audio_track_idx = tracks.iter().position(|(_, _, sel)| *sel).unwrap_or(0);
        ContextMenuState {
            is_video: self.current_kind == Some(MediaKind::Video),
            is_audio: self.current_kind == Some(MediaKind::Audio),
            is_image: self.current_kind == Some(MediaKind::Image),
            has_file: self.current_path.is_some(),
            is_playing,
            is_muted: self.cfg.muted,
            is_pinned: self.pinned,
            is_fullscreen: self.fullscreen,
            is_ar: self.cfg.language.is_rtl(),
            has_subtitle: self.subtitle.is_some(),
            ab_active: self.ab_start.is_some(),
            sleep_mins_left,
            audio_track_count: tracks.len(),
            audio_track_idx,
            spatial_mode: match self.cfg.spatial {
                SpatialMode::Off => 0,
                SpatialMode::Surround => 1,
                SpatialMode::Audio8D => 2,
            },
            eq_preset: self.cfg.eq_preset.as_u8(),
            vid_zoomed: self.vid_zoom > 1.01 || self.vid_rotate != 0,
        }
    }

    fn toggle_bookmark(&mut self) {
        let ar = self.cfg.language.is_rtl();
        let (Some(path), Some(p)) = (self.current_path.clone(), self.player.as_ref()) else {
            return;
        };
        if !p.loaded || p.duration <= 0.0 {
            return;
        }
        let pos = p.position;
        let list = self.cfg.bookmarks.entry(path).or_default();
        if let Some(i) = list.iter().position(|&b| (b - pos).abs() <= 3.0) {
            list.remove(i);
            self.toast(if ar { "تم حذف العلامة المرجعية" } else { "Bookmark removed" });
        } else {
            list.push(pos);
            list.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            self.toast(if ar {
                format!("تم حفظ علامة مرجعية عند {}", format_time(pos))
            } else {
                format!("Bookmark saved at {}", format_time(pos))
            });
        }
        self.needs_save = true;
        self.request_repaint();
    }

    fn jump_chapter_or_bookmark(&mut self, dir: isize) {
        let ar = self.cfg.language.is_rtl();
        let Some(p) = self.player.as_mut() else {
            return;
        };
        if !p.loaded || p.duration <= 0.0 {
            return;
        }
        let mut points: Vec<(f64, String)> = self.chapters.clone();
        if let Some(path) = self.current_path.as_deref() {
            if let Some(bms) = self.cfg.bookmarks.get(path) {
                for &b in bms {
                    points.push((
                        b,
                        if ar {
                            format!("علامة {}", format_time(b))
                        } else {
                            format!("Bookmark {}", format_time(b))
                        },
                    ));
                }
            }
        }
        if points.is_empty() {
            self.toast(if ar {
                "لا توجد فصول أو علامات مرجعية (اضغط K لإضافة علامة)"
            } else {
                "No chapters or bookmarks (press K to bookmark)"
            });
            return;
        }
        points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let cur = p.position;
        let target = if dir > 0 {
            points.iter().find(|(t, _)| *t > cur + 1.5).or_else(|| points.first())
        } else {
            points.iter().rev().find(|(t, _)| *t < cur - 2.5).or_else(|| points.last())
        };
        if let Some((t, lbl)) = target.cloned() {
            self.video_ended = false;
            p.seek(t);
            self.toast(format!("{lbl}  •  {}", format_time(t)));
            self.request_repaint();
        }
    }

    fn rotate_video_90(&mut self) {
        if self.current_kind != Some(MediaKind::Video) {
            return;
        }
        self.vid_rotate = (self.vid_rotate + 90) % 360;
        if let Some(p) = self.player.as_mut() {
            p.set_video_rotate(self.vid_rotate);
        }
        let ar = self.cfg.language.is_rtl();
        self.toast(if ar {
            format!("تدوير الفيديو: {}°", self.vid_rotate)
        } else {
            format!("Video Rotate: {}°", self.vid_rotate)
        });
        self.request_repaint();
    }

    fn adjust_video_zoom(&mut self, factor: f32) {
        if self.current_kind != Some(MediaKind::Video) {
            return;
        }
        let next = (self.vid_zoom * factor).clamp(1.0, 4.0);
        self.vid_zoom = if (next - 1.0).abs() < 0.04 { 1.0 } else { next };
        if self.vid_zoom <= 1.001 {
            self.vid_pan_x = 0.0;
            self.vid_pan_y = 0.0;
        } else {
            let max_pan = (self.renderer.width_dip.max(self.renderer.height_dip))
                * (self.vid_zoom - 1.0)
                * 0.55;
            self.vid_pan_x = self.vid_pan_x.clamp(-max_pan, max_pan);
            self.vid_pan_y = self.vid_pan_y.clamp(-max_pan, max_pan);
        }
        let ar = self.cfg.language.is_rtl();
        self.toast(if ar {
            format!("تكبير الفيديو: {:.0}%", self.vid_zoom * 100.0)
        } else {
            format!("Video Zoom: {:.0}%", self.vid_zoom * 100.0)
        });
        self.request_repaint();
    }

    fn reset_video_view(&mut self) {
        self.vid_zoom = 1.0;
        self.vid_pan_x = 0.0;
        self.vid_pan_y = 0.0;
        if self.vid_rotate != 0 {
            self.vid_rotate = 0;
            if let Some(p) = self.player.as_mut() {
                p.set_video_rotate(0);
            }
        }
        let ar = self.cfg.language.is_rtl();
        self.toast(if ar { "تمت إعادة ضبط الفيديو" } else { "Video view & colors reset" });
        self.request_repaint();
    }

    fn adjust_video_color(&mut self, db: f32, dc: f32, ds: f32) {
        self.vid_brightness = (self.vid_brightness + db).clamp(-0.4, 0.4);
        self.vid_contrast = (self.vid_contrast + dc).clamp(0.6, 1.6);
        self.vid_saturation = (self.vid_saturation + ds).clamp(0.0, 2.0);
        let ar = self.cfg.language.is_rtl();
        let msg = if db.abs() > 0.001 {
            let pct = (self.vid_brightness * 100.0).round() as i32;
            if ar { format!("السطوع: {pct:+}%") } else { format!("Brightness: {pct:+}%") }
        } else if dc.abs() > 0.001 {
            let pct = (self.vid_contrast * 100.0).round() as i32;
            if ar { format!("التباين: {pct}%") } else { format!("Contrast: {pct}%") }
        } else {
            let pct = (self.vid_saturation * 100.0).round() as i32;
            if ar { format!("التشبّع: {pct}%") } else { format!("Saturation: {pct}%") }
        };
        self.toast(msg);
        self.request_repaint();
    }

    pub fn handle_context_choice(&mut self, choice: ContextChoice) {
        let ar = self.cfg.language.is_rtl();
        match choice {
            ContextChoice::None => {}
            ContextChoice::PlayPause => self.execute_action(Action::PlayPause),
            ContextChoice::Next => self.execute_action(Action::Next),
            ContextChoice::Prev => self.execute_action(Action::Prev),
            ContextChoice::ToggleMute => self.execute_action(Action::ToggleMute),
            ContextChoice::TogglePin => self.execute_action(Action::TogglePin),
            ContextChoice::ToggleMini => self.execute_action(Action::ToggleMini),
            ContextChoice::ToggleFullscreen => self.execute_action(Action::ToggleFullscreen),
            ContextChoice::RotateImage => self.execute_action(Action::RotateImage),
            ContextChoice::FlipH => self.execute_action(Action::FlipH),
            ContextChoice::FlipV => self.execute_action(Action::FlipV),
            ContextChoice::ToggleImageInfo => self.execute_action(Action::ToggleImgInfo),
            ContextChoice::ToggleCrop => self.execute_action(Action::ToggleCrop),
            ContextChoice::ToggleFilmstrip => self.execute_action(Action::ToggleFilmstrip),
            ContextChoice::CopyImage => {
                if let Some(f) = self.current_image_frame_owned() {
                    if copy_image_to_clipboard(self.hwnd, f.width, f.height, &f.pixels) {
                        self.toast(if ar { "تم نسخ الصورة" } else { "Image copied" });
                    }
                }
            }
            ContextChoice::SaveImageAs => {
                if self.loaded_image.is_some() {
                    self.pending_cmds.push(PendingCommand::SaveImageAs);
                }
            }
            ContextChoice::SetWallpaper => {
                if let (Some(path_str), Some(f)) = (self.current_path.clone(), self.current_image_frame_owned()) {
                    if set_desktop_wallpaper(Path::new(&path_str), f.width, f.height, &f.pixels) {
                        self.toast(if ar { "تم تعيين الصورة كخلفية" } else { "Wallpaper updated" });
                    } else {
                        self.toast(if ar { "تعذّر تعيين الخلفية" } else { "Failed to set wallpaper" });
                    }
                }
            }
            ContextChoice::TakeScreenshot => self.take_video_screenshot(),
            ContextChoice::ToggleABRepeat => self.cycle_ab_repeat(),
            ContextChoice::SubDelayMinus => self.nudge_subtitle_offset(-0.5),
            ContextChoice::SubDelayPlus => self.nudge_subtitle_offset(0.5),
            ContextChoice::CycleSleepTimer => self.cycle_sleep_timer(),
            ContextChoice::CycleSpatial => self.execute_action(Action::CycleSpatial),
            ContextChoice::CycleEq => self.execute_action(Action::CycleEq),
            ContextChoice::RotateVideo => self.rotate_video_90(),
            ContextChoice::ResetVideoZoom => self.reset_video_view(),
            ContextChoice::CycleAudioTrack => {
                if let Some(p) = self.player.as_ref() {
                    let tracks = p.audio_tracks();
                    if tracks.len() > 1 {
                        let cur = tracks.iter().position(|(_, _, sel)| *sel).unwrap_or(0);
                        let next = (cur + 1) % tracks.len();
                        let (stream_idx, ref lbl, _) = tracks[next];
                        if p.select_audio_track(stream_idx) {
                            self.toast(if ar {
                                format!("المسار الصوتي: {lbl}")
                            } else {
                                format!("Audio track: {lbl}")
                            });
                        }
                    }
                }
            }
            ContextChoice::VidBrightPlus => self.adjust_video_color(0.1, 0.0, 0.0),
            ContextChoice::VidBrightMinus => self.adjust_video_color(-0.1, 0.0, 0.0),
            ContextChoice::VidContrastPlus => self.adjust_video_color(0.0, 0.1, 0.0),
            ContextChoice::VidContrastMinus => self.adjust_video_color(0.0, -0.1, 0.0),
            ContextChoice::VidSatPlus => self.adjust_video_color(0.0, 0.0, 0.2),
            ContextChoice::VidSatMinus => self.adjust_video_color(0.0, 0.0, -0.2),
            ContextChoice::VidColorReset => {
                self.vid_brightness = 0.0;
                self.vid_contrast = 1.0;
                self.vid_saturation = 1.0;
                self.toast(if ar { "تمت إعادة ضبط ألوان الفيديو" } else { "Video colors reset" });
                self.request_repaint();
            }
            ContextChoice::OpenFile => self.execute_action(Action::OpenFile),
            ContextChoice::OpenFolder => self.execute_action(Action::OpenFolder),
            ContextChoice::ToggleBookmark => self.toggle_bookmark(),
            ContextChoice::NextChapter => self.jump_chapter_or_bookmark(1),
            ContextChoice::PrevChapter => self.jump_chapter_or_bookmark(-1),
            ContextChoice::OpenDefaultApps => self.execute_action(Action::OpenDefaultApps),
            ContextChoice::RevealInExplorer => {
                if let Some(p) = self.current_path.as_ref() {
                    reveal_in_explorer(Path::new(p));
                }
            }
            ContextChoice::CopyPath => {
                if let Some(p) = self.current_path.as_ref() {
                    if copy_text_to_clipboard(self.hwnd, p) {
                        self.toast(if ar { "تم نسخ المسار" } else { "Path copied" });
                    }
                }
            }
            ContextChoice::DeleteToRecycleBin => {
                let Some(path_str) = self.current_path.clone() else {
                    return;
                };
                let target = PathBuf::from(&path_str);
                // Release media handle before asking Explorer to move the file to Recycle Bin.
                if matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) {
                    if let Some(p) = self.player.as_mut() {
                        p.stop();
                    }
                }
                if move_to_recycle_bin(self.hwnd, &target) {
                    if self.current_kind == Some(MediaKind::Image) {
                        self.img_siblings.retain(|x| !x.eq_ignore_ascii_case(&path_str));
                        if self.img_siblings.is_empty() {
                            self.current_path = None;
                            self.current_kind = None;
                            self.loaded_image = None;
                            self.renderer.upload_image(None);
                            self.sync_window_props();
                            self.sync_media_hotkeys();
                        } else {
                            self.img_sib_index %= self.img_siblings.len();
                            let next = self.img_siblings[self.img_sib_index].clone();
                            self.open_media_item(next, self.current_index);
                        }
                    } else {
                        let pl = &mut self.cfg.playlists[self.cfg.active_playlist].items;
                        pl.retain(|x| !x.eq_ignore_ascii_case(&path_str));
                        self.needs_save = true;
                        if pl.is_empty() {
                            self.current_path = None;
                            self.current_kind = None;
                            self.current_index = None;
                            self.renderer.clear_video_cache();
                            self.renderer.upload_cover(None);
                            self.sync_window_props();
                            self.sync_media_hotkeys();
                        } else {
                            let next_i = self.current_index.unwrap_or(0) % pl.len();
                            let next = pl[next_i].clone();
                            self.open_media_item(next, Some(next_i));
                        }
                    }
                    self.toast(if ar { "تم النقل إلى سلة المهملات" } else { "Moved to Recycle Bin" });
                } else if matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) {
                    // User cancelled deletion: reload the file safely.
                    self.open_media_item(path_str, self.current_index);
                }
            }
        }
        self.request_repaint();
    }

    pub fn handle_media_key(&mut self, hotkey_id: i32) {
        match hotkey_id {
            101 => self.execute_action(Action::PlayPause),
            102 => self.execute_action(Action::Next),
            103 => self.execute_action(Action::Prev),
            104 => self.execute_action(Action::Stop),
            _ => {}
        }
    }

    pub fn handle_app_command(&mut self, cmd: u32) -> bool {
        match cmd {
            11 => self.execute_action(Action::Next),           // APPCOMMAND_MEDIA_NEXTTRACK
            12 => self.execute_action(Action::Prev),           // APPCOMMAND_MEDIA_PREVIOUSTRACK
            13 => self.execute_action(Action::Stop),           // APPCOMMAND_MEDIA_STOP
            14 => self.execute_action(Action::PlayPause),      // APPCOMMAND_MEDIA_PLAY_PAUSE
            46 => {
                if let Some(p) = self.player.as_mut() {
                    p.play();
                }
                self.request_repaint();
            }
            47 => {
                if let Some(p) = self.player.as_mut() {
                    p.pause();
                }
                self.request_repaint();
            }
            _ => return false,
        }
        true
    }

    fn request_repaint(&mut self) {
        self.dirty = true;
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.status_toast = Some((msg.into(), Instant::now()));
        self.request_repaint();
    }

    pub fn on_resize(&mut self, pw: u32, ph: u32, dpi: f32) {
        self.renderer.resize(pw, ph, dpi);
        self.request_repaint();
    }

    pub fn handle_open_selection(&mut self, paths: Vec<PathBuf>) {
        let media_paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| classify_path(p).is_some())
            .collect();
        if media_paths.is_empty() {
            return;
        }
        let continuing = self
            .last_selection_batch
            .map(|t| t.elapsed().as_millis() <= 1500)
            .unwrap_or(false);
        self.last_selection_batch = Some(Instant::now());
        self.selection_locked = true;

        let pl_idx = self.cfg.active_playlist;
        let first_kind = classify_path(&media_paths[0]);

        if !continuing {
            // Start a fresh queue containing ONLY the selected files (no extra folder siblings!)
            self.cfg.playlists[pl_idx].items.clear();
            self.vid_siblings.clear();
            self.vid_sib_index = 0;
            self.img_siblings.clear();
            self.img_sib_index = 0;

            for mp in &media_paths {
                let s = mp.to_string_lossy().into_owned();
                if !self.cfg.playlists[pl_idx]
                    .items
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(&s))
                {
                    self.cfg.playlists[pl_idx].items.push(s.clone());
                    match classify_path(mp) {
                        Some(MediaKind::Video) => self.vid_siblings.push(s),
                        Some(MediaKind::Image) => self.img_siblings.push(s),
                        _ => {}
                    }
                }
            }
            if matches!(first_kind, Some(MediaKind::Audio)) {
                self.cfg.speed = 1.0;
                if !self.compact_audio_window && !self.fullscreen && !self.mini_mode {
                    self.compact_audio_window = true;
                    self.pending_cmds
                        .push(PendingCommand::ResizeWindow(AUDIO_W, AUDIO_H));
                }
            }
            if let Some(first) = self.cfg.playlists[pl_idx].items.first().cloned() {
                self.open_media_item(first, Some(0));
                self.tab = Tab::Player;
            }
        } else {
            // Append remaining files of the same Explorer multi-select batch without interrupting playback
            for mp in &media_paths {
                let s = mp.to_string_lossy().into_owned();
                if !self.cfg.playlists[pl_idx]
                    .items
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(&s))
                {
                    self.cfg.playlists[pl_idx].items.push(s.clone());
                    match classify_path(mp) {
                        Some(MediaKind::Video) => self.vid_siblings.push(s),
                        Some(MediaKind::Image) => self.img_siblings.push(s),
                        _ => {}
                    }
                }
            }
            let count = self.cfg.playlists[pl_idx].items.len();
            let ar = self.cfg.language.is_rtl();
            self.toast(if ar {
                format!("تم تشغيل {count} ملفات محددة فقط")
            } else {
                format!("Playing {count} selected files")
            });
        }
        self.needs_save = true;
        self.request_repaint();
    }

    pub fn handle_open_paths(&mut self, paths: Vec<PathBuf>, autoplay: bool) {
        self.handle_open_paths_ex(paths, autoplay, false);
    }

    pub fn handle_open_paths_ex(
        &mut self,
        paths: Vec<PathBuf>,
        autoplay: bool,
        adapt_window_size: bool,
    ) {
        // Auto-detect Windows Explorer multi-select via native "Open" / Enter:
        // Explorer invokes `vlapr.exe "%1"` once per selected file within a few hundred ms.
        // If a 2nd+ file arrives within 1500ms of the 1st direct open, convert into a dedicated
        // selection-only queue containing ONLY the selected files (no extra folder siblings!).
        if autoplay && adapt_window_size && paths.len() == 1 && classify_path(&paths[0]).is_some() {
            if let Some(t_sel) = self.last_selection_batch {
                if self.selection_locked && t_sel.elapsed().as_millis() <= 1500 {
                    self.handle_open_selection(paths);
                    return;
                }
            }
            if let Some((t0, first_path)) = self.last_direct_open.clone() {
                let incoming = paths[0].to_string_lossy().into_owned();
                if t0.elapsed().as_millis() <= 1500 && !first_path.eq_ignore_ascii_case(&incoming) {
                    // Promote [first_path, incoming] into a locked selection queue without restarting first_path!
                    self.selection_locked = true;
                    self.last_selection_batch = Some(Instant::now());
                    self.last_direct_open = None;
                    let pl_idx = self.cfg.active_playlist;
                    self.cfg.playlists[pl_idx].items = vec![first_path.clone(), incoming.clone()];
                    self.current_index = Some(0);
                    match classify_path(&paths[0]) {
                        Some(MediaKind::Video) => {
                            self.vid_siblings = vec![first_path, incoming];
                            self.vid_sib_index = 0;
                        }
                        Some(MediaKind::Image) => {
                            self.img_siblings = vec![first_path, incoming];
                            self.img_sib_index = 0;
                        }
                        _ => {}
                    }
                    let ar = self.cfg.language.is_rtl();
                    self.toast(if ar {
                        "تم تشغيل 2 ملفات محددة فقط"
                    } else {
                        "Playing 2 selected files"
                    });
                    self.needs_save = true;
                    self.request_repaint();
                    return;
                }
            }
            self.last_direct_open = Some((Instant::now(), paths[0].to_string_lossy().into_owned()));
        } else {
            self.last_direct_open = None;
        }
        self.selection_locked = false;
        let mut media_paths = Vec::new();
        for p in paths {
            if p.is_dir() {
                media_paths.extend(scan_folder_media(&p, 3, 250));
            } else if is_playlist_path(&p) {
                media_paths.extend(parse_m3u(&p));
            } else if is_subtitle_path(&p) {
                self.load_subtitle_path(&p);
            } else if classify_path(&p).is_some() {
                media_paths.push(p);
            }
        }
        if media_paths.is_empty() {
            return;
        }

        // When opening a single audio or image file directly, queue its folder siblings
        // so Next/Prev immediately browses songs or photos in that folder.
        let single_direct = media_paths.len() == 1 && autoplay && adapt_window_size;
        let first_kind = classify_path(&media_paths[0]);
        if single_direct && matches!(first_kind, Some(MediaKind::Audio)) {
            self.cfg.speed = 1.0;
            let siblings = list_siblings_of_kind(&media_paths[0], MediaKind::Audio, 200);
            let pl_idx = self.cfg.active_playlist;
            self.cfg.playlists[pl_idx].items = siblings
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            let target = media_paths[0].to_string_lossy().into_owned();
            let idx = self.cfg.playlists[pl_idx]
                .items
                .iter()
                .position(|x| x.eq_ignore_ascii_case(&target))
                .unwrap_or(0);
            self.open_media_item(target, Some(idx));
            self.tab = Tab::Player;
            if !self.compact_audio_window && !self.fullscreen && !self.mini_mode {
                self.compact_audio_window = true;
                self.pending_cmds
                    .push(PendingCommand::ResizeWindow(AUDIO_W, AUDIO_H));
            }
            self.needs_save = true;
            self.request_repaint();
            return;
        }
        if media_paths.len() == 1 && autoplay && matches!(first_kind, Some(MediaKind::Video)) {
            // Videos open standalone without adding to or playing through the music playlist
            let target = media_paths[0].to_string_lossy().into_owned();
            self.open_media_item(target, None);
            self.tab = Tab::Player;
            self.request_repaint();
            return;
        }

        let pl_idx = self.cfg.active_playlist;
        let first_new_index = self.cfg.playlists[pl_idx].items.len();
        let mut first_existing = None;
        for (i, mp) in media_paths.iter().enumerate() {
            let s = mp.to_string_lossy().into_owned();
            if let Some(pos) = self.cfg.playlists[pl_idx]
                .items
                .iter()
                .position(|x| x.eq_ignore_ascii_case(&s))
            {
                if i == 0 {
                    first_existing = Some(pos);
                }
            } else {
                self.cfg.playlists[pl_idx].items.push(s);
            }
        }
        self.needs_save = true;

        if autoplay {
            let idx = first_existing.unwrap_or(first_new_index);
            if idx < self.cfg.playlists[pl_idx].items.len() {
                let path = self.cfg.playlists[pl_idx].items[idx].clone();
                let kind = classify_path(Path::new(&path));
                self.open_media_item(path, Some(idx));
                self.tab = Tab::Player;
                if adapt_window_size && kind == Some(MediaKind::Audio) && !self.compact_audio_window && !self.fullscreen && !self.mini_mode {
                    self.compact_audio_window = true;
                    self.pending_cmds
                        .push(PendingCommand::ResizeWindow(AUDIO_W, AUDIO_H));
                }
            }
        }
        self.request_repaint();
    }

    fn load_subtitle_path(&mut self, path: &Path) {
        let s = strings(self.cfg.language);
        if let Some(track) = SubtitleTrack::load_file(path) {
            let label = format!("{}: {}", s.subtitle_loaded, track.name);
            self.subtitle = Some(track);
            self.sub_offset_sec = 0.0;
            if let Some(p) = self.player.as_mut() {
                p.set_external_sub_active(true);
                p.set_sub_delay(0.0);
            }
            self.toast(label);
        } else {
            self.toast(s.error_open);
        }
    }

    fn take_video_screenshot(&mut self) {
        let ar = self.cfg.language.is_rtl();
        if self.current_kind != Some(MediaKind::Video) {
            return;
        }
        let Some(p) = self.player.as_ref() else {
            return;
        };
        let Some((vw, vh, bgra)) = p.capture_video_bgra(&self.renderer.d3d_device, &self.renderer.d3d_ctx) else {
            self.toast(if ar { "تعذّر التقاط الصورة" } else { "Screenshot failed" });
            return;
        };
        let dir = std::env::var("USERPROFILE")
            .map(|u| PathBuf::from(u).join("Pictures").join("vlapr"))
            .unwrap_or_else(|_| PathBuf::from("."));
        let _ = std::fs::create_dir_all(&dir);
        let fname = format!("vlapr_{}.png", timestamp_filename_stamp());
        let out_path = dir.join(&fname);
        if save_bgra_png(&self.wic, &out_path, vw, vh, &bgra) {
            self.toast(if ar {
                format!("تم حفظ اللقطة: Pictures\\vlapr\\{fname}")
            } else {
                format!("Saved: Pictures\\vlapr\\{fname}")
            });
        } else {
            self.toast(if ar { "تعذّر حفظ اللقطة" } else { "Failed to save screenshot" });
        }
    }

    fn cycle_ab_repeat(&mut self) {
        let ar = self.cfg.language.is_rtl();
        let Some(p) = self.player.as_ref() else {
            return;
        };
        if !p.loaded || p.duration <= 0.0 {
            return;
        }
        let pos = p.position;
        match (self.ab_start, self.ab_end) {
            (None, _) => {
                self.ab_start = Some(pos);
                self.ab_end = None;
                self.toast(if ar {
                    format!("نقطة البداية A: {}", format_time(pos))
                } else {
                    format!("Loop start A: {}", format_time(pos))
                });
            }
            (Some(a), None) => {
                if pos > a + 0.4 {
                    self.ab_end = Some(pos);
                    self.toast(if ar {
                        format!("تكرار A-B: {} ← {}", format_time(a), format_time(pos))
                    } else {
                        format!("A-B Loop: {} -> {}", format_time(a), format_time(pos))
                    });
                } else {
                    self.ab_start = None;
                    self.ab_end = None;
                    self.toast(if ar { "تم إلغاء تكرار A-B" } else { "A-B Loop cleared" });
                }
            }
            (Some(_), Some(_)) => {
                self.ab_start = None;
                self.ab_end = None;
                self.toast(if ar { "تم إلغاء تكرار A-B" } else { "A-B Loop cleared" });
            }
        }
    }

    fn nudge_subtitle_offset(&mut self, delta: f64) {
        if self.subtitle.is_none() {
            return;
        }
        self.sub_offset_sec = ((self.sub_offset_sec + delta) * 10.0).round() / 10.0;
        let ar = self.cfg.language.is_rtl();
        self.toast(if ar {
            format!("توقيت الترجمة: {:+.1}s", self.sub_offset_sec)
        } else {
            format!("Subtitle sync: {:+.1}s", self.sub_offset_sec)
        });
    }

    fn cycle_sleep_timer(&mut self) {
        let ar = self.cfg.language.is_rtl();
        let cur_mins = self
            .sleep_until
            .map(|t| (t.saturating_duration_since(Instant::now()).as_secs() + 59) / 60)
            .unwrap_or(0);
        let next_mins = match cur_mins {
            0 => 15,
            1..=20 => 30,
            21..=45 => 60,
            _ => 0,
        };
        if next_mins == 0 {
            self.sleep_until = None;
            self.toast(if ar { "تم إيقاف مؤقت النوم" } else { "Sleep timer off" });
        } else {
            self.sleep_until = Some(Instant::now() + std::time::Duration::from_secs(next_mins * 60));
            self.toast(if ar {
                format!("مؤقت النوم: إيقاف بعد {next_mins} دقيقة")
            } else {
                format!("Sleep timer: stop in {next_mins} min")
            });
        }
    }

    fn step_video_frame(&mut self, dir: f64) {
        if self.current_kind != Some(MediaKind::Video) {
            return;
        }
        if let Some(p) = self.player.as_mut() {
            if p.loaded {
                if p.is_playing {
                    p.pause();
                }
                self.video_ended = false;
                p.seek(p.position + dir * (1.0 / 30.0));
            }
        }
    }

    fn open_media_item(&mut self, path_str: String, pl_index: Option<usize>) {
        self.flush_position_and_stats();
        self.chapters.clear();
        self.seek_thumbs.clear();
        self.play_anim = None;
        self.video_ended = false;
        self.error_banner = None;
        self.subtitle = None;
        self.sub_offset_sec = 0.0;
        self.vid_brightness = 0.0;
        self.vid_contrast = 1.0;
        self.vid_saturation = 1.0;
        self.ab_start = None;
        self.ab_end = None;
        self.fade = FadeState::None;
        self.audio_meta = AudioMeta::default();
        self.pending_resume_seek = None;
        self.show_audio_queue = false;

        let path = PathBuf::from(&path_str);
        let Some(kind) = classify_path(&path) else {
            self.error_banner = Some(strings(self.cfg.language).error_open.to_string());
            self.request_repaint();
            return;
        };

        // If switching away from compact audio window to video/image, expand back cleanly
        if self.compact_audio_window && kind != MediaKind::Audio && !self.fullscreen && !self.mini_mode
        {
            self.compact_audio_window = false;
            self.pending_cmds
                .push(PendingCommand::ResizeWindow(HUB_W, HUB_H));
        }

        self.current_path = Some(path_str.clone());
        self.current_kind = Some(kind);
        if kind == MediaKind::Audio {
            if self.current_kind != Some(MediaKind::Audio) {
                self.cfg.speed = 1.0;
            }
            self.pinned = false;
        }
        self.sync_window_props();
        self.sync_media_hotkeys();
        self.current_index = pl_index;
        self.cfg.push_recent(&path_str);
        self.pending_delta.recent_push.push(path_str.clone());
        let stat_key = today_key();
        self.pending_delta.date_key = stat_key;
        match kind {
            MediaKind::Video => self.pending_delta.video_plays = self.pending_delta.video_plays.saturating_add(1),
            MediaKind::Audio => self.pending_delta.audio_plays = self.pending_delta.audio_plays.saturating_add(1),
            MediaKind::Image => self.pending_delta.image_views = self.pending_delta.image_views.saturating_add(1),
        }
        self.cfg.sync_with_disk(&mut self.pending_delta, self.needs_save);
        theme::set_accent(self.cfg.accent);
        self.renderer.set_video_quality(self.cfg.video_quality);
        let gpu_tier = crate::mpv_player::GpuTier::resolve(self.renderer.gpu_vram_mb, self.cfg.video_quality);
        if let Some(p) = self.player.as_mut() {
            p.set_gpu_tier(gpu_tier);
            p.set_spatial(self.cfg.spatial);
        }
        self.needs_save = false;
        self.last_save = Instant::now();

        self.img_zoom = 1.0;
        self.img_pan_x = 0.0;
        self.img_pan_y = 0.0;
        self.img_rotation = 0.0;
        self.img_flip_h = false;
        self.img_flip_v = false;
        self.crop_mode = false;
        self.crop_has_sel = false;
        self.slideshow_elapsed = 0.0;

        match kind {
            MediaKind::Image => {
                if let Some(p) = self.player.as_mut() {
                    p.stop();
                }
                if let Some(s) = self.smtc.as_mut() {
                    s.clear();
                }
                self.renderer.clear_video_cache();
                self.renderer.upload_cover(None);
                self.vid_siblings.clear();
                self.populate_image_siblings(&path);
                if let Some(mut img) = decode_image_file(&self.wic, &path, 4096) {
                    self.renderer.upload_image(Some(img.current()));
                    img.release_static_cpu_pixels();
                    self.loaded_image = Some(img);
                    set_window_title(self.hwnd, &format!("{} • Vlapr", display_name(&path_str)));
                } else {
                    self.loaded_image = None;
                    self.renderer.upload_image(None);
                    self.error_banner = Some(strings(self.cfg.language).error_open.to_string());
                }
            }
            MediaKind::Video | MediaKind::Audio => {
                self.loaded_image = None;
                self.renderer.upload_image(None);
                self.renderer.clear_video_cache();
                self.img_siblings.clear();

                if kind == MediaKind::Audio {
                    let meta = extract_audio_meta(&path);
                    let cover = meta
                        .cover
                        .as_deref()
                        .and_then(|bytes| decode_image_memory(&self.wic, bytes, 1024));
                    self.renderer.upload_cover(cover.as_ref());
                    let display_t = meta
                        .title
                        .clone()
                        .unwrap_or_else(|| display_name(&path_str));
                    let display_a = meta
                        .artist
                        .clone()
                        .unwrap_or_else(|| "Vlapr".to_string());
                    let win_title = match (&meta.title, &meta.artist) {
                        (Some(t), Some(a)) => format!("{t} — {a} • Vlapr"),
                        (Some(t), None) => format!("{t} • Vlapr"),
                        _ => format!("{} • Vlapr", display_name(&path_str)),
                    };
                    set_window_title(self.hwnd, &win_title);
                    if let Some(s) = self.smtc.as_ref() {
                        s.update_metadata(false, &display_t, &display_a, meta.cover.as_deref());
                    }
                    self.audio_meta = meta;
                } else {
                    self.renderer.upload_cover(None);
                    self.vid_rotate = 0;
                    self.vid_zoom = 1.0;
                    self.vid_pan_x = 0.0;
                    self.vid_pan_y = 0.0;
                    if let Some(p) = self.player.as_mut() {
                        p.set_video_rotate(0);
                    }
                    self.populate_video_siblings(&path);
                    let vname = display_name(&path_str);
                    set_window_title(self.hwnd, &format!("{vname} • Vlapr"));
                    if let Some(s) = self.smtc.as_ref() {
                        s.update_metadata(true, &vname, "Vlapr", None);
                    }
                }

                if kind == MediaKind::Video && self.cfg.auto_subtitle {
                    if let Some(sub_p) = find_matching_subtitle(&path) {
                        self.subtitle = SubtitleTrack::load_file(&sub_p);
                    }
                }

                if self.cfg.remember_position {
                    if let Some(&saved_pos) = self.cfg.positions.get(&path_str) {
                        if saved_pos > 3.0 {
                            self.pending_resume_seek = Some(saved_pos);
                        }
                    }
                }

                if let Some(p) = self.player.as_mut() {
                    p.set_external_sub_active(self.subtitle.is_some());
                    p.set_sub_delay(0.0);
                    if let Err(e) = p.open(&path, self.cfg.volume, self.cfg.muted, self.cfg.speed) {
                        self.log_media_error(&path_str, &format!("open failed: {e:?}"));
                        self.error_banner = Some(strings(self.cfg.language).error_open.to_string());
                    }
                } else {
                    self.error_banner = Some(strings(self.cfg.language).error_open.to_string());
                }
            }
        }
        self.last_mouse_move = Instant::now();
        self.request_repaint();
    }

    fn populate_image_siblings(&mut self, path: &Path) {
        let cur = path.to_string_lossy().into_owned();
        if self.selection_locked && !self.img_siblings.is_empty() {
            if let Some(i) = self
                .img_siblings
                .iter()
                .position(|p| p.eq_ignore_ascii_case(&cur))
            {
                self.img_sib_index = i;
                return;
            }
        }
        let sibs = list_siblings_of_kind(path, MediaKind::Image, 300);
        self.img_siblings = sibs
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.img_sib_index = self
            .img_siblings
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&cur))
            .unwrap_or(0);
    }

    fn populate_video_siblings(&mut self, path: &Path) {
        let cur = path.to_string_lossy().into_owned();
        if self.selection_locked && !self.vid_siblings.is_empty() {
            if let Some(i) = self
                .vid_siblings
                .iter()
                .position(|p| p.eq_ignore_ascii_case(&cur))
            {
                self.vid_sib_index = i;
                return;
            }
        }
        let sibs = list_siblings_of_kind(path, MediaKind::Video, 300);
        self.vid_siblings = sibs
            .into_iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        self.vid_sib_index = self
            .vid_siblings
            .iter()
            .position(|p| p.eq_ignore_ascii_case(&cur))
            .unwrap_or(0);
    }

    fn log_media_error(&self, path: &str, details: &str) {
        if let Ok(base) = std::env::var("APPDATA") {
            let dir = PathBuf::from(base).join("vlapr");
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join("media.log"), format!("{path}\n{details}\n"));
        }
    }

    fn play_relative(&mut self, dir: isize) {
        // Dedicated fast folder browsing when viewing photos!
        if self.current_kind == Some(MediaKind::Image) && self.img_siblings.len() > 1 {
            let len = self.img_siblings.len();
            let next_i = ((self.img_sib_index as isize + dir).rem_euclid(len as isize)) as usize;
            let path = self.img_siblings[next_i].clone();
            self.img_sib_index = next_i;
            self.open_media_item(path, self.current_index);
            return;
        }
        // Dedicated folder video browsing via manual Next/Prev buttons — NEVER fall through to music playlist!
        if self.current_kind == Some(MediaKind::Video) {
            if self.vid_siblings.len() > 1 {
                let len = self.vid_siblings.len();
                let next_i = ((self.vid_sib_index as isize + dir).rem_euclid(len as isize)) as usize;
                let path = self.vid_siblings[next_i].clone();
                self.vid_sib_index = next_i;
                self.open_media_item(path, None);
            }
            return;
        }

        let items = &self.cfg.playlists[self.cfg.active_playlist].items;
        if items.is_empty() {
            return;
        }
        let len = items.len();
        let next_idx = if self.cfg.shuffle && len > 1 {
            let cur = self.current_index.unwrap_or(0);
            let tick = self.last_tick.elapsed().subsec_nanos() as usize + cur * 31 + 7;
            let mut pick = tick % len;
            if pick == cur {
                pick = (pick + 1) % len;
            }
            pick
        } else if let Some(cur) = self.current_index {
            ((cur as isize + dir).rem_euclid(len as isize)) as usize
        } else {
            0
        };
        let path = items[next_idx].clone();
        self.open_media_item(path, Some(next_idx));
    }

    fn rescan_library(&mut self) {
        let mut found: Vec<(String, u64, u64)> = Vec::new();
        for folder in &self.cfg.library_folders {
            let p = PathBuf::from(folder);
            if p.is_dir() {
                for f in scan_folder_media(&p, 3, 250) {
                    let (sz, mt) = std::fs::metadata(&f)
                        .map(|m| {
                            let secs = m
                                .modified()
                                .ok()
                                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            (m.len(), secs)
                        })
                        .unwrap_or((0, 0));
                    found.push((f.to_string_lossy().into_owned(), sz, mt));
                }
            }
        }
        found.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        found.dedup_by(|a, b| a.0.eq_ignore_ascii_case(&b.0));
        self.lib_items = found;
    }

    fn filtered_library(&self) -> Vec<String> {
        let q = self.lib_search.trim().to_lowercase();
        let mut list: Vec<&(String, u64, u64)> = self
            .lib_items
            .iter()
            .filter(|(p, _, _)| {
                let kind_ok = match (self.lib_filter, classify_path(Path::new(p))) {
                    (BrowseFilter::All, Some(_)) => true,
                    (BrowseFilter::Video, Some(MediaKind::Video)) => true,
                    (BrowseFilter::Audio, Some(MediaKind::Audio)) => true,
                    (BrowseFilter::Image, Some(MediaKind::Image)) => true,
                    _ => false,
                };
                if !kind_ok {
                    return false;
                }
                if q.is_empty() {
                    true
                } else {
                    p.to_lowercase().contains(&q)
                }
            })
            .collect();
        match self.lib_sort {
            LibSort::Name => list.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase())),
            LibSort::Newest => list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))),
            LibSort::Size => list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))),
        }
        list.into_iter().map(|(p, _, _)| p.clone()).collect()
    }

    fn ensure_hub_window_size(&mut self) {
        if self.compact_audio_window && !self.fullscreen && !self.mini_mode {
            self.compact_audio_window = false;
            self.pending_cmds
                .push(PendingCommand::ResizeWindow(HUB_W, HUB_H));
        }
    }

    fn ensure_audio_window_size(&mut self) {
        if !self.compact_audio_window
            && self.current_kind == Some(MediaKind::Audio)
            && !self.fullscreen
            && !self.mini_mode
        {
            self.compact_audio_window = true;
            self.pending_cmds
                .push(PendingCommand::ResizeWindow(AUDIO_W, AUDIO_H));
        }
    }

    pub fn on_mpv_frame_ready(&mut self) -> bool {
        if let Some(p) = self.player.as_mut() {
            p.clear_mpv_update_flag();
            if self.current_kind == Some(MediaKind::Video) && self.tab == Tab::Player {
                self.last_video_poll = Instant::now();
                let (_, changed) = p.transfer_video_frame(&self.renderer.d3d_device);
                if changed {
                    self.request_repaint();
                    return true;
                }
            } else if p.is_playing {
                p.drain_video_tick();
            }
        }
        false
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().clamp(0.002, 0.05);
        self.last_tick = now;
        let mut need_draw = self.dirty;

        if self.seek_thumbs.poll_ready() {
            need_draw = true;
        }
        let upd_state = self.updater.state();
        if upd_state != self.last_update_state {
            if matches!(upd_state, UpdateState::ReadyToRestart { .. }) {
                let msg = if self.cfg.language == Language::Ar {
                    "التحديث جاهز — اضغط «أعد التشغيل للتحديث» بالأعلى"
                } else {
                    "Update ready — click \"Restart to Update\" above"
                };
                self.toast(msg);
            }
            self.last_update_state = upd_state;
            need_draw = true;
        }
        if self.updater.take_error().is_some() {
            let msg = if self.cfg.language == Language::Ar {
                "تعذّر تحميل التحديث — تحقق من الاتصال وحاول مجدداً"
            } else {
                "Update download failed — check connection and try again"
            };
            self.toast(msg);
            need_draw = true;
        }
        if let Some((ts, _)) = self.play_anim {
            if ts.elapsed().as_secs_f32() >= 0.44 {
                self.play_anim = None;
            }
            need_draw = true;
        }

        if let Some(img) = self.loaded_image.as_mut() {
            if img.advance(dt * 1000.0) {
                self.renderer.upload_image(Some(img.current()));
                need_draw = true;
            }
        }

        if self.slideshow_active && self.current_kind == Some(MediaKind::Image) {
            self.slideshow_elapsed += dt;
            if self.slideshow_elapsed >= self.cfg.slideshow_secs {
                self.slideshow_elapsed = 0.0;
                self.play_relative(1);
                need_draw = true;
            }
        }

        let mut ended = false;
        let mut errored = false;
        let mut playing_media = false;
        let mut got_meta = false;
        let mut err_desc = String::new();

        let mut video_frame_changed = false;
        if let Some(p) = self.player.as_mut() {
            p.clear_mpv_update_flag();
            if p.loaded {
                // While actively dragging the seek bar, skip synchronous mpv_get_property polling
                // so the UI thread never blocks on mpv's core lock during in-flight seeks!
                if self.drag == DragMode::Seek {
                    playing_media = p.is_playing;
                    if self.current_kind == Some(MediaKind::Video)
                        && self.tab == Tab::Player
                        && p.has_frame_ready()
                    {
                        self.last_video_poll = Instant::now();
                        let (_, frame_changed) = p.transfer_video_frame(&self.renderer.d3d_device);
                        if frame_changed {
                            video_frame_changed = true;
                            need_draw = true;
                        }
                    }
                } else {
                    p.poll_state();
                    playing_media = p.is_playing;
                    if p.events.dirty.swap(false, Ordering::Relaxed) {
                        // During video playback, avoid forcing redundant 60fps repaints on every
                        // TIMEUPDATE when HUD is hidden; redraw on actual new video frames instead.
                        if self.current_kind != Some(MediaKind::Video)
                            || self.tab != Tab::Player
                            || self.last_mouse_move.elapsed().as_secs_f32() <= 2.6
                        {
                            need_draw = true;
                        }
                    }
                    if p.events.ended.swap(false, Ordering::Relaxed) {
                        ended = true;
                    }
                    if p.events.error.swap(false, Ordering::Relaxed) {
                        errored = true;
                        err_desc = p.last_error_desc();
                    }
                    if p.events.metadata_ready.swap(false, Ordering::Relaxed) {
                        got_meta = true;
                    }
                    if playing_media {
                        self.playback_accum_sec += dt as f64;
                        let is_video_player =
                            self.current_kind == Some(MediaKind::Video) && self.tab == Tab::Player;
                        if !is_video_player {
                            need_draw = true;
                        } else if !self.in_size_move
                            && (self.last_mouse_move.elapsed().as_secs_f32() <= 2.6 || self.mini_mode)
                            && self.last_hud_redraw.elapsed().as_millis() >= 250
                        {
                            // Video already redraws on every decoded frame; only nudge HUD clock at ~4Hz
                            // instead of hammering 60-125fps VSync repaints while HUD is visible.
                            self.last_hud_redraw = Instant::now();
                            need_draw = true;
                        }
                        // A-B Repeat loop check
                        if let (Some(a), Some(b)) = (self.ab_start, self.ab_end) {
                            if p.position >= b {
                                p.seek(a);
                            }
                        }
                    }
                    if self.current_kind == Some(MediaKind::Video) {
                        if self.tab == Tab::Player {
                            self.last_video_poll = Instant::now();
                            let (_, frame_changed) = p.transfer_video_frame(&self.renderer.d3d_device);
                            if frame_changed {
                                video_frame_changed = true;
                                need_draw = true;
                            }
                        } else if playing_media {
                            p.drain_video_tick();
                        }
                    }
                }
            }
        }

        if got_meta {
            if let Some(p) = self.player.as_mut() {
                p.set_speed(self.cfg.speed);
                self.chapters = p.chapters();
                if let Some(resume) = self.pending_resume_seek.take() {
                    if p.duration > resume + 5.0 {
                        p.seek(resume);
                    }
                }
            }
        }

        if errored {
            if let Some(path) = self.current_path.as_deref() {
                self.log_media_error(path, &err_desc);
            }
            self.error_banner = Some(format!(
                "{} ({})",
                strings(self.cfg.language).error_open,
                err_desc
            ));
            need_draw = true;
        } else if ended {
            if let Some(path) = self.current_path.as_ref() {
                self.cfg.positions.remove(path);
                self.pending_delta.pos_removes.push(path.clone());
            }
            if self.current_kind == Some(MediaKind::Video) {
                // Videos never auto-play the rest of the folder or playlist like songs.
                // Stop cleanly at the true end, reveal the Vlapr logo screen + Stop icon,
                // and let clicking or pressing Space replay from 0:00.
                if let Some(p) = self.player.as_mut() {
                    p.pause();
                    if p.duration > 0.0 {
                        p.position = p.duration;
                    }
                }
                self.video_ended = true;
                self.play_anim = None;
                self.last_mouse_move = Instant::now();
                self.sync_cursor_visibility();
            } else {
                match self.cfg.repeat {
                    RepeatMode::One => {
                        if let Some(p) = self.player.as_mut() {
                            p.seek(0.0);
                            p.play();
                        }
                    }
                    RepeatMode::All => self.play_relative(1),
                    RepeatMode::Off => {
                        let len = self.cfg.playlists[self.cfg.active_playlist].items.len();
                        if let Some(cur) = self.current_index {
                            if cur + 1 < len {
                                self.play_relative(1);
                            }
                        }
                    }
                }
            }
            need_draw = true;
        }

        // Smooth ~150ms audio fade-in / fade-out on Play/Pause
        match self.fade {
            FadeState::None => {}
            FadeState::FadeOutToPause(lvl) => {
                let next = (lvl - dt / 0.15).max(0.0);
                if let Some(p) = self.player.as_mut() {
                    if next <= 0.01 {
                        p.pause();
                        p.set_volume(self.cfg.volume);
                        self.fade = FadeState::None;
                    } else {
                        p.set_volume(self.cfg.volume * next);
                        self.fade = FadeState::FadeOutToPause(next);
                    }
                } else {
                    self.fade = FadeState::None;
                }
                need_draw = true;
            }
            FadeState::FadeIn(lvl) => {
                let next = (lvl + dt / 0.15).min(1.0);
                if let Some(p) = self.player.as_mut() {
                    p.set_volume(self.cfg.volume * next);
                }
                self.fade = if next >= 0.99 { FadeState::None } else { FadeState::FadeIn(next) };
                need_draw = true;
            }
        }

        // Sleep timer expiry check
        if let Some(until) = self.sleep_until {
            if Instant::now() >= until {
                self.sleep_until = None;
                if let Some(p) = self.player.as_mut() {
                    p.pause();
                }
                let ar = self.cfg.language.is_rtl();
                self.toast(if ar {
                    "انتهى مؤقت النوم — تم الإيقاف"
                } else {
                    "Sleep timer finished — paused"
                });
                need_draw = true;
            }
        }

        // Request 1ms Windows timer precision only while actively playing media so animations stay 60 FPS
        // without wasting power when idle.
        self.set_high_res_timer(
            self.play_anim.is_some()
                || (playing_media
                    && matches!(self.current_kind, Some(MediaKind::Audio | MediaKind::Video))),
        );
        // Prevent Windows screen-off / sleep while watching video (and system sleep during audio).
        let desired_exec = if playing_media {
            match self.current_kind {
                Some(MediaKind::Video) => 2,
                Some(MediaKind::Audio) => 1,
                _ => 0,
            }
        } else {
            0
        };
        self.set_exec_state(desired_exec);
        if let Some(s) = self.smtc.as_mut() {
            let loaded_av = matches!(self.current_kind, Some(MediaKind::Audio | MediaKind::Video))
                && self.player.as_ref().map(|p| p.loaded).unwrap_or(false);
            s.update_status(loaded_av, playing_media);
        }

        // Trigger a single repaint once the mouse pauses long enough to show a button tooltip.
        if !self.tooltip_drawn_for_move
            && self.drag == DragMode::None
            && self.last_mouse_move.elapsed().as_secs_f32() >= 0.30
        {
            self.tooltip_drawn_for_move = true;
            need_draw = true;
        }

        // Update visualizer when audio playing (skip completely when Off to save CPU/GPU)
        if self.tab == Tab::Player
            && self.current_kind == Some(MediaKind::Audio)
            && self.cfg.visualizer != VisualizerMode::Off
        {
            let b = self.visualizer.update(dt, playing_media);
            self.bars = *b;
            let moving = playing_media || self.bars.iter().any(|&v| v > 0.045);
            if moving {
                need_draw = true;
            }
        }

        // Auto-hide HUD & mouse cursor check for Video viewer
        if self.tab == Tab::Player
            && matches!(self.current_kind, Some(MediaKind::Video))
            && playing_media
        {
            let elapsed = self.last_mouse_move.elapsed().as_secs_f32();
            if elapsed > 2.3 && elapsed < 2.6 {
                need_draw = true;
            }
        }
        self.sync_cursor_visibility();

        if let Some((_, ts)) = self.status_toast.as_ref() {
            if ts.elapsed().as_secs_f32() > 2.6 {
                self.status_toast = None;
                need_draw = true;
            }
        }

        // Flush playback stats periodically; during active video playback, space flushes to ~15s
        // and never run synchronous disk I/O on the exact tick a fresh video frame arrived.
        let is_active_video = playing_media && self.current_kind == Some(MediaKind::Video) && self.tab == Tab::Player;
        let flush_sec = if is_active_video { 15.0 } else { 3.0 };
        let need_periodic_flush = !video_frame_changed
            && ((self.playback_accum_sec >= flush_sec)
                || ((self.needs_save || !self.pending_delta.is_empty())
                    && self.last_save.elapsed().as_secs() >= if is_active_video { 8 } else { 2 }));
        let need_stats_pull = self.tab == Tab::Stats && self.last_stats_refresh.elapsed().as_secs() >= 2;
        if need_periodic_flush || need_stats_pull {
            self.flush_position_and_stats();
            if need_stats_pull {
                need_draw = true;
            }
        }

        if need_draw && !unsafe { windows::Win32::UI::WindowsAndMessaging::IsIconic(self.hwnd).as_bool() } {
            self.request_repaint();
        }
    }

    pub fn toggle_fullscreen(&mut self) {
        unsafe {
            if !self.fullscreen {
                let mut wp = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                let _ = GetWindowPlacement(self.hwnd, &mut wp);
                self.saved_wp = Some(wp);
                self.saved_was_zoomed = IsZoomed(self.hwnd).as_bool();
                self.saved_style = Some(GetWindowLongPtrW(self.hwnd, GWL_STYLE));
                let mut wr = RECT::default();
                let _ = GetWindowRect(self.hwnd, &mut wr);
                self.saved_rect = Some(wr);

                self.fullscreen = true;
                self.mini_mode = false;
                if self.saved_was_zoomed {
                    let _ = ShowWindow(self.hwnd, SW_RESTORE);
                }
                let fs_style = (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN | WS_SYSMENU | WS_MINIMIZEBOX).0 as isize;
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, fs_style);

                let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
                    self.hwnd,
                    windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                );
                let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
                    cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                    ..Default::default()
                };
                if windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let mr = mi.rcMonitor;
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_TOP,
                        mr.left,
                        mr.top,
                        mr.right - mr.left,
                        mr.bottom - mr.top,
                        SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                    );
                }
            } else {
                self.fullscreen = false;
                if let Some(st) = self.saved_style.take() {
                    SetWindowLongPtrW(self.hwnd, GWL_STYLE, st);
                }
                if self.saved_was_zoomed {
                    let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
                        self.hwnd,
                        windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                    );
                    let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
                        cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
                        let wr = mi.rcWork;
                        let _ = SetWindowPos(
                            self.hwnd,
                            HWND_NOTOPMOST,
                            wr.left,
                            wr.top,
                            wr.right - wr.left,
                            wr.bottom - wr.top,
                            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                        );
                    }
                    let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
                } else if let Some(r) = self.saved_rect.take() {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_NOTOPMOST,
                        r.left,
                        r.top,
                        (r.right - r.left).max(480),
                        (r.bottom - r.top).max(360),
                        SWP_NOZORDER | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                    );
                } else if let Some(mut wp) = self.saved_wp.take() {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetWindowPlacement(
                        self.hwnd, &mut wp,
                    );
                }
                self.saved_was_zoomed = false;
            }
        }
        self.drag = DragMode::None;
        self.last_mouse_move = Instant::now();
        self.request_repaint();
    }

    pub fn toggle_mini_mode(&mut self) {
        unsafe {
            if self.fullscreen {
                self.toggle_fullscreen();
            }
            let dpi = self.renderer.dpi.max(96.0);
            if !self.mini_mode {
                let was_zoomed = IsZoomed(self.hwnd).as_bool();
                self.mini_saved_was_zoomed = was_zoomed;
                let mut wr = RECT::default();
                let _ = GetWindowRect(self.hwnd, &mut wr);
                if !was_zoomed {
                    self.mini_saved_rect = Some(wr);
                }

                // Un-maximize first; SetWindowPos alone does not clear WS_MAXIMIZE state
                if was_zoomed {
                    let _ = ShowWindow(self.hwnd, SW_RESTORE);
                }

                let (base_w, base_h) = if self.current_kind == Some(MediaKind::Audio) {
                    (310.0f32, 98.0f32)
                } else {
                    (420.0f32, 290.0f32)
                };
                let mw = (base_w * dpi / 96.0).round() as i32;
                let mh = (base_h * dpi / 96.0).round() as i32;

                let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
                    self.hwnd,
                    windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                );
                let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
                    cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                    ..Default::default()
                };
                let (tx, ty) = if windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let work = mi.rcWork;
                    let x = (work.right - mw - 20).max(work.left);
                    let y = (work.bottom - mh - 20).max(work.top);
                    (x, y)
                } else {
                    ((wr.right - mw).max(0), wr.top.max(0))
                };

                self.mini_mode = true;
                self.tab = Tab::Player;
                self.show_audio_queue = false;
                let _ = windows::Win32::UI::WindowsAndMessaging::SetPropW(
                    self.hwnd,
                    windows::core::w!("vlapr_mini"),
                    windows::Win32::Foundation::HANDLE(1 as *mut core::ffi::c_void),
                );
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    tx,
                    ty,
                    mw,
                    mh,
                    SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                );
            } else {
                self.mini_mode = false;
                let _ = windows::Win32::UI::WindowsAndMessaging::SetPropW(
                    self.hwnd,
                    windows::core::w!("vlapr_mini"),
                    windows::Win32::Foundation::HANDLE(std::ptr::null_mut()),
                );
                if self.mini_saved_was_zoomed {
                    self.mini_saved_was_zoomed = false;
                    let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
                        self.hwnd,
                        windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
                    );
                    let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
                        cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() {
                        let work = mi.rcWork;
                        let _ = SetWindowPos(
                            self.hwnd,
                            HWND_NOTOPMOST,
                            work.left,
                            work.top,
                            work.right - work.left,
                            work.bottom - work.top,
                            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                        );
                    }
                    let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
                } else if let Some(r) = self.mini_saved_rect.take() {
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_NOTOPMOST,
                        r.left,
                        r.top,
                        (r.right - r.left).max(480),
                        (r.bottom - r.top).max(440),
                        SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                    );
                } else {
                    let (def_w, def_h) = if self.current_kind == Some(MediaKind::Audio) {
                        (AUDIO_W, AUDIO_H)
                    } else {
                        (HUB_W, HUB_H)
                    };
                    let pw = (def_w as f32 * dpi / 96.0).round() as i32;
                    let ph = (def_h as f32 * dpi / 96.0).round() as i32;
                    let _ = SetWindowPos(
                        self.hwnd,
                        HWND_NOTOPMOST,
                        120,
                        100,
                        pw,
                        ph,
                        SWP_FRAMECHANGED | SWP_SHOWWINDOW,
                    );
                }
            }
        }
        self.drag = DragMode::None;
        self.request_repaint();
    }

    fn px_to_dip(&self, px: f32) -> f32 {
        px * 96.0 / self.renderer.dpi.max(96.0)
    }

    pub fn on_mouse_move(&mut self, px: f32, py: f32) {
        let x = self.px_to_dip(px);
        let y = self.px_to_dip(py);
        let was_hud_hidden = self.last_mouse_move.elapsed().as_secs_f32() > 2.3;
        self.mouse_x = x;
        self.mouse_y = y;
        self.last_mouse_move = Instant::now();
        self.tooltip_drawn_for_move = false;
        self.sync_cursor_visibility();

        match self.drag {
            DragMode::Seek => {
                if let Some(zone) = self.hits.iter().find(|h| h.action == Action::SeekBar) {
                    let pad_x = 10.0;
                    let usable = (zone.rect.w - pad_x * 2.0).max(1.0);
                    let t = ((x - (zone.rect.x + pad_x)) / usable).clamp(0.0, 1.0) as f64;
                    if let Some(p) = self.player.as_mut() {
                        if p.duration > 0.0 {
                            let target = t * p.duration;
                            self.video_ended = false;
                            self.scrub_target = Some(target);
                            // Non-blocking async keyframe scrub throttled to ~140ms so the thumb
                            // tracks the cursor at full 60-144 FPS with zero UI-thread stutter.
                            if self.last_seek_time.elapsed().as_millis() >= 140 {
                                p.seek_fast(target);
                                self.last_seek_time = Instant::now();
                            }
                            p.position = target;
                        }
                    }
                }
            }
            DragMode::Volume => {
                if let Some(zone) = self.hits.iter().find(|h| h.action == Action::VolumeDial) {
                    let dx = x - zone.rect.cx();
                    let dy = y - zone.rect.cy();
                    let mut deg = dy.atan2(dx).to_degrees();
                    if deg > 90.0 {
                        deg -= 360.0;
                    }
                    let v = (((deg + 225.0) / 270.0).clamp(0.0, 1.0)) * 2.0;
                    self.cfg.volume = v;
                    if v > 0.01 && self.cfg.muted {
                        self.cfg.muted = false;
                        if let Some(p) = self.player.as_ref() {
                            p.set_muted(false);
                        }
                    }
                    if let Some(p) = self.player.as_mut() {
                        p.set_volume(v);
                    }
                    self.needs_save = true;
                }
            }
            DragMode::PanImage => {
                self.img_pan_x += x - self.pan_last_x;
                self.img_pan_y += y - self.pan_last_y;
                self.pan_last_x = x;
                self.pan_last_y = y;
            }
            DragMode::PanVideo => {
                self.vid_pan_x += x - self.pan_last_x;
                self.vid_pan_y += y - self.pan_last_y;
                let max_pan = (self.renderer.width_dip.max(self.renderer.height_dip))
                    * (self.vid_zoom - 1.0).max(0.0)
                    * 0.55;
                self.vid_pan_x = self.vid_pan_x.clamp(-max_pan, max_pan);
                self.vid_pan_y = self.vid_pan_y.clamp(-max_pan, max_pan);
                self.pan_last_x = x;
                self.pan_last_y = y;
            }
            DragMode::CropImage => {
                self.crop_end = (x, y);
                self.crop_has_sel = (self.crop_end.0 - self.crop_start.0).abs() > 8.0
                    && (self.crop_end.1 - self.crop_start.1).abs() > 8.0;
            }
            DragMode::ReorderPlaylist(idx) => {
                let row_h = 46.0;
                let list_top = 56.0 + 54.0 + 10.0 + 42.0 + 10.0;
                let target = (((y - list_top + self.playlist_scroll) / row_h).floor() as isize)
                    .clamp(0, self.cfg.playlists[self.cfg.active_playlist].items.len().saturating_sub(1) as isize)
                    as usize;
                if target != idx && idx < self.cfg.playlists[self.cfg.active_playlist].items.len() {
                    let item = self.cfg.playlists[self.cfg.active_playlist].items.remove(idx);
                    self.cfg.playlists[self.cfg.active_playlist].items.insert(target, item);
                    if self.current_index == Some(idx) {
                        self.current_index = Some(target);
                    }
                    self.drag = DragMode::ReorderPlaylist(target);
                    self.needs_save = true;
                }
            }
            DragMode::None => {}
        }
        // Clamp pan gently so the zoomed image stays comfortably reachable
        if self.drag == DragMode::PanImage {
            let max_pan = (self.renderer.width_dip.max(self.renderer.height_dip)) * (self.img_zoom - 0.3).max(0.5);
            self.img_pan_x = self.img_pan_x.clamp(-max_pan, max_pan);
            self.img_pan_y = self.img_pan_y.clamp(-max_pan, max_pan);
        }
        // During active video playback, high-rate WM_MOUSEMOVE events (including dragging the volume dial)
        // can starve WM_TIMER if we repaint unconditionally on every mouse pixel. Keep pumping video
        // frames directly, repaint immediately on any button/control hover transition (0ms lag), and
        // throttle continuous seek/volume hover smoothly with its own independent timer (never starved by
        // last_video_poll!). When the video is ended or paused, skip this throttle so UI hover is instant.
        let active_video_playing = !self.video_ended
            && self.player.as_ref().map(|p| p.loaded && p.is_playing).unwrap_or(false);
        if self.tab == Tab::Player
            && self.current_kind == Some(MediaKind::Video)
            && active_video_playing
            && matches!(self.drag, DragMode::None | DragMode::Volume)
        {
            let cur_hover = self
                .hits
                .iter()
                .rev()
                .find(|h| h.rect.contains(x, y))
                .map(|h| h.action);
            let hover_changed = cur_hover != self.last_hovered_action;
            self.last_hovered_action = cur_hover;

            let mut need_immediate_frame = false;
            if self.last_video_poll.elapsed().as_millis() >= 8 {
                self.last_video_poll = Instant::now();
                if let Some(p) = self.player.as_mut() {
                    if p.loaded {
                        if self.drag == DragMode::Volume {
                            p.poll_state();
                        }
                        let (_, changed) = p.transfer_video_frame(&self.renderer.d3d_device);
                        if changed {
                            need_immediate_frame = true;
                        }
                    }
                }
            }
            let over_hud = self.drag == DragMode::Volume
                || y <= 54.0
                || y >= self.renderer.height_dip - 116.0
                || self.mini_mode;
            let hud_due = over_hud && self.last_hud_hover_paint.elapsed().as_millis() >= 12;
            if need_immediate_frame || was_hud_hidden || hover_changed || hud_due {
                if hover_changed || hud_due {
                    self.last_hud_hover_paint = Instant::now();
                }
                self.request_repaint();
                if need_immediate_frame {
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(self.hwnd);
                    }
                }
            }
            return;
        }
        self.last_hovered_action = self
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| h.action);
        self.request_repaint();
    }

    pub fn on_mouse_down(&mut self, px: f32, py: f32) {
        let x = self.px_to_dip(px);
        let y = self.px_to_dip(py);
        self.mouse_x = x;
        self.mouse_y = y;
        self.last_mouse_move = Instant::now();
        self.tooltip_drawn_for_move = false;
        self.sync_cursor_visibility();

        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| (h.action, h.rect));

        if let Some((action, rect)) = hit {
            self.lib_search_focused = action == Action::LibSearchBox;
            self.queue_search_focused = action == Action::QueueSearchBox;
            match action {
                Action::SeekBar => {
                    self.drag = DragMode::Seek;
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                    let pad_x = 10.0;
                    let usable = (rect.w - pad_x * 2.0).max(1.0);
                    let t = ((x - (rect.x + pad_x)) / usable).clamp(0.0, 1.0) as f64;
                    if let Some(p) = self.player.as_mut() {
                        if p.duration > 0.0 {
                            let target = t * p.duration;
                            self.video_ended = false;
                            self.scrub_target = Some(target);
                            p.seek_fast(target);
                            self.last_seek_time = Instant::now();
                        }
                    }
                }
                Action::VolumeDial => {
                    self.drag = DragMode::Volume;
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                    let dx = x - rect.cx();
                    let dy = y - rect.cy();
                    let mut deg = dy.atan2(dx).to_degrees();
                    if deg > 90.0 {
                        deg -= 360.0;
                    }
                    let v = (((deg + 225.0) / 270.0).clamp(0.0, 1.0)) * 2.0;
                    self.cfg.volume = v;
                    if let Some(p) = self.player.as_mut() {
                        p.set_volume(v);
                        if v > 0.01 {
                            self.cfg.muted = false;
                            p.set_muted(false);
                        }
                    }
                    self.needs_save = true;
                }
                Action::ImageCanvas if self.current_kind == Some(MediaKind::Video) && self.vid_zoom > 1.01 => {
                    self.drag = DragMode::PanVideo;
                    self.pan_last_x = x;
                    self.pan_last_y = y;
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                }
                Action::ImageCanvas if self.current_kind == Some(MediaKind::Video) => {
                    // When the video has ended, clicking the screen does nothing —
                    // replay via the bottom-left button (or Space / seek bar).
                    if !self.video_ended {
                        // YouTube-style single click on video canvas -> instant Play / Pause
                        self.execute_action(Action::PlayPause);
                    }
                }
                Action::ImageCanvas if self.current_kind == Some(MediaKind::Image) => {
                    if self.crop_mode {
                        self.drag = DragMode::CropImage;
                        self.crop_start = (x, y);
                        self.crop_end = (x, y);
                        self.crop_has_sel = false;
                    } else {
                        self.drag = DragMode::PanImage;
                        self.pan_last_x = x;
                        self.pan_last_y = y;
                    }
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                }
                Action::PlaylistDragHandle(idx) => {
                    self.drag = DragMode::ReorderPlaylist(idx);
                    unsafe {
                        let _ = SetCapture(self.hwnd);
                    }
                }
                other => self.execute_action(other),
            }
            self.request_repaint();
            return;
        }

        self.lib_search_focused = false;
        let header_h = if self.mini_mode { 36.0 } else { 50.0 };
        if y <= header_h && !self.fullscreen {
            self.pending_cmds.push(PendingCommand::DragCaption);
        }
        self.request_repaint();
    }

    pub fn on_mouse_up(&mut self, _px: f32, _py: f32) {
        if self.drag != DragMode::None {
            let was_seek = self.drag == DragMode::Seek;
            self.drag = DragMode::None;
            if was_seek {
                if let Some(target) = self.scrub_target.take() {
                    if let Some(p) = self.player.as_mut() {
                        p.seek(target);
                    }
                }
            }
            unsafe {
                let _ = ReleaseCapture();
            }
            self.request_repaint();
        }
    }

    pub fn on_double_click(&mut self, px: f32, py: f32) {
        let x = self.px_to_dip(px);
        let y = self.px_to_dip(py);
        let hit_action = self
            .hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(x, y))
            .map(|h| h.action);
        if y <= 50.0 && hit_action.is_none() && !self.mini_mode {
            self.pending_cmds.push(PendingCommand::WinMax);
            return;
        }
        if let Some(act) = hit_action {
            if !matches!(act, Action::ImageCanvas | Action::Noop) {
                // Rapid clicks on any button (Play/Pause, Prev/Next, Zoom, Speed, etc.)
                // generate WM_LBUTTONDBLCLK instead of WM_LBUTTONDOWN; forward them cleanly.
                self.on_mouse_down(px, py);
                return;
            }
        }
        if matches!(hit_action, Some(Action::ImageCanvas)) {
            self.drag = DragMode::None;
            unsafe {
                let _ = ReleaseCapture();
            }
            if self.current_kind == Some(MediaKind::Image) {
                if (self.img_zoom - 1.0).abs() < 0.05 {
                    self.img_zoom = 2.0;
                } else {
                    self.img_zoom = 1.0;
                    self.img_pan_x = 0.0;
                    self.img_pan_y = 0.0;
                }
            } else if self.current_kind == Some(MediaKind::Video) {
                if !self.video_ended && self.vid_zoom <= 1.01 {
                    // Restore play/pause state toggled by click #1 of the double-click
                    self.execute_action(Action::PlayPause);
                }
                self.play_anim = None;
                self.pending_cmds.push(PendingCommand::ToggleFullscreen);
            }
            self.request_repaint();
        }
    }

    pub fn on_wheel(&mut self, delta: i16) {
        let steps = delta as f32 / 120.0;
        match self.tab {
            Tab::Player if self.current_kind == Some(MediaKind::Image) => {
                let factor = if steps > 0.0 { 1.15 } else { 1.0 / 1.15 };
                let old_z = self.img_zoom;
                let new_z = (old_z * factor).clamp(0.2, 8.0);
                if (new_z - old_z).abs() > 0.0001 {
                    let ratio = new_z / old_z;
                    let top = if self.fullscreen { 0.0 } else { 44.0 };
                    let cx = self.renderer.width_dip * 0.5;
                    let cy = (top + self.renderer.height_dip) * 0.5;
                    let dx = self.mouse_x - cx;
                    let dy = self.mouse_y - cy;
                    self.img_pan_x = dx - (dx - self.img_pan_x) * ratio;
                    self.img_pan_y = dy - (dy - self.img_pan_y) * ratio;
                    self.img_zoom = new_z;
                    if new_z <= 1.01 {
                        self.img_pan_x *= 0.5;
                        self.img_pan_y *= 0.5;
                    } else {
                        let max_pan = (self.renderer.width_dip.max(self.renderer.height_dip)) * (new_z - 0.3).max(0.5);
                        self.img_pan_x = self.img_pan_x.clamp(-max_pan, max_pan);
                        self.img_pan_y = self.img_pan_y.clamp(-max_pan, max_pan);
                    }
                }
            }
            Tab::Player if self.show_audio_queue => {
                self.playlist_scroll = (self.playlist_scroll - steps * 48.0).max(0.0);
            }
            Tab::Player if self.current_kind == Some(MediaKind::Video) && unsafe {
                (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) & (0x8000u16 as i16)) != 0
            } => {
                self.adjust_video_zoom(if steps > 0.0 { 1.15 } else { 1.0 / 1.15 });
            }
            Tab::Player => {
                self.adjust_volume(steps * 0.05);
            }
            Tab::Browse if self.lib_filter == BrowseFilter::Playlists => {
                self.playlist_scroll = (self.playlist_scroll - steps * 48.0).max(0.0);
            }
            Tab::Browse => {
                self.lib_scroll = (self.lib_scroll - steps * 54.0).max(0.0);
            }
            Tab::Stats => {
                self.adjust_volume(steps * 0.05);
            }
        }
        self.request_repaint();
    }

    fn adjust_volume(&mut self, delta: f32) {
        self.fade = FadeState::None;
        self.cfg.volume = (self.cfg.volume + delta).clamp(0.0, 2.0);
        if self.cfg.volume > 0.01 && self.cfg.muted {
            self.cfg.muted = false;
            if let Some(p) = self.player.as_ref() {
                p.set_muted(false);
            }
        }
        if let Some(p) = self.player.as_mut() {
            p.set_volume(self.cfg.volume);
        }
        let pct = (self.cfg.volume * 100.0).round() as i32;
        let ar = self.cfg.language.is_rtl();
        if pct > 100 {
            self.toast(if ar {
                format!("الصوت: {pct}%  •  تضخيم")
            } else {
                format!("Volume: {pct}%  •  Boost")
            });
        }
        self.needs_save = true;
    }

    pub fn on_key_down(&mut self, vk: u32) {
        if self.renaming_playlist && self.tab == Tab::Browse && self.lib_filter == BrowseFilter::Playlists {
            if vk == VK_BACK.0 as u32 {
                self.rename_buf.pop();
                self.request_repaint();
                return;
            }
            if vk == VK_RETURN.0 as u32 {
                let trimmed = self.rename_buf.trim().to_string();
                if !trimmed.is_empty() {
                    self.cfg.playlists[self.cfg.active_playlist].name = trimmed;
                    self.needs_save = true;
                    self.flush_position_and_stats();
                }
                self.renaming_playlist = false;
                self.request_repaint();
                return;
            }
            if vk == VK_ESCAPE.0 as u32 {
                self.renaming_playlist = false;
                self.request_repaint();
                return;
            }
            return;
        }

        if self.queue_search_focused && self.show_audio_queue && self.tab == Tab::Player {
            if vk == VK_BACK.0 as u32 {
                self.queue_search.pop();
                self.playlist_scroll = 0.0;
                self.request_repaint();
                return;
            }
            if vk == VK_ESCAPE.0 as u32 {
                self.queue_search_focused = false;
                self.request_repaint();
                return;
            }
            if vk != VK_RETURN.0 as u32 {
                return;
            }
        }

        if self.lib_search_focused && self.tab == Tab::Browse && self.lib_filter != BrowseFilter::Playlists {
            if vk == VK_BACK.0 as u32 {
                self.lib_search.pop();
                self.lib_scroll = 0.0;
                self.request_repaint();
                return;
            }
            if vk == VK_ESCAPE.0 as u32 {
                self.lib_search_focused = false;
                self.request_repaint();
                return;
            }
            if vk != VK_RETURN.0 as u32 {
                return;
            }
        }

        match vk {
            v if v == VK_SPACE.0 as u32 => self.execute_action(Action::PlayPause),
            v if v == VK_LEFT.0 as u32 => {
                if self.current_kind == Some(MediaKind::Image) {
                    self.play_relative(-1);
                } else if let Some(p) = self.player.as_mut() {
                    let target = p.position - self.cfg.seek_step_secs as f64;
                    self.video_ended = false;
                    p.seek(target);
                    self.last_seek_time = Instant::now();
                }
            }
            v if v == VK_RIGHT.0 as u32 => {
                if self.current_kind == Some(MediaKind::Image) {
                    self.play_relative(1);
                } else if let Some(p) = self.player.as_mut() {
                    let target = p.position + self.cfg.seek_step_secs as f64;
                    self.video_ended = false;
                    p.seek(target);
                    self.last_seek_time = Instant::now();
                }
            }
            v if v == VK_UP.0 as u32 => self.adjust_volume(0.05),
            v if v == VK_DOWN.0 as u32 => self.adjust_volume(-0.05),
            v if v == VK_ESCAPE.0 as u32 => {
                if self.crop_mode {
                    self.crop_mode = false;
                    self.crop_has_sel = false;
                } else if self.show_audio_queue {
                    self.show_audio_queue = false;
                } else if self.fullscreen {
                    self.pending_cmds.push(PendingCommand::ToggleFullscreen);
                } else if self.mini_mode {
                    self.pending_cmds.push(PendingCommand::ToggleMini);
                }
            }
            v if v == VK_RETURN.0 as u32 && self.crop_mode && self.crop_has_sel => {
                self.commit_image_crop(false);
            }
            v if v == b'K' as u32 && matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) => {
                self.toggle_bookmark();
            }
            v if v == 0x22 && matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) => {
                // VK_NEXT (PageDown) -> Next Chapter / Bookmark
                self.jump_chapter_or_bookmark(1);
            }
            v if v == 0x21 && matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) => {
                // VK_PRIOR (PageUp) -> Previous Chapter / Bookmark
                self.jump_chapter_or_bookmark(-1);
            }
            v if v == 0x7A => self.pending_cmds.push(PendingCommand::ToggleFullscreen), // VK_F11
            v if v == b'M' as u32 => self.execute_action(Action::ToggleMute),
            v if v == b'P' as u32 => self.pending_cmds.push(PendingCommand::ToggleMini),
            v if v == b'N' as u32 => self.play_relative(1),
            v if v == b'B' as u32 => self.play_relative(-1),
            v if v == b'O' as u32 => self.execute_action(Action::OpenFile),
            v if v == b'S' as u32 && self.current_kind == Some(MediaKind::Image) && unsafe {
                (windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) & (0x8000u16 as i16)) != 0
            } => {
                if self.loaded_image.is_some() {
                    self.pending_cmds.push(PendingCommand::SaveImageAs);
                }
            }
            v if v == b'S' as u32 && self.current_kind == Some(MediaKind::Video) => {
                self.take_video_screenshot();
            }
            v if v == b'L' as u32 && matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) => {
                self.cycle_ab_repeat();
            }
            v if v == b'D' as u32 && matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) => {
                self.execute_action(Action::CycleSpatial);
            }
            v if v == b'E' as u32 && matches!(self.current_kind, Some(MediaKind::Video | MediaKind::Audio)) => {
                self.execute_action(Action::CycleEq);
            }
            v if v == b'R' as u32 && self.current_kind == Some(MediaKind::Video) => {
                self.rotate_video_90();
            }
            v if (v == 0xBB || v == 0x6B) && self.current_kind == Some(MediaKind::Video) => {
                // '+' / Numpad '+' -> Zoom video in
                self.adjust_video_zoom(1.15);
            }
            v if (v == 0xBD || v == 0x6D) && self.current_kind == Some(MediaKind::Video) => {
                // '-' / Numpad '-' -> Zoom video out
                self.adjust_video_zoom(1.0 / 1.15);
            }
            v if v == 0xBE && self.current_kind == Some(MediaKind::Video) => {
                // VK_OEM_PERIOD (.) -> step forward 1 frame
                self.step_video_frame(1.0);
            }
            v if v == 0xBC && self.current_kind == Some(MediaKind::Video) => {
                // VK_OEM_COMMA (,) -> step backward 1 frame
                self.step_video_frame(-1.0);
            }
            v if v == 0xDB && self.current_kind == Some(MediaKind::Video) => {
                // VK_OEM_4 ([) -> subtitle -0.5s
                self.nudge_subtitle_offset(-0.5);
            }
            v if v == 0xDD && self.current_kind == Some(MediaKind::Video) => {
                // VK_OEM_6 (]) -> subtitle +0.5s
                self.nudge_subtitle_offset(0.5);
            }
            v if v == b'1' as u32 && self.current_kind == Some(MediaKind::Video) => self.adjust_video_color(-0.1, 0.0, 0.0),
            v if v == b'2' as u32 && self.current_kind == Some(MediaKind::Video) => self.adjust_video_color(0.1, 0.0, 0.0),
            v if v == b'3' as u32 && self.current_kind == Some(MediaKind::Video) => self.adjust_video_color(0.0, -0.1, 0.0),
            v if v == b'4' as u32 && self.current_kind == Some(MediaKind::Video) => self.adjust_video_color(0.0, 0.1, 0.0),
            v if v == b'5' as u32 && self.current_kind == Some(MediaKind::Video) => self.adjust_video_color(0.0, 0.0, -0.2),
            v if v == b'6' as u32 && self.current_kind == Some(MediaKind::Video) => self.adjust_video_color(0.0, 0.0, 0.2),
            v if v == b'0' as u32 && self.current_kind == Some(MediaKind::Video) => {
                self.vid_brightness = 0.0;
                self.vid_contrast = 1.0;
                self.vid_saturation = 1.0;
                self.reset_video_view();
            }
            v if v == b'R' as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::RotateImage);
            }
            v if v == b'H' as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::FlipH);
            }
            v if v == b'V' as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::FlipV);
            }
            v if v == b'I' as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::ToggleImgInfo);
            }
            v if v == b'X' as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::ToggleCrop);
            }
            v if v == b'T' as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::ToggleFilmstrip);
            }
            v if v == b'C' as u32 && self.current_kind == Some(MediaKind::Image) => {
                let ctrl = unsafe {
                    windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x11) < 0
                };
                if ctrl {
                    if self.crop_mode && self.crop_has_sel {
                        self.commit_image_crop(true);
                    } else {
                        self.handle_context_choice(ContextChoice::CopyImage);
                    }
                }
            }
            v if v == 0x2E && self.current_kind == Some(MediaKind::Image) => {
                // VK_DELETE -> safe Move to Recycle Bin (with confirmation dialog)
                self.handle_context_choice(ContextChoice::DeleteToRecycleBin);
            }
            v if v == VK_OEM_PLUS.0 as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::ZoomIn);
            }
            v if v == VK_OEM_MINUS.0 as u32 && self.current_kind == Some(MediaKind::Image) => {
                self.execute_action(Action::ZoomOut);
            }
            _ => {}
        }
        self.last_mouse_move = Instant::now();
        self.request_repaint();
    }

    pub fn on_char(&mut self, ch: char) {
        if self.renaming_playlist && self.tab == Tab::Browse && self.lib_filter == BrowseFilter::Playlists && !ch.is_control() {
            if self.rename_buf.chars().count() < 24 {
                self.rename_buf.push(ch);
                self.request_repaint();
            }
            return;
        }
        if self.queue_search_focused && self.show_audio_queue && self.tab == Tab::Player && !ch.is_control() {
            self.queue_search.push(ch);
            self.playlist_scroll = 0.0;
            self.request_repaint();
            return;
        }
        if self.lib_search_focused && self.tab == Tab::Browse && self.lib_filter != BrowseFilter::Playlists && !ch.is_control() {
            self.lib_search.push(ch);
            self.lib_scroll = 0.0;
            self.request_repaint();
        }
    }

    fn execute_action(&mut self, action: Action) {
        match action {
            Action::WinMin => self.pending_cmds.push(PendingCommand::WinMin),
            Action::WinMax => self.pending_cmds.push(PendingCommand::WinMax),
            Action::WinClose => self.pending_cmds.push(PendingCommand::WinClose),
            Action::AppUpdate => {
                match self.updater.state() {
                    UpdateState::Available { .. } => {
                        self.updater.start_download();
                        let msg = if self.cfg.language == Language::Ar {
                            "جاري تحميل التحديث..."
                        } else {
                            "Downloading update..."
                        };
                        self.toast(msg);
                    }
                    UpdateState::ReadyToRestart { .. } => {
                        if self.updater.launch_installer_and_exit() {
                            self.pending_cmds.push(PendingCommand::WinClose);
                        } else {
                            let msg = if self.cfg.language == Language::Ar {
                                "تعذّر تشغيل المثبّت — حاول مجدداً"
                            } else {
                                "Failed to launch installer — try again"
                            };
                            self.toast(msg);
                        }
                    }
                    _ => {}
                }
            }
            Action::ToggleLang => {
                self.cfg.language = self.cfg.language.toggle();
                self.needs_save = true;
            }
            Action::CycleAccent => {
                self.cfg.accent = self.cfg.accent.cycle();
                theme::set_accent(self.cfg.accent);
                self.needs_save = true;
                let ar = self.cfg.language.is_rtl();
                self.toast(format!(
                    "{}: {}",
                    if ar { "لون الواجهة" } else { "Accent" },
                    self.cfg.accent.label(ar)
                ));
            }
            Action::ToggleMini => self.pending_cmds.push(PendingCommand::ToggleMini),
            Action::ToggleFullscreen => self.pending_cmds.push(PendingCommand::ToggleFullscreen),
            Action::GoHub => {
                self.show_audio_queue = false;
                self.tab = Tab::Browse;
                self.ensure_hub_window_size();
            }
            Action::ToggleQueue => {
                self.show_audio_queue = !self.show_audio_queue;
            }
            Action::TogglePin => {
                self.pinned = !self.pinned;
                self.sync_window_props();
                let s = strings(self.cfg.language);
                self.toast(if self.pinned { s.pinned_toast } else { s.unpinned_toast });
            }
            Action::Tab(t) => {
                self.tab = t;
                self.lib_search_focused = false;
                self.show_audio_queue = false;
                if t != Tab::Player {
                    self.ensure_hub_window_size();
                } else {
                    self.ensure_audio_window_size();
                    if self.current_kind == Some(MediaKind::Video) {
                        if let Some(p) = self.player.as_mut() {
                            p.request_fresh_frame();
                        }
                    }
                }
                if t == Tab::Stats {
                    self.flush_position_and_stats();
                }
            }
            Action::OpenFile => {
                self.pending_cmds
                    .push(PendingCommand::OpenFile { autoplay: true });
            }
            Action::OpenFolder => {
                self.pending_cmds
                    .push(PendingCommand::OpenFolder { autoplay: true });
            }
            Action::PlayPause => {
                if self.current_kind == Some(MediaKind::Image) {
                    self.slideshow_active = !self.slideshow_active;
                    self.slideshow_elapsed = 0.0;
                } else if let Some(p) = self.player.as_mut() {
                    if p.loaded {
                        // Instant, crisp Play/Pause response (0ms delay) so both Video & Audio
                        // flip state and icon immediately on the exact click/Space press.
                        self.fade = FadeState::None;
                        p.set_volume(self.cfg.volume);
                        if self.current_kind == Some(MediaKind::Video) && self.video_ended {
                            self.video_ended = false;
                            p.seek(0.0);
                            p.play();
                        } else {
                            p.toggle_play();
                        }
                        if self.current_kind == Some(MediaKind::Video) && self.tab == Tab::Player {
                            self.play_anim = Some((Instant::now(), p.is_playing));
                        }
                    } else if !self.cfg.playlists[self.cfg.active_playlist].items.is_empty() {
                        let first = self.cfg.playlists[self.cfg.active_playlist].items[0].clone();
                        self.open_media_item(first, Some(0));
                    } else {
                        self.pending_cmds
                            .push(PendingCommand::OpenFile { autoplay: true });
                    }
                }
            }
            Action::Stop => {
                self.slideshow_active = false;
                self.video_ended = false;
                if let Some(p) = self.player.as_mut() {
                    p.stop();
                }
                if let Some(s) = self.smtc.as_mut() {
                    s.clear();
                }
                self.renderer.clear_video_cache();
            }
            Action::Prev => self.play_relative(-1),
            Action::Next => self.play_relative(1),
            Action::ToggleMute => {
                self.cfg.muted = !self.cfg.muted;
                if let Some(p) = self.player.as_ref() {
                    p.set_muted(self.cfg.muted);
                }
                self.needs_save = true;
            }
            Action::ToggleShuffle => {
                self.cfg.shuffle = !self.cfg.shuffle;
                self.needs_save = true;
            }
            Action::CycleRepeat => {
                self.cfg.repeat = self.cfg.repeat.cycle();
                self.needs_save = true;
            }
            Action::CycleSpeed => {
                let speeds = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
                let idx = speeds
                    .iter()
                    .position(|&s| (s - self.cfg.speed).abs() < 0.05)
                    .unwrap_or(2);
                self.cfg.speed = speeds[(idx + 1) % speeds.len()];
                if let Some(p) = self.player.as_ref() {
                    p.set_speed(self.cfg.speed);
                }
                self.needs_save = true;
            }
            Action::CycleSpatial => {
                self.cfg.spatial = self.cfg.spatial.cycle();
                if let Some(p) = self.player.as_mut() {
                    p.set_spatial(self.cfg.spatial);
                }
                self.needs_save = true;
                let ar = self.cfg.language.is_rtl();
                self.toast(format!(
                    "{}: {}",
                    if ar { "الصوت المحيطي" } else { "Spatial Audio" },
                    self.cfg.spatial.label(ar)
                ));
            }
            Action::CycleEq => {
                self.cfg.eq_preset = self.cfg.eq_preset.cycle();
                if let Some(p) = self.player.as_mut() {
                    p.set_eq(self.cfg.eq_preset);
                }
                self.needs_save = true;
                let ar = self.cfg.language.is_rtl();
                self.toast(format!(
                    "{}: {}",
                    if ar { "معادل الصوت" } else { "Equalizer" },
                    self.cfg.eq_preset.label(ar)
                ));
            }
            Action::CycleAspect => {
                self.cfg.aspect = self.cfg.aspect.cycle();
                self.needs_save = true;
            }
            Action::CycleVisualizer => {
                self.cfg.visualizer = self.cfg.visualizer.cycle();
                self.needs_save = true;
            }
            Action::ZoomIn => {
                self.img_zoom = (self.img_zoom * 1.25).min(8.0);
            }
            Action::ZoomOut => {
                self.img_zoom = (self.img_zoom / 1.25).max(0.2);
            }
            Action::RotateImage => {
                self.img_rotation = (self.img_rotation + 90.0) % 360.0;
            }
            Action::FlipH => {
                self.img_flip_h = !self.img_flip_h;
            }
            Action::FlipV => {
                self.img_flip_v = !self.img_flip_v;
            }
            Action::ToggleImgInfo => {
                self.show_img_info = !self.show_img_info;
            }
            Action::ToggleCrop => {
                self.crop_mode = !self.crop_mode;
                self.crop_has_sel = false;
                if self.crop_mode {
                    self.img_zoom = 1.0;
                    self.img_pan_x = 0.0;
                    self.img_pan_y = 0.0;
                    self.img_rotation = 0.0;
                    self.img_flip_h = false;
                    self.img_flip_v = false;
                }
            }
            Action::ToggleFilmstrip => {
                self.show_filmstrip = !self.show_filmstrip;
            }
            Action::JumpImgSibling(idx) => {
                if idx < self.img_siblings.len() {
                    self.img_sib_index = idx;
                    let path = self.img_siblings[idx].clone();
                    self.open_media_item(path, self.current_index);
                }
            }
            Action::ResetImage => {
                self.img_zoom = 1.0;
                self.img_pan_x = 0.0;
                self.img_pan_y = 0.0;
                self.img_rotation = 0.0;
                self.img_flip_h = false;
                self.img_flip_v = false;
            }
            Action::ToggleSlideshow => {
                self.slideshow_active = !self.slideshow_active;
                self.slideshow_elapsed = 0.0;
            }
            Action::SelectPlaylist(idx) => {
                if idx < self.cfg.playlists.len() {
                    self.renaming_playlist = false;
                    self.cfg.active_playlist = idx;
                    self.playlist_scroll = 0.0;
                    self.needs_save = true;
                }
            }
            Action::NewPlaylist => {
                if self.cfg.playlists.len() < 8 {
                    self.renaming_playlist = false;
                    let n = self.cfg.playlists.len() + 1;
                    let name = if self.cfg.language.is_rtl() {
                        format!("القائمة {n}")
                    } else {
                        format!("List {n}")
                    };
                    self.cfg.playlists.push(Playlist {
                        name,
                        items: Vec::new(),
                    });
                    self.cfg.active_playlist = self.cfg.playlists.len() - 1;
                    self.needs_save = true;
                }
            }
            Action::RenamePlaylistStart => {
                if self.renaming_playlist {
                    let trimmed = self.rename_buf.trim().to_string();
                    if !trimmed.is_empty() {
                        self.cfg.playlists[self.cfg.active_playlist].name = trimmed;
                        self.needs_save = true;
                        self.flush_position_and_stats();
                    }
                    self.renaming_playlist = false;
                } else {
                    self.rename_buf = self.cfg.playlists[self.cfg.active_playlist].name.clone();
                    self.renaming_playlist = true;
                }
            }
            Action::DeleteActivePlaylist => {
                if self.cfg.playlists.len() > 1 {
                    self.renaming_playlist = false;
                    let idx = self.cfg.active_playlist;
                    self.cfg.playlists.remove(idx);
                    if self.cfg.active_playlist >= self.cfg.playlists.len() {
                        self.cfg.active_playlist = self.cfg.playlists.len() - 1;
                    }
                    self.playlist_scroll = 0.0;
                    self.current_index = None;
                    self.needs_save = true;
                    self.flush_position_and_stats();
                    let ar = self.cfg.language.is_rtl();
                    self.toast(if ar { "تم حذف القائمة" } else { "Playlist deleted" });
                }
            }
            Action::PlaylistAddFiles => {
                self.pending_cmds
                    .push(PendingCommand::OpenFile { autoplay: false });
            }
            Action::PlaylistAddFolder => {
                self.pending_cmds
                    .push(PendingCommand::OpenFolder { autoplay: false });
            }
            Action::ImportM3u => {
                self.pending_cmds.push(PendingCommand::ImportM3u);
            }
            Action::ExportM3u => {
                self.pending_cmds.push(PendingCommand::ExportM3u);
            }
            Action::PlaylistClear => {
                self.cfg.playlists[self.cfg.active_playlist].items.clear();
                self.current_index = None;
                self.playlist_scroll = 0.0;
                self.needs_save = true;
            }
            Action::PlaylistPlay(idx) => {
                if let Some(path) = self.cfg.playlists[self.cfg.active_playlist]
                    .items
                    .get(idx)
                    .cloned()
                {
                    self.open_media_item(path, Some(idx));
                    self.tab = Tab::Player;
                    self.show_audio_queue = false;
                    self.ensure_audio_window_size();
                }
            }
            Action::PlaylistRemove(idx) => {
                let items = &mut self.cfg.playlists[self.cfg.active_playlist].items;
                if idx < items.len() {
                    items.remove(idx);
                    if self.current_index == Some(idx) {
                        self.current_index = None;
                    } else if let Some(c) = self.current_index {
                        if idx < c {
                            self.current_index = Some(c - 1);
                        }
                    }
                    self.needs_save = true;
                }
            }
            Action::PlaylistMoveUp(idx) => {
                let items = &mut self.cfg.playlists[self.cfg.active_playlist].items;
                if idx > 0 && idx < items.len() {
                    items.swap(idx, idx - 1);
                    if self.current_index == Some(idx) {
                        self.current_index = Some(idx - 1);
                    } else if self.current_index == Some(idx - 1) {
                        self.current_index = Some(idx);
                    }
                    self.needs_save = true;
                }
            }
            Action::PlaylistMoveDown(idx) => {
                let items = &mut self.cfg.playlists[self.cfg.active_playlist].items;
                if idx + 1 < items.len() {
                    items.swap(idx, idx + 1);
                    if self.current_index == Some(idx) {
                        self.current_index = Some(idx + 1);
                    } else if self.current_index == Some(idx + 1) {
                        self.current_index = Some(idx);
                    }
                    self.needs_save = true;
                }
            }
            Action::LibFilter(f) => {
                self.lib_filter = f;
                self.lib_scroll = 0.0;
            }
            Action::CycleLibSort => {
                self.lib_sort = self.lib_sort.cycle();
                self.lib_scroll = 0.0;
            }
            Action::LibAddFolder => {
                self.pending_cmds.push(PendingCommand::LibAddFolder);
            }
            Action::LibRemoveFolder(idx) => {
                if idx < self.cfg.library_folders.len() {
                    self.cfg.library_folders.remove(idx);
                    self.rescan_library();
                    self.needs_save = true;
                }
            }
            Action::LibPlayAll => {
                let filtered = self.filtered_library();
                if !filtered.is_empty() {
                    let first = filtered[0].clone();
                    self.cfg.playlists[self.cfg.active_playlist].items = filtered;
                    self.open_media_item(first, Some(0));
                    self.tab = Tab::Player;
                    self.ensure_audio_window_size();
                    self.needs_save = true;
                }
            }
            Action::LibOpenItem(idx) => {
                let filtered = self.filtered_library();
                if let Some(path) = filtered.get(idx).cloned() {
                    self.handle_open_paths_ex(vec![PathBuf::from(&path)], true, false);
                    self.ensure_audio_window_size();
                }
            }
            Action::LibAddToPlaylist(idx) => {
                let filtered = self.filtered_library();
                if let Some(path) = filtered.get(idx).cloned() {
                    let pl_idx = self.cfg.active_playlist;
                    if !self.cfg.playlists[pl_idx]
                        .items
                        .iter()
                        .any(|x| x.eq_ignore_ascii_case(&path))
                    {
                        self.cfg.playlists[pl_idx].items.push(path.clone());
                        self.needs_save = true;
                    }
                    let msg = format!(
                        "{}: {}",
                        strings(self.cfg.language).added_to_list,
                        display_name(&path)
                    );
                    self.toast(msg);
                }
            }
            Action::ToggleAutoSub => {
                self.cfg.auto_subtitle = !self.cfg.auto_subtitle;
                self.needs_save = true;
            }
            Action::CycleSubSize => {
                self.cfg.subtitle_size = self.cfg.subtitle_size.cycle();
                self.needs_save = true;
            }
            Action::CycleSeekStep => {
                self.cfg.seek_step_secs = match self.cfg.seek_step_secs {
                    5 => 10,
                    10 => 15,
                    _ => 5,
                };
                self.needs_save = true;
            }
            Action::ToggleRememberPos => {
                self.cfg.remember_position = !self.cfg.remember_position;
                self.needs_save = true;
            }
            Action::ToggleImageNewWin => {
                self.cfg.image_new_window = !self.cfg.image_new_window;
                self.needs_save = true;
            }
            Action::ToggleVideoNewWin => {
                self.cfg.video_new_window = !self.cfg.video_new_window;
                self.needs_save = true;
            }
            Action::ToggleVideoBarWidth => {
                self.cfg.video_bar_full_width = !self.cfg.video_bar_full_width;
                self.needs_save = true;
            }
            Action::CycleVideoQuality => {
                self.cfg.video_quality = self.cfg.video_quality.cycle();
                self.renderer.set_video_quality(self.cfg.video_quality);
                let gpu_tier = crate::mpv_player::GpuTier::resolve(
                    self.renderer.gpu_vram_mb,
                    self.cfg.video_quality,
                );
                if let Some(p) = self.player.as_mut() {
                    p.set_gpu_tier(gpu_tier);
                }
                self.needs_save = true;
            }
            Action::ToggleOpenLast => {
                self.cfg.open_last_on_start = !self.cfg.open_last_on_start;
                self.needs_save = true;
            }
            Action::ClearRecent => {
                self.cfg.recent.clear();
                self.pending_delta.recent_push.clear();
                self.pending_delta.clear_recent = true;
                self.flush_position_and_stats();
                self.toast(strings(self.cfg.language).cleared_recent_toast);
            }
            Action::ClearPositions => {
                self.cfg.positions.clear();
                self.pending_delta.pos_updates.clear();
                self.pending_delta.pos_removes.clear();
                self.pending_delta.clear_positions = true;
                self.pending_resume_seek = None;
                self.flush_position_and_stats();
                self.toast(strings(self.cfg.language).cleared_pos_toast);
            }
            Action::ResetStats => {
                self.cfg.reset_stats();
                self.playback_accum_sec = 0.0;
                self.pending_delta.video_sec = 0.0;
                self.pending_delta.audio_sec = 0.0;
                self.pending_delta.video_plays = 0;
                self.pending_delta.audio_plays = 0;
                self.pending_delta.image_views = 0;
                self.pending_delta.reset_stats = true;
                self.flush_position_and_stats();
                self.toast(strings(self.cfg.language).reset_stats_toast);
            }
            Action::OpenDefaultApps => {
                self.pending_cmds.push(PendingCommand::OpenDefaultApps);
                self.toast(strings(self.cfg.language).assoc_done);
            }
            Action::SeekBar
            | Action::VolumeDial
            | Action::ImageCanvas
            | Action::LibSearchBox
            | Action::QueueSearchBox
            | Action::PlaylistDragHandle(_)
            | Action::Noop => {}
        }
    }

    // ======================== RENDER DISPATCH ========================

    pub fn render_initial(&mut self) {
        self.render_inner(false, true);
    }

    pub fn render_immediate(&mut self) {
        self.render_inner(true, true);
    }

    pub fn render(&mut self) {
        self.render_inner(true, false);
    }

    fn render_inner(&mut self, poll_video: bool, immediate: bool) {
        self.dirty = false;
        self.hits.clear();
        self.renderer.sync_client_size(self.hwnd);

        // Always update video texture BEFORE Direct2D BeginDraw() so libmpv's D3D11 renderer
        // never disturbs an active Direct2D draw pass.
        if poll_video && self.current_kind == Some(MediaKind::Video) && (self.tab == Tab::Player || self.mini_mode) {
            if let Some(p) = self.player.as_mut() {
                if p.loaded {
                    let _ = p.transfer_video_frame(&self.renderer.d3d_device);
                }
            }
        }

        let w = self.renderer.width_dip;
        let h = self.renderer.height_dip;
        let lang = self.cfg.language;

        if self.mini_mode {
            self.renderer.begin(theme::BG);
            if self.current_kind == Some(MediaKind::Audio) || h < 140.0 {
                self.render_mini_audio_bar(w, h);
            } else {
                self.render_header(w, true);
                let stage = RectF::new(6.0, 30.0, (w - 12.0).max(60.0), (h - 68.0).max(50.0));
                self.render_mini_stage(stage);
                let bar = RectF::new(6.0, h - 35.0, (w - 12.0).max(60.0), 30.0);
                self.render_mini_controls(bar);
            }
        } else if self.tab == Tab::Player {
            match self.current_kind {
                Some(MediaKind::Image) => self.render_image_viewer(w, h),
                Some(MediaKind::Audio) => self.render_audio_player(w, h),
                Some(MediaKind::Video) => self.render_video_player(w, h),
                None => self.render_home_hub(w, h),
            }
        } else {
            self.renderer.begin(theme::BG);
            self.render_header(w, false);
            let content = RectF::new(20.0, 56.0, (w - 40.0).max(200.0), (h - 130.0).max(160.0));
            match self.tab {
                Tab::Browse => self.render_browse_tab(content),
                Tab::Stats => self.render_stats_tab(content),
                Tab::Player => {}
            }
            self.render_bottom_nav(w, h);
        }

        // Crisp subtle window border when windowed
        if !self.fullscreen {
            self.renderer.stroke_rounded(
                RectF::new(0.5, 0.5, (w - 1.0).max(1.0), (h - 1.0).max(1.0)),
                0.0,
                theme::BORDER_SUBTLE,
                1.0,
            );
        }

        // Toast pill
        if let Some((msg, _)) = self.status_toast.as_ref() {
            let tw = (msg.chars().count() as f32 * 8.6 + 44.0).clamp(150.0, (w - 50.0).max(150.0));
            let tr = RectF::new((w - tw) * 0.5, 58.0, tw, 34.0);
            self.renderer.fill_rounded(tr, 17.0, theme::accent_soft());
            self.renderer
                .draw_text(msg, tr, FontKind::BodyBold, theme::TEXT_DARK, TextAlign::Center, lang);
        }

        // Error banner
        if let Some(err) = self.error_banner.as_ref() {
            let ew = (w - 60.0).clamp(220.0, 620.0);
            let er = RectF::new((w - ew) * 0.5, 62.0, ew, 38.0);
            self.renderer.fill_rounded(er, 12.0, theme::rgba(0x4E221D, 0.94));
            self.renderer.stroke_rounded(er, 12.0, theme::DANGER, 1.0);
            self.renderer
                .draw_text(err, er.inset(8.0), FontKind::Small, theme::CREAM, TextAlign::Center, lang);
        }

        // Hover seek-bar time tooltip (live MM:SS preview before clicking)
        let mut drew_seek_tip = false;
        if let Some(zone) = self
            .hits
            .iter()
            .rev()
            .find(|h| h.action == Action::SeekBar && h.rect.contains(self.mouse_x, self.mouse_y))
        {
            let dur = self.player.as_ref().map(|p| p.duration).unwrap_or(0.0);
            if dur > 0.0 {
                let pad_x = 10.0;
                let usable = (zone.rect.w - pad_x * 2.0).max(1.0);
                let t = ((self.mouse_x - (zone.rect.x + pad_x)) / usable).clamp(0.0, 1.0) as f64;
                let hx = zone.rect.x + pad_x + (t as f32) * usable;
                self.renderer.line(
                    hx,
                    zone.rect.y + 3.0,
                    hx,
                    zone.rect.bottom() - 3.0,
                    theme::rgba(0xF5EBE1, 0.48),
                    1.5,
                );
                let hover_sec = t * dur;
                let chap_title = self
                    .chapters
                    .iter()
                    .rev()
                    .find(|(ct, _)| *ct <= hover_sec + 0.5)
                    .map(|(_, title)| title.as_str());
                let lbl = if let Some(ch) = chap_title {
                    format!("{}  •  {}", format_time(hover_sec), ch.chars().take(26).collect::<String>())
                } else {
                    format_time(hover_sec)
                };
                let tw = (lbl.chars().count() as f32 * 8.0 + 20.0).clamp(54.0, 290.0);
                let tx = (hx - tw * 0.5).clamp(8.0, (w - tw - 8.0).max(8.0));
                let ty = (zone.rect.y - 28.0).max(6.0);
                // Video Seek-Bar Hover Thumbnail Preview (160x90 rounded card above timestamp!)
                // Skip extra thumbnail decode while actively dragging the bar so scrubbing stays 100% smooth.
                if self.drag != DragMode::Seek
                    && self.current_kind == Some(MediaKind::Video)
                    && self.tab == Tab::Player
                {
                    if let Some(vpath) = self.current_path.clone() {
                        let bucket = ((hover_sec / 2.0).round() as i32) * 2;
                        if let Some(frame) = self.seek_thumbs.get_or_request(&vpath, hover_sec).cloned() {
                            let pw = 160.0f32;
                            let ph = 90.0f32;
                            let px = (hx - pw * 0.5).clamp(10.0, (w - pw - 10.0).max(10.0));
                            let py = (ty - ph - 6.0).max(52.0);
                            let pr = RectF::new(px, py, pw, ph);
                            self.renderer.fill_rounded(pr, 10.0, theme::SURFACE_DEEP);
                            self.renderer.draw_seek_preview(bucket, &frame, pr, 10.0);
                            self.renderer.stroke_rounded(pr, 10.0, theme::BORDER, 1.2);
                        }
                    }
                }
                let tr = RectF::new(tx, ty, tw, 22.0);
                self.renderer.fill_rounded(tr, 7.0, theme::SURFACE_ELEVATED);
                self.renderer.stroke_rounded(tr, 7.0, theme::BORDER, 1.0);
                self.renderer.draw_text(
                    &lbl,
                    tr.inset(4.0),
                    if chap_title.is_some() { FontKind::Small } else { FontKind::Mono },
                    theme::accent_soft(),
                    TextAlign::Center,
                    Language::En,
                );
                drew_seek_tip = true;
            }
        }

        // Lightweight icon-button hover tooltip after cursor rests >= 0.30s
        if !drew_seek_tip
            && self.drag == DragMode::None
            && self.last_mouse_move.elapsed().as_secs_f32() >= 0.30
        {
            if let Some(zone) = self
                .hits
                .iter()
                .rev()
                .find(|h| h.rect.contains(self.mouse_x, self.mouse_y) && self.tooltip_for_action(h.action).is_some())
            {
                if let Some(tip) = self.tooltip_for_action(zone.action) {
                    let tw = (tip.chars().count() as f32 * 7.6 + 22.0).clamp(58.0, 260.0);
                    let tx = (zone.rect.cx() - tw * 0.5).clamp(8.0, (w - tw - 8.0).max(8.0));
                    let ty = if zone.rect.y < 64.0 {
                        (zone.rect.bottom() + 6.0).min(h - 28.0)
                    } else {
                        (zone.rect.y - 28.0).max(6.0)
                    };
                    let tr = RectF::new(tx, ty, tw, 24.0);
                    self.renderer.fill_rounded(tr, 8.0, theme::SURFACE_ELEVATED);
                    self.renderer.stroke_rounded(tr, 8.0, theme::BORDER, 1.0);
                    self.renderer.draw_text(
                        tip,
                        tr.inset(2.0),
                        FontKind::Small,
                        theme::CREAM,
                        TextAlign::Center,
                        lang,
                    );
                }
            }
        }

        if immediate || self.in_size_move {
            self.renderer.end_immediate();
        } else {
            self.renderer.end();
        }
    }

    fn tooltip_for_action(&self, action: Action) -> Option<&'static str> {
        let ar = self.cfg.language.is_rtl();
        Some(match action {
            Action::GoHub => if ar { "المكتبة والقوائم" } else { "Library & Playlists" },
            Action::TogglePin => {
                if self.pinned {
                    if ar { "إلغاء تثبيت النافذة" } else { "Unpin window" }
                } else if ar {
                    "تثبيت النافذة (التالي يفتح بجديد)"
                } else {
                    "Pin window (open next in new)"
                }
            }
            Action::ToggleMini => if ar { "النافذة المصغّرة (P)" } else { "Mini Player (P)" },
            Action::WinMin => if ar { "تصغير" } else { "Minimize" },
            Action::AppUpdate => match self.updater.state() {
                UpdateState::Available { .. } => {
                    if ar { "تحميل التحديث الجديد" } else { "Download new update" }
                }
                UpdateState::Downloading { .. } => {
                    if ar { "جاري تحميل التحديث..." } else { "Downloading update..." }
                }
                UpdateState::ReadyToRestart { .. } => {
                    if ar { "إعادة التشغيل وتثبيت التحديث" } else { "Restart and install update" }
                }
                UpdateState::Idle => "",
            },
            Action::WinMax => {
                let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
                if zoomed {
                    if ar { "استعادة الحجم" } else { "Restore" }
                } else if ar {
                    "تكبير"
                } else {
                    "Maximize"
                }
            }
            Action::WinClose => if ar { "إغلاق" } else { "Close" },
            Action::ToggleQueue => if ar { "قائمة التشغيل" } else { "Queue" },
            Action::CycleVisualizer => if ar { "تغيير شكل الموجات" } else { "Cycle visualizer" },
            Action::ToggleFullscreen => if ar { "ملء الشاشة (F11)" } else { "Fullscreen (F11)" },
            Action::RotateImage => if ar { "تدوير 90°" } else { "Rotate 90°" },
            Action::FlipH => if ar { "قلب أفقي (H)" } else { "Flip horizontal (H)" },
            Action::FlipV => if ar { "قلب عمودي (V)" } else { "Flip vertical (V)" },
            Action::ToggleImgInfo => if ar { "معلومات الصورة (I)" } else { "Image info (I)" },
            Action::ImportM3u => if ar { "استيراد قائمة M3U" } else { "Import M3U playlist" },
            Action::ExportM3u => if ar { "تصدير قائمة M3U" } else { "Export M3U playlist" },
            Action::CycleLibSort => if ar { "تغيير ترتيب الملفات" } else { "Cycle sort order" },
            Action::RenamePlaylistStart => if ar { "إعادة تسمية القائمة" } else { "Rename playlist" },
            Action::DeleteActivePlaylist => if ar { "حذف القائمة الحالية" } else { "Delete playlist" },
            Action::ZoomIn => if ar { "تكبير" } else { "Zoom in" },
            Action::ZoomOut => if ar { "تصغير" } else { "Zoom out" },
            Action::ResetImage => if ar { "الحجم الأصلي 100%" } else { "Reset zoom (100%)" },
            Action::Prev => if ar { "السابق" } else { "Previous" },
            Action::Next => if ar { "التالي" } else { "Next" },
            Action::PlayPause => {
                if self.current_kind == Some(MediaKind::Video) && self.video_ended {
                    if ar { "إعادة تشغيل الفيديو (Space)" } else { "Replay Video (Space)" }
                } else if ar {
                    "تشغيل / إيقاف (Space)"
                } else {
                    "Play / Pause (Space)"
                }
            }
            Action::Stop => if ar { "إيقاف" } else { "Stop" },
            Action::ToggleMute => if ar { "كتم / إلغاء الكتم (M)" } else { "Mute / Unmute (M)" },
            Action::ToggleShuffle => if ar { "خلط عشوائي" } else { "Shuffle" },
            Action::CycleRepeat => if ar { "التكرار" } else { "Repeat" },
            Action::OpenFile => if ar { "فتح ملف" } else { "Open file" },
            _ => return None,
        })
    }

    // ======================== 1) HOME HUB (no file open) ========================

    fn render_home_hub(&mut self, w: f32, h: f32) {
        let lang = self.cfg.language;
        let s = strings(lang);

        self.renderer.begin(theme::BG);
        self.render_header(w, false);

        let stage = RectF::new(22.0, 60.0, (w - 44.0).max(200.0), (h - 140.0).max(180.0));
        self.renderer.fill_rounded(stage, 26.0, theme::SURFACE_DEEP);
        self.renderer.stroke_rounded(stage, 26.0, theme::BORDER, 1.0);

        let cx = stage.cx();
        let cy = stage.cy();
        let logo_s = (stage.h * 0.30).clamp(64.0, 134.0);
        self.renderer.draw_banana(
            RectF::new(cx - logo_s * 0.5, cy - logo_s * 0.96, logo_s, logo_s),
            0.98,
        );
        self.renderer
            .draw_wordmark(RectF::new(cx - 78.0, cy + 4.0, 156.0, 48.0), 0.96);
        self.renderer.draw_text(
            s.drop_title,
            RectF::new(stage.x + 24.0, cy + 60.0, stage.w - 48.0, 28.0),
            FontKind::Medium,
            theme::CREAM_MUTED,
            TextAlign::Center,
            lang,
        );
        self.renderer.draw_text(
            s.drop_hint,
            RectF::new(stage.x + 24.0, cy + 88.0, stage.w - 48.0, 20.0),
            FontKind::Small,
            theme::TEXT_MUTED,
            TextAlign::Center,
            Language::En,
        );

        let bw = 144.0;
        let bh = 40.0;
        let b1 = RectF::new(cx - bw - 8.0, cy + 122.0, bw, bh);
        let b2 = RectF::new(cx + 8.0, cy + 122.0, bw, bh);
        self.draw_button(
            b1,
            s.open_file,
            theme::CREAM,
            theme::TEXT_DARK,
            None,
            20.0,
            FontKind::BodyBold,
            Action::OpenFile,
        );
        self.draw_button(
            b2,
            s.open_folder,
            theme::SURFACE_ELEVATED,
            theme::CREAM,
            Some(theme::BORDER),
            20.0,
            FontKind::BodyBold,
            Action::OpenFolder,
        );

        self.render_bottom_nav(w, h);
    }

    // ======================== 2) SIMPLIFIED IMAGE VIEWER ========================

    fn render_image_viewer(&mut self, w: f32, h: f32) {
        let lang = self.cfg.language;
        let bg = theme::rgb(0x14110E);
        self.renderer.begin(bg);

        // Edge-to-edge full canvas for the photo!
        let top_pad = if self.fullscreen { 0.0 } else { 44.0 };
        let canvas = RectF::new(0.0, top_pad, w, (h - top_pad).max(80.0));
        self.hits.push(HitZone {
            rect: canvas,
            action: Action::ImageCanvas,
        });
        self.renderer.push_clip(canvas);
        self.renderer.draw_image_transformed(
            canvas.inset(if self.fullscreen { 0.0 } else { 14.0 }),
            self.img_zoom,
            self.img_pan_x,
            self.img_pan_y,
            self.img_rotation,
            self.img_flip_h,
            self.img_flip_v,
        );
        self.renderer.pop_clip();

        // Quick Crop overlay (drag selection box + crisp hint bar)
        if self.crop_mode {
            let hint = if lang.is_rtl() {
                "وضع القصّ: اسحب لتحديد المنطقة  •  Enter حفظ نسخة بجانب الأصل ونسخها  •  Ctrl+C نسخ فقط  •  Esc إلغاء"
            } else {
                "Crop mode: drag to select  •  Enter Save beside original & Copy  •  Ctrl+C Copy only  •  Esc Cancel"
            };
            let hw = (hint.chars().count() as f32 * 7.4 + 32.0).clamp(260.0, w - 32.0);
            let hr = RectF::new((w - hw) * 0.5, if self.fullscreen { 14.0 } else { 54.0 }, hw, 28.0);
            self.renderer.fill_rounded(hr, 14.0, theme::rgba(0x231D19, 0.92));
            self.renderer.stroke_rounded(hr, 14.0, theme::accent(), 1.0);
            self.renderer.draw_text(hint, hr, FontKind::Small, theme::accent_soft(), TextAlign::Center, lang);
            if self.crop_has_sel {
                let x0 = self.crop_start.0.min(self.crop_end.0);
                let y0 = self.crop_start.1.min(self.crop_end.1);
                let cw = (self.crop_end.0 - self.crop_start.0).abs();
                let ch = (self.crop_end.1 - self.crop_start.1).abs();
                let sel = RectF::new(x0, y0, cw, ch);
                self.renderer.fill_rounded(sel, 2.0, theme::rgba(0xE86E42, 0.14));
                self.renderer.stroke_rounded(sel, 2.0, theme::accent(), 2.0);
            }
        }

        // Optional Image Filmstrip right above the bottom toolbar
        if self.show_filmstrip && self.img_siblings.len() > 1 {
            let max_vis = 9usize.min(self.img_siblings.len());
            let tw = 62.0f32;
            let th = 46.0f32;
            let gap = 6.0f32;
            let strip_w = (max_vis as f32 * (tw + gap) - gap + 16.0).min(w - 28.0);
            let strip = RectF::new((w - strip_w) * 0.5, h - 134.0, strip_w, th + 14.0);
            self.renderer.fill_rounded(strip, 14.0, theme::rgba(0x231D19, 0.92));
            self.renderer.stroke_rounded(strip, 14.0, theme::BORDER, 1.0);
            self.hits.push(HitZone { rect: strip, action: Action::Noop });

            let half = max_vis / 2;
            let start_i = if self.img_sib_index <= half {
                0
            } else if self.img_sib_index + half >= self.img_siblings.len() {
                self.img_siblings.len().saturating_sub(max_vis)
            } else {
                self.img_sib_index - half
            };
            let mut sx = strip.x + 8.0;
            for idx in start_i..(start_i + max_vis).min(self.img_siblings.len()) {
                let tr = RectF::new(sx, strip.y + 7.0, tw, th);
                let path = self.img_siblings[idx].clone();
                let wic = &self.wic;
                self.renderer.draw_thumb_cached(&path, tr, || {
                    decode_image_file(wic, Path::new(&path), 160).map(|mut img| img.frames.remove(0))
                });
                let active = idx == self.img_sib_index;
                self.renderer.stroke_rounded(
                    tr,
                    6.0,
                    if active { theme::accent() } else { theme::BORDER_SUBTLE },
                    if active { 2.0 } else { 1.0 },
                );
                self.hits.push(HitZone {
                    rect: tr,
                    action: Action::JumpImgSibling(idx),
                });
                sx += tw + gap;
            }
        }

        // Optional floating Image Info card (toggled via 'i' button, I key, or context menu)
        if self.show_img_info {
            if let Some(path_str) = self.current_path.as_ref() {
                let p = Path::new(path_str);
                let size_str = std::fs::metadata(p)
                    .map(|m| format_file_size(m.len()))
                    .unwrap_or_else(|_| "-".to_string());
                let date_str = modified_date_string(p);
                let dims_str = self
                    .loaded_image
                    .as_ref()
                    .map(|img| format!("{} × {} px", img.width, img.height))
                    .unwrap_or_else(|| "-".to_string());
                let ext = file_ext_upper(path_str);
                let fname = display_name(path_str);
                let folder = p
                    .parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mut tf_parts = Vec::new();
                if self.img_rotation.abs() > 0.1 {
                    tf_parts.push(format!("{:.0}°", self.img_rotation));
                }
                if self.img_flip_h {
                    tf_parts.push("FlipH".to_string());
                }
                if self.img_flip_v {
                    tf_parts.push("FlipV".to_string());
                }
                let tf_str = if tf_parts.is_empty() {
                    format!("{:.0}%", self.img_zoom * 100.0)
                } else {
                    format!("{:.0}%  •  {}", self.img_zoom * 100.0, tf_parts.join(" + "))
                };

                let cw = 316.0f32.min(w - 32.0);
                let ch = 194.0;
                let cx = if lang.is_rtl() { w - cw - 16.0 } else { 16.0 };
                let cy = if self.fullscreen { 16.0 } else { 56.0 };
                let card = RectF::new(cx, cy, cw, ch);
                self.renderer.fill_rounded(card, 16.0, theme::rgba(0x231D19, 0.94));
                self.renderer.stroke_rounded(card, 16.0, theme::BORDER, 1.0);
                self.hits.push(HitZone { rect: card, action: Action::Noop });

                let title = if lang.is_rtl() { "معلومات الصورة" } else { "Image Info" };
                let title_r = if lang.is_rtl() {
                    RectF::new(card.x + 38.0, card.y + 10.0, card.w - 52.0, 22.0)
                } else {
                    RectF::new(card.x + 14.0, card.y + 10.0, card.w - 52.0, 22.0)
                };
                self.renderer.draw_text(
                    title,
                    title_r,
                    FontKind::BodyBold,
                    theme::accent_soft(),
                    TextAlign::Leading,
                    lang,
                );
                let close_r = if lang.is_rtl() {
                    RectF::new(card.x + 10.0, card.y + 8.0, 22.0, 22.0)
                } else {
                    RectF::new(card.right() - 32.0, card.y + 8.0, 22.0, 22.0)
                };
                self.draw_pill_btn(close_r, "×", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::ToggleImgInfo);
                self.renderer.line(card.x + 12.0, card.y + 36.0, card.right() - 12.0, card.y + 36.0, theme::BORDER_SUBTLE, 0.8);

                let rows: [(&str, String); 6] = if lang.is_rtl() {
                    [
                        ("الاسم", fname),
                        ("الصيغة", ext),
                        ("الأبعاد", dims_str),
                        ("الحجم", size_str),
                        ("التاريخ", date_str),
                        ("العرض", tf_str),
                    ]
                } else {
                    [
                        ("Name", fname),
                        ("Format", ext),
                        ("Size", dims_str),
                        ("File", size_str),
                        ("Modified", date_str),
                        ("View", tf_str),
                    ]
                };
                let mut ry = card.y + 42.0;
                for (lbl, val) in rows {
                    let lbl_r = if lang.is_rtl() {
                        RectF::new(card.right() - 78.0, ry, 64.0, 20.0)
                    } else {
                        RectF::new(card.x + 14.0, ry, 64.0, 20.0)
                    };
                    let val_r = if lang.is_rtl() {
                        RectF::new(card.x + 14.0, ry, card.w - 96.0, 20.0)
                    } else {
                        RectF::new(card.x + 82.0, ry, card.w - 96.0, 20.0)
                    };
                    self.renderer.draw_text(lbl, lbl_r, FontKind::Small, theme::TEXT_MUTED, TextAlign::Leading, lang);
                    let vlang = if contains_arabic(&val) { Language::Ar } else { Language::En };
                    self.renderer.draw_text(&val, val_r, FontKind::Small, theme::CREAM, TextAlign::Trailing, vlang);
                    ry += 21.0;
                }
                self.renderer.draw_text(
                    &folder,
                    RectF::new(card.x + 14.0, card.bottom() - 23.0, card.w - 28.0, 18.0),
                    FontKind::Small,
                    theme::TEXT_MUTED,
                    TextAlign::Leading,
                    if contains_arabic(&folder) { Language::Ar } else { Language::En },
                );
            }
        }

        // Slim dedicated photo header (no clutter; block canvas hits on header bar)
        if !self.fullscreen {
            let hdr = RectF::new(0.0, 0.0, w, 44.0);
            self.renderer.fill_rounded(hdr, 0.0, theme::rgba(0x1B1714, 0.96));
            self.renderer
                .line(0.0, 44.0, w, 44.0, theme::BORDER_SUBTLE, 0.8);

            // Left: back to Hub/Library button + filename
            let hub_r = RectF::new(12.0, 8.0, 30.0, 28.0);
            self.draw_pill_btn(hub_r, "⊞", theme::SURFACE, theme::SURFACE_HOVER, Action::GoHub);

            let title = self
                .current_path
                .as_deref()
                .map(display_name)
                .unwrap_or_default();
            let title_x = hub_r.right() + 10.0;
            let meta_reserve = 250.0;
            if w > 520.0 {
                let title_lang = if contains_arabic(&title) { Language::Ar } else { Language::En };
                self.renderer.draw_text(
                    &title,
                    RectF::new(title_x, 6.0, (w - title_x - meta_reserve - 160.0).max(80.0), 32.0),
                    FontKind::Body,
                    theme::CREAM,
                    TextAlign::Leading,
                    title_lang,
                );
            }

            // Window controls on right + Pin button (keeps this photo open when opening another!)
            let close_r = RectF::new(w - 38.0, 8.0, 28.0, 28.0);
            let max_r = RectF::new(w - 70.0, 8.0, 28.0, 28.0);
            let min_r = RectF::new(w - 102.0, 8.0, 28.0, 28.0);
            let pin_r = RectF::new(w - 138.0, 8.0, 28.0, 28.0);
            self.draw_pill_btn(close_r, "×", theme::SURFACE, theme::DANGER, Action::WinClose);
            self.draw_win_max_btn(max_r);
            self.draw_pill_btn(min_r, "–", theme::SURFACE, theme::SURFACE_HOVER, Action::WinMin);
            self.draw_pin_btn(pin_r);

            // Compact resolution + folder counter pill
            if let Some(img) = self.loaded_image.as_ref() {
                let count_txt = if self.img_siblings.len() > 1 {
                    format!("  •  {}/{}", self.img_sib_index + 1, self.img_siblings.len())
                } else {
                    String::new()
                };
                let info = format!(
                    "{}×{}{}{}",
                    img.width,
                    img.height,
                    if img.frames.len() > 1 { " • GIF" } else { "" },
                    count_txt
                );
                let bw = (info.len() as f32 * 7.6 + 24.0).clamp(96.0, 210.0);
                let badge = RectF::new(pin_r.x - bw - 10.0, 9.0, bw, 26.0);
                self.renderer.fill_rounded(badge, 13.0, theme::SURFACE);
                self.renderer.draw_text(
                    &info,
                    badge,
                    FontKind::Mono,
                    theme::CREAM_MUTED,
                    TextAlign::Center,
                    Language::En,
                );
            }
        }

        // Ultra-clean floating photo toolbar pill at the bottom (exact symmetric 8px padding, no play button)
        let tb_w = 386.0f32.min(w - 28.0);
        let tb_h = 46.0;
        let tb = RectF::new((w - tb_w) * 0.5, h - tb_h - 18.0, tb_w, tb_h);
        self.renderer
            .fill_rounded(tb, 23.0, theme::rgba(0x231D19, 0.90));
        self.renderer
            .stroke_rounded(tb, 23.0, theme::BORDER, 1.0);
        // Absorb clicks/double-clicks between buttons so they don't zoom/pan the photo
        self.hits.push(HitZone {
            rect: tb,
            action: Action::Noop,
        });

        let by = tb.y + 6.0;
        let bh = 34.0;
        let mut x = tb.x + 8.0;

        // Prev / Next arrows
        self.draw_pill_btn(RectF::new(x, by, 34.0, bh), "‹", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::Prev);
        x += 38.0;
        self.draw_pill_btn(RectF::new(x, by, 34.0, bh), "›", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::Next);
        x += 44.0;

        // Zoom - / % Reset / Zoom +
        self.draw_pill_btn(RectF::new(x, by, 32.0, bh), "−", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::ZoomOut);
        x += 36.0;
        let zoom_lbl = format!("{:.0}%", self.img_zoom * 100.0);
        self.draw_button(
            RectF::new(x, by, 58.0, bh),
            &zoom_lbl,
            theme::SURFACE_DEEP,
            theme::accent_soft(),
            Some(theme::BORDER_SUBTLE),
            12.0,
            FontKind::Mono,
            Action::ResetImage,
        );
        x += 62.0;
        self.draw_pill_btn(RectF::new(x, by, 32.0, bh), "+", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::ZoomIn);
        x += 42.0;

        // Rotate / Open / Fullscreen (play button removed per user request)
        self.draw_pill_btn(RectF::new(x, by, 34.0, bh), "↻", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::RotateImage);
        x += 38.0;
        self.draw_pill_btn(RectF::new(x, by, 34.0, bh), "📁", theme::SURFACE_ELEVATED, theme::SURFACE_HOVER, Action::OpenFile);
        x += 38.0;
        self.draw_button(
            RectF::new(x, by, 34.0, bh),
            "i",
            if self.show_img_info { theme::accent_soft() } else { theme::SURFACE_ELEVATED },
            if self.show_img_info { theme::TEXT_DARK } else { theme::CREAM },
            Some(theme::BORDER_SUBTLE),
            12.0,
            FontKind::BodyBold,
            Action::ToggleImgInfo,
        );
        x += 38.0;
        self.draw_pill_btn(
            RectF::new(x, by, 34.0, bh),
            if self.fullscreen { "⤡" } else { "⛶" },
            theme::SURFACE_ELEVATED,
            theme::SURFACE_HOVER,
            Action::ToggleFullscreen,
        );
    }

    // ======================== 3) SIMPLIFIED AUDIO / SONG PLAYER ========================

    fn render_audio_player(&mut self, w: f32, h: f32) {
        let lang = self.cfg.language;
        let s = strings(lang);
        self.renderer.begin(theme::BG);

        // Minimal music header
        let hdr_h = 46.0;
        let hub_r = RectF::new(14.0, 9.0, 30.0, 28.0);
        self.draw_pill_btn(hub_r, "⊞", theme::SURFACE, theme::SURFACE_HOVER, Action::GoHub);

        self.renderer
            .draw_banana(RectF::new(hub_r.right() + 10.0, 10.0, 24.0, 24.0), 0.95);
        let q_r = RectF::new(hub_r.right() + 42.0, 9.0, 34.0, 28.0);
        self.draw_button(
            q_r,
            "≡",
            if self.show_audio_queue { theme::accent_soft() } else { theme::SURFACE },
            if self.show_audio_queue { theme::TEXT_DARK } else { theme::CREAM_MUTED },
            None,
            14.0,
            FontKind::Medium,
            Action::ToggleQueue,
        );

        // Live sleep timer countdown badge in audio header if active
        if let Some(until) = self.sleep_until {
            let rem = until.saturating_duration_since(Instant::now()).as_secs();
            let badge = RectF::new(q_r.right() + 10.0, 11.0, 74.0, 24.0);
            self.renderer.fill_rounded(badge, 12.0, theme::accent_dim());
            self.renderer.stroke_rounded(badge, 12.0, theme::accent(), 0.8);
            self.renderer.draw_text(
                &format!("⏱ {:02}:{:02}", rem / 60, rem % 60),
                badge,
                FontKind::Mono,
                theme::accent_soft(),
                TextAlign::Center,
                Language::En,
            );
        }

        let close_r = RectF::new(w - 40.0, 9.0, 28.0, 28.0);
        let min_r = RectF::new(w - 72.0, 9.0, 28.0, 28.0);
        let mini_r = RectF::new(w - 108.0, 9.0, 32.0, 28.0);
        self.draw_pill_btn(close_r, "×", theme::SURFACE, theme::DANGER, Action::WinClose);
        self.draw_pill_btn(min_r, "–", theme::SURFACE, theme::SURFACE_HOVER, Action::WinMin);
        self.draw_pill_btn(mini_r, "⧉", theme::SURFACE, theme::SURFACE_HOVER, Action::ToggleMini);
        self.draw_update_pill(mini_r.x - 8.0, 9.0);

        // Main cozy card (hero clock + title + live visualizer)
        let pad = 18.0;
        let deck_h = 152.0;
        let card_h = (h - hdr_h - deck_h - pad * 2.0 - 12.0).max(150.0);
        let card = RectF::new(pad, hdr_h + 6.0, (w - pad * 2.0).max(200.0), card_h);
        self.renderer.fill_rounded(card, 26.0, theme::SURFACE_DEEP);
        self.renderer.stroke_rounded(card, 26.0, theme::BORDER, 1.0);

        if self.show_audio_queue {
            // Queue drawer cleanly inside the hero card!
            self.render_audio_queue_drawer(card.inset(12.0), s, lang);
        } else {
            let dur = self
                .player
                .as_ref()
                .map(|p| p.duration)
                .unwrap_or(0.0);
            let cx = card.cx();
            let has_cover = self.renderer.has_cover();

        // Show album art when present; otherwise leave clean empty space (NO big timer).
        let title_y = if has_cover {
            let art_s = (card.h * 0.48).clamp(100.0, 196.0);
            let art_r = RectF::new(cx - art_s * 0.5, card.y + 18.0, art_s, art_s);
            self.renderer.draw_cover_rounded(art_r, 18.0);
            self.renderer
                .stroke_rounded(art_r, 18.0, theme::BORDER, 1.0);
            art_r.bottom() + 10.0
        } else {
            card.y + card.h * 0.40
        };

            if let Some(path) = self.current_path.as_ref() {
                let display_title = self
                    .audio_meta
                    .title
                    .clone()
                    .unwrap_or_else(|| display_name(path));
                let name_lang = if contains_arabic(&display_title) { Language::Ar } else { Language::En };
                self.renderer.draw_text(
                    &display_title,
                    RectF::new(card.x + 22.0, title_y, card.w - 44.0, 26.0),
                    FontKind::Medium,
                    theme::CREAM,
                    TextAlign::Center,
                    name_lang,
                );
                let meta = if let Some(artist) = self.audio_meta.artist.as_deref() {
                    format!("{artist}  •  {}  •  {}", file_ext_upper(path), format_time(dur))
                } else {
                    format!("{}  •  {}", file_ext_upper(path), format_time(dur))
                };
                let meta_lang = if contains_arabic(&meta) { Language::Ar } else { Language::En };
                self.renderer.draw_text(
                    &meta,
                    RectF::new(card.x + 22.0, title_y + 24.0, card.w - 44.0, 18.0),
                    FontKind::Small,
                    theme::TEXT_MUTED,
                    TextAlign::Center,
                    meta_lang,
                );
            }

            // Clickable Live Audio Visualizer (cycles Bars / Dots / Wave!)
            let vis_top = (title_y + 50.0).min(card.bottom() - 48.0);
            let vis_h = (card.bottom() - vis_top - 16.0).clamp(32.0, 96.0);
            let vis_rect = RectF::new(
                card.x + 26.0,
                vis_top,
                (card.w - 52.0).max(120.0),
                vis_h,
            );
            self.draw_visualizer(vis_rect);
            self.hits.push(HitZone {
                rect: vis_rect,
                action: Action::CycleVisualizer,
            });
        }

        // Cozy compact transport card below
        let deck = RectF::new(pad, card.bottom() + 12.0, card.w, deck_h);
        self.renderer.fill_rounded(deck, 24.0, theme::SURFACE);
        self.renderer.stroke_rounded(deck, 24.0, theme::BORDER, 1.0);

        let (raw_pos, dur, is_playing) = self
            .player
            .as_ref()
            .map(|p| (p.position, p.duration, p.is_playing))
            .unwrap_or((0.0, 0.0, false));
        let pos = if self.drag == DragMode::Seek {
            self.scrub_target.unwrap_or(raw_pos)
        } else {
            raw_pos
        };
        let prog = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        // Tick-mark seek bar across top of deck
        let seek_r = RectF::new(deck.x + 16.0, deck.y + 14.0, deck.w - 32.0, 24.0);
        self.draw_tick_seek_bar(seek_r, prog);
        // Chapter ticks (subtle cream) and user Bookmark dots (accent coral)
        if dur > 0.0 {
            let pad_x = 10.0;
            let usable = (seek_r.w - pad_x * 2.0).max(1.0);
            for (ct, _) in &self.chapters {
                if *ct > 0.5 && *ct < dur - 0.5 {
                    let cx = seek_r.x + pad_x + ((*ct / dur).clamp(0.0, 1.0) as f32) * usable;
                    self.renderer.line(
                        cx,
                        seek_r.y + 2.0,
                        cx,
                        seek_r.bottom() - 2.0,
                        theme::rgba(0xF5EBE1, 0.72),
                        1.8,
                    );
                }
            }
            if let Some(path) = self.current_path.as_deref() {
                if let Some(bms) = self.cfg.bookmarks.get(path) {
                    for &bt in bms {
                        let bx = seek_r.x + pad_x + ((bt / dur).clamp(0.0, 1.0) as f32) * usable;
                        self.renderer.fill_circle(bx, seek_r.y + 3.0, 3.2, theme::accent());
                    }
                }
            }
        }
        self.hits.push(HitZone {
            rect: seek_r,
            action: Action::SeekBar,
        });
        self.renderer.draw_text(
            &format_time(pos),
            RectF::new(seek_r.x, seek_r.bottom() + 2.0, 70.0, 18.0),
            FontKind::Mono,
            theme::accent_soft(),
            TextAlign::Leading,
            Language::En,
        );
        self.renderer.draw_text(
            &format_time(dur),
            RectF::new(seek_r.right() - 70.0, seek_r.bottom() + 2.0, 70.0, 18.0),
            FontKind::Mono,
            theme::TEXT_MUTED,
            TextAlign::Trailing,
            Language::En,
        );

        // Centered music buttons row
        let row_y = deck.y + 66.0;
        let play_s = 56.0;
        let mid_x = deck.cx() - 40.0; // leave comfortable space for rotary volume dial on right
        let play_r = RectF::new(mid_x - play_s * 0.5, row_y, play_s, play_s);
        let p_hov = play_r.contains(self.mouse_x, self.mouse_y);
        self.renderer.fill_rounded(
            play_r,
            play_s * 0.5,
            if p_hov { theme::accent_soft() } else { theme::CREAM },
        );
        if is_playing {
            self.renderer
                .draw_pause_icon(play_r.cx(), play_r.cy(), 17.0, theme::TEXT_DARK);
        } else {
            self.renderer
                .draw_play_icon(play_r.cx() + 1.5, play_r.cy(), 17.0, theme::TEXT_DARK);
        }
        self.hits.push(HitZone {
            rect: play_r,
            action: Action::PlayPause,
        });

        let sm = 38.0;
        let sm_y = row_y + (play_s - sm) * 0.5;
        let prev_r = RectF::new(play_r.x - sm - 10.0, sm_y, sm, sm);
        self.renderer
            .fill_rounded(prev_r, 14.0, if prev_r.contains(self.mouse_x, self.mouse_y) { theme::SURFACE_HOVER } else { theme::SURFACE_ELEVATED });
        self.renderer
            .draw_prev_icon(prev_r.cx(), prev_r.cy(), 14.0, theme::CREAM);
        self.hits.push(HitZone {
            rect: prev_r,
            action: Action::Prev,
        });

        let next_r = RectF::new(play_r.right() + 10.0, sm_y, sm, sm);
        self.renderer
            .fill_rounded(next_r, 14.0, if next_r.contains(self.mouse_x, self.mouse_y) { theme::SURFACE_HOVER } else { theme::SURFACE_ELEVATED });
        self.renderer
            .draw_next_icon(next_r.cx(), next_r.cy(), 14.0, theme::CREAM);
        self.hits.push(HitZone {
            rect: next_r,
            action: Action::Next,
        });

        let shuf_r = RectF::new(prev_r.x - sm - 8.0, sm_y, sm, sm);
        self.draw_button(
            shuf_r,
            "⇄",
            if self.cfg.shuffle {
                theme::accent()
            } else {
                theme::SURFACE_ELEVATED
            },
            if self.cfg.shuffle {
                theme::TEXT_DARK
            } else {
                theme::CREAM_MUTED
            },
            None,
            14.0,
            FontKind::BodyBold,
            Action::ToggleShuffle,
        );

        let rep_txt = match self.cfg.repeat {
            RepeatMode::Off => "↻",
            RepeatMode::All => "↻A",
            RepeatMode::One => "↻1",
        };
        let rep_on = self.cfg.repeat != RepeatMode::Off;
        let rep_r = RectF::new(next_r.right() + 8.0, sm_y, sm, sm);
        self.draw_button(
            rep_r,
            rep_txt,
            if rep_on {
                theme::accent()
            } else {
                theme::SURFACE_ELEVATED
            },
            if rep_on {
                theme::TEXT_DARK
            } else {
                theme::CREAM_MUTED
            },
            None,
            14.0,
            FontKind::Small,
            Action::CycleRepeat,
        );

        // Right: cozy Rotary Volume Dial + small speed chip under left
        let dial_cx = deck.right() - 48.0;
        let dial_cy = row_y + play_s * 0.5;
        let dial_rad = 18.0;
        let dial_accent = if !self.cfg.muted && self.cfg.volume > 1.005 {
            theme::DANGER
        } else {
            theme::accent()
        };
        self.renderer.draw_rotary_dial(
            dial_cx,
            dial_cy,
            dial_rad,
            if self.cfg.muted { 0.0 } else { (self.cfg.volume * 0.5).clamp(0.0, 1.0) },
            theme::SURFACE_DEEP,
            theme::BORDER,
            theme::TICK_INACTIVE,
            dial_accent,
        );
        self.hits.push(HitZone {
            rect: RectF::new(
                dial_cx - dial_rad - 14.0,
                dial_cy - dial_rad - 14.0,
                (dial_rad + 14.0) * 2.0,
                (dial_rad + 14.0) * 2.0,
            ),
            action: Action::VolumeDial,
        });

        let speed_txt = format!("{:.2}x", self.cfg.speed);
        self.draw_button(
            RectF::new(deck.x + 16.0, deck.bottom() - 28.0, 56.0, 20.0),
            &speed_txt,
            theme::SURFACE_DEEP,
            theme::accent_soft(),
            None,
            10.0,
            FontKind::Mono,
            Action::CycleSpeed,
        );
        let sp_on = self.cfg.spatial != SpatialMode::Off;
        self.draw_button(
            RectF::new(deck.x + 78.0, deck.bottom() - 28.0, 58.0, 20.0),
            self.cfg.spatial.chip_label(lang.is_rtl()),
            if sp_on { theme::accent() } else { theme::SURFACE_DEEP },
            if sp_on { theme::TEXT_DARK } else { theme::TEXT_MUTED },
            None,
            10.0,
            FontKind::Small,
            Action::CycleSpatial,
        );
        let eq_on = self.cfg.eq_preset != EqPreset::Flat;
        self.draw_button(
            RectF::new(deck.x + 142.0, deck.bottom() - 28.0, 50.0, 20.0),
            self.cfg.eq_preset.chip_label(lang.is_rtl()),
            if eq_on { theme::accent() } else { theme::SURFACE_DEEP },
            if eq_on { theme::TEXT_DARK } else { theme::TEXT_MUTED },
            None,
            10.0,
            FontKind::Small,
            Action::CycleEq,
        );
        let vol_lbl = if self.cfg.muted {
            s.muted.to_string()
        } else {
            format!("{:.0}%", self.cfg.volume * 100.0)
        };
        self.renderer.draw_text(
            &vol_lbl,
            RectF::new(deck.right() - 80.0, deck.bottom() - 28.0, 64.0, 20.0),
            FontKind::Mono,
            if !self.cfg.muted && self.cfg.volume > 1.005 { theme::DANGER } else { theme::TEXT_MUTED },
            TextAlign::Center,
            Language::En,
        );
    }

    fn commit_image_crop(&mut self, to_clipboard: bool) {
        let ar = self.cfg.language.is_rtl();
        let Some(frame) = self.current_image_frame_owned() else {
            return;
        };
        let top = if self.fullscreen { 0.0 } else { 44.0 };
        let canvas = RectF::new(0.0, top, self.renderer.width_dip, (self.renderer.height_dip - top).max(80.0));
        let bounds = canvas.inset(if self.fullscreen { 0.0 } else { 14.0 });
        let base = fit_rect(frame.width as f32, frame.height as f32, bounds);
        let sx0 = self.crop_start.0.min(self.crop_end.0);
        let sy0 = self.crop_start.1.min(self.crop_end.1);
        let sx1 = self.crop_start.0.max(self.crop_end.0);
        let sy1 = self.crop_start.1.max(self.crop_end.1);

        let px0 = (((sx0 - base.x) / base.w.max(1.0)).clamp(0.0, 1.0) * frame.width as f32).floor() as u32;
        let py0 = (((sy0 - base.y) / base.h.max(1.0)).clamp(0.0, 1.0) * frame.height as f32).floor() as u32;
        let px1 = (((sx1 - base.x) / base.w.max(1.0)).clamp(0.0, 1.0) * frame.width as f32).ceil() as u32;
        let py1 = (((sy1 - base.y) / base.h.max(1.0)).clamp(0.0, 1.0) * frame.height as f32).ceil() as u32;
        if px1 <= px0 + 4 || py1 <= py0 + 4 {
            self.crop_mode = false;
            self.crop_has_sel = false;
            return;
        }
        let cw = px1 - px0;
        let ch = py1 - py0;
        let mut cropped = vec![0u8; (cw * ch * 4) as usize];
        let src_stride = (frame.width * 4) as usize;
        let dst_stride = (cw * 4) as usize;
        for y in 0..ch as usize {
            let sy = (py0 as usize + y).min(frame.height as usize - 1);
            let s_off = sy * src_stride + (px0 as usize) * 4;
            let d_off = y * dst_stride;
            cropped[d_off..d_off + dst_stride].copy_from_slice(&frame.pixels[s_off..s_off + dst_stride]);
        }

        let copied = copy_image_to_clipboard(self.hwnd, cw, ch, &cropped);
        if to_clipboard {
            if copied {
                self.toast(if ar { "تم نسخ الجزء المقصوص" } else { "Cropped region copied" });
            }
        } else {
            let orig_path = self.current_path.as_deref().map(PathBuf::from);
            let stem = orig_path
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Vlapr");
            let dir = orig_path
                .as_ref()
                .and_then(|p| p.parent().map(|d| d.to_path_buf()))
                .filter(|d| d.is_dir())
                .unwrap_or_else(|| {
                    std::env::var("USERPROFILE")
                        .map(|u| PathBuf::from(u).join("Pictures").join("vlapr"))
                        .unwrap_or_else(|_| PathBuf::from("."))
                });
            let _ = std::fs::create_dir_all(&dir);
            let mut out_path = dir.join(format!("{stem}_crop.png"));
            let mut n = 2u32;
            while out_path.exists() && n < 1000 {
                out_path = dir.join(format!("{stem}_crop_{n}.png"));
                n += 1;
            }
            let fname = out_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("crop.png")
                .to_string();
            if save_bgra_png(&self.wic, &out_path, cw, ch, &cropped) {
                if let Some(cur) = self.current_path.clone() {
                    self.populate_image_siblings(Path::new(&cur));
                }
                self.toast(if ar {
                    format!("تم حفظ النسخة بجانب الأصل ونسخها: {fname}")
                } else {
                    format!("Saved beside original & copied: {fname}")
                });
            } else if copied {
                self.toast(if ar { "تم نسخ الجزء المقصوص" } else { "Cropped region copied" });
            }
        }
        self.crop_mode = false;
        self.crop_has_sel = false;
    }

    fn render_audio_queue_drawer(
        &mut self,
        area: RectF,
        s: &theme::Strings,
        lang: Language,
    ) {
        let items = self.cfg.playlists[self.cfg.active_playlist].items.clone();
        if items.is_empty() {
            self.renderer.draw_text(
                s.empty_playlist,
                area,
                FontKind::Body,
                theme::TEXT_MUTED,
                TextAlign::Center,
                lang,
            );
            return;
        }
        let search_r = RectF::new(area.x, area.y, area.w, 30.0);
        self.renderer.fill_rounded(search_r, 12.0, theme::SURFACE);
        self.renderer.stroke_rounded(
            search_r,
            12.0,
            if self.queue_search_focused { theme::accent() } else { theme::BORDER_SUBTLE },
            1.0,
        );
        let qtxt = if self.queue_search.is_empty() { s.search_hint } else { &self.queue_search };
        self.renderer.draw_text(
            qtxt,
            search_r.inset(8.0),
            FontKind::Small,
            if self.queue_search.is_empty() { theme::TEXT_MUTED } else { theme::CREAM },
            TextAlign::Leading,
            lang,
        );
        self.hits.push(HitZone { rect: search_r, action: Action::QueueSearchBox });

        let list_area = RectF::new(area.x, search_r.bottom() + 6.0, area.w, (area.h - 36.0).max(40.0));
        let q = self.queue_search.trim().to_lowercase();
        let filtered: Vec<(usize, String)> = items
            .into_iter()
            .enumerate()
            .filter(|(_, p)| q.is_empty() || display_name(p).to_lowercase().contains(&q))
            .collect();

        let row_h = 38.0;
        let max_scroll = ((filtered.len() as f32 * row_h) - list_area.h).max(0.0);
        self.playlist_scroll = self.playlist_scroll.clamp(0.0, max_scroll);
        self.renderer.push_clip(list_area);
        for (vis_i, (orig_idx, item)) in filtered.iter().enumerate() {
            let y = list_area.y + vis_i as f32 * row_h - self.playlist_scroll;
            if y + row_h < list_area.y || y > list_area.bottom() {
                continue;
            }
            let r = RectF::new(list_area.x, y, list_area.w, row_h - 4.0);
            let is_cur = self.current_path.as_deref() == Some(item.as_str());
            let hov = r.contains(self.mouse_x, self.mouse_y);
            self.renderer.fill_rounded(
                r,
                10.0,
                if is_cur {
                    theme::accent_dim()
                } else if hov {
                    theme::SURFACE_HOVER
                } else {
                    theme::SURFACE
                },
            );
            if is_cur {
                self.renderer
                    .stroke_rounded(r, 10.0, theme::accent(), 1.0);
            }
            let fname = display_name(item);
            let fname_lang = if contains_arabic(&fname) { Language::Ar } else { Language::En };
            self.renderer.draw_text(
                &fname,
                r.inset(12.0),
                FontKind::Small,
                if is_cur {
                    theme::accent_soft()
                } else {
                    theme::CREAM
                },
                TextAlign::Leading,
                fname_lang,
            );
            if let Some(hr) = clip_rect_to(r, list_area) {
                self.hits.push(HitZone {
                    rect: hr,
                    action: Action::PlaylistPlay(*orig_idx),
                });
            }
        }
        self.renderer.pop_clip();
    }

    // ======================== 4) CINEMA VIDEO PLAYER ========================

    fn render_video_player(&mut self, w: f32, h: f32) {
        let lang = self.cfg.language;
        let s = strings(lang);

        let is_playing = self
            .player
            .as_ref()
            .map(|p| p.loaded && p.is_playing)
            .unwrap_or(false);
        let hide_hud = is_playing
            && self.last_mouse_move.elapsed().as_secs_f32() > 2.4
            && self.drag == DragMode::None;

        self.renderer.begin(theme::rgb(0x0B0908));

        let stage = RectF::new(0.0, 0.0, w, h);
        // Keep the top header band free of ImageCanvas so empty title bar drags & maximizes cleanly
        let canvas_top = if hide_hud || self.fullscreen { 0.0 } else { 46.0 };
        self.hits.push(HitZone {
            rect: RectF::new(0.0, canvas_top, w, (h - canvas_top).max(0.0)),
            action: Action::ImageCanvas,
        });

        // Video frame edge-to-edge (or clean Vlapr logo screen once video finishes)
        if self.video_ended {
            self.renderer.fill_rounded(stage, 0.0, theme::rgb(0x0E0B09));
            let cx = w * 0.5;
            let cy = (h - 56.0) * 0.5;
            let logo_s = (h * 0.24).clamp(72.0, 128.0);
            self.renderer.draw_banana(
                RectF::new(cx - logo_s * 0.5, cy - logo_s * 0.72, logo_s, logo_s),
                0.98,
            );
            self.renderer.draw_wordmark(
                RectF::new(cx - 74.0, cy + logo_s * 0.34, 148.0, 44.0),
                0.96,
            );
        } else if let Some(p) = self.player.as_mut() {
            let (vw, vh) = p.video_dimensions();
            if let Some(tex) = p.video_texture() {
                let mut dst = match self.cfg.aspect {
                    AspectMode::Auto => fit_rect(vw as f32, vh as f32, stage),
                    AspectMode::Fill => cover_rect(vw as f32, vh as f32, stage),
                    AspectMode::Stretch => stage,
                    AspectMode::Ratio16x9 => fit_rect(16.0, 9.0, stage),
                    AspectMode::Ratio4x3 => fit_rect(4.0, 3.0, stage),
                };
                let zoomed = self.vid_zoom > 1.001;
                if zoomed {
                    let nw = dst.w * self.vid_zoom;
                    let nh = dst.h * self.vid_zoom;
                    dst = RectF::new(
                        dst.cx() - nw * 0.5 + self.vid_pan_x,
                        dst.cy() - nh * 0.5 + self.vid_pan_y,
                        nw,
                        nh,
                    );
                    self.renderer.push_clip(stage);
                }
                self.renderer.draw_video_texture_adjusted(
                    tex,
                    dst,
                    self.vid_brightness,
                    self.vid_contrast,
                    self.vid_saturation,
                );
                if zoomed {
                    self.renderer.pop_clip();
                }
            }

            // Subtitle overlay (respects live +/- sync offset)
            if let Some(track) = self.subtitle.as_ref() {
                if let Some(cue) = track.cue_at(p.position - self.sub_offset_sec) {
                    let (sub_font, line_h) = match self.cfg.subtitle_size {
                        SubtitleSize::Small => (FontKind::SubtitleSm, 24.0),
                        SubtitleSize::Medium => (FontKind::Subtitle, 30.0),
                        SubtitleSize::Large => (FontKind::SubtitleLg, 38.0),
                    };
                    let sub_w = (w - 80.0).clamp(180.0, 960.0);
                    let bottom_pad = if hide_hud { 28.0 } else { 116.0 };
                    let lines = cue.lines().count().max(1) as f32;
                    let pill_h = (lines * line_h + 18.0).min(140.0);
                    let pill = RectF::new((w - sub_w) * 0.5, h - bottom_pad - pill_h, sub_w, pill_h);
                    self.renderer.fill_rounded(pill, 12.0, theme::SUB_BG);
                    self.renderer.draw_text_ex(
                        cue,
                        pill.inset(8.0),
                        sub_font,
                        theme::CREAM,
                        TextAlign::Center,
                        if contains_arabic(cue) {
                            Language::Ar
                        } else {
                            Language::En
                        },
                        true,
                    );
                }
            }
        }

        // YouTube-style center Play/Pause ripple animation in Vlapr's espresso + accent design
        if let Some((ts, playing_now)) = self.play_anim {
            let t = (ts.elapsed().as_secs_f32() / 0.42).clamp(0.0, 1.0);
            if t < 1.0 {
                let ease = 1.0 - (1.0 - t).powi(3);
                let in_a = (t / 0.14).min(1.0);
                let out_a = (1.0 - t).powf(1.35);
                let alpha = (in_a * out_a).clamp(0.0, 1.0);
                let cx = w * 0.5;
                let cy = h * 0.5;

                let mut acc = theme::accent();
                let mut acc_soft = theme::accent_soft();
                let mut cream = theme::CREAM;

                // 1) Expanding outer accent ripple ring
                let ring_r = 34.0 + 38.0 * ease;
                acc.a = 0.58 * alpha;
                self.renderer
                    .stroke_circle(cx, cy, ring_r, acc, (2.6 * (1.0 - 0.5 * t)).max(1.0));

                // 2) Soft warm accent halo behind the disc
                let halo_r = 33.0 + 18.0 * ease;
                acc.a = 0.16 * alpha;
                self.renderer.fill_circle(cx, cy, halo_r, acc);

                // 3) Warm espresso glass disc with subtle accent rim
                let disc_r = 30.0 + 11.0 * ease;
                self.renderer
                    .fill_circle(cx, cy, disc_r, theme::rgba(0x1B1714, 0.80 * alpha));
                acc_soft.a = 0.55 * alpha;
                self.renderer.stroke_circle(cx, cy, disc_r, acc_soft, 1.5);

                // 4) Crisp Play / Pause vector icon in warm cream
                let icon_s = 13.0 + 5.5 * ease;
                cream.a = alpha;
                if playing_now {
                    self.renderer.draw_play_icon(cx, cy, icon_s, cream);
                } else {
                    self.renderer.draw_pause_icon(cx, cy, icon_s, cream);
                }
            }
        }

        // Auto-hiding translucent header
        if !hide_hud {
            let hdr = RectF::new(0.0, 0.0, w, 46.0);
            self.renderer
                .fill_rounded(hdr, 0.0, theme::rgba(0x16120F, 0.82));

            let hub_r = RectF::new(12.0, 9.0, 30.0, 28.0);
            self.draw_pill_btn(hub_r, "⊞", theme::SURFACE, theme::SURFACE_HOVER, Action::GoHub);

            if let Some(path) = self.current_path.as_ref() {
                let vname = display_name(path);
                let vlang = if contains_arabic(&vname) { Language::Ar } else { Language::En };
                self.renderer.draw_text(
                    &vname,
                    RectF::new(hub_r.right() + 12.0, 6.0, (w - 280.0).max(120.0), 34.0),
                    FontKind::Body,
                    theme::CREAM,
                    TextAlign::Leading,
                    vlang,
                );
            }
            if let Some(until) = self.sleep_until {
                let rem = until.saturating_duration_since(Instant::now()).as_secs();
                let bx = if self.fullscreen { w - 160.0 } else { w - 254.0 };
                let badge = RectF::new(bx, 11.0, 74.0, 24.0);
                self.renderer.fill_rounded(badge, 12.0, theme::accent_dim());
                self.renderer.stroke_rounded(badge, 12.0, theme::accent(), 0.8);
                self.renderer.draw_text(
                    &format!("⏱ {:02}:{:02}", rem / 60, rem % 60),
                    badge,
                    FontKind::Mono,
                    theme::accent_soft(),
                    TextAlign::Center,
                    Language::En,
                );
            }

            if !self.fullscreen {
                let close_r = RectF::new(w - 38.0, 9.0, 28.0, 28.0);
                let max_r = RectF::new(w - 70.0, 9.0, 28.0, 28.0);
                let min_r = RectF::new(w - 102.0, 9.0, 28.0, 28.0);
                let mini_r = RectF::new(w - 138.0, 9.0, 32.0, 28.0);
                let pin_r = RectF::new(w - 172.0, 9.0, 28.0, 28.0);
                self.draw_pill_btn(close_r, "×", theme::SURFACE, theme::DANGER, Action::WinClose);
                self.draw_win_max_btn(max_r);
                self.draw_pill_btn(min_r, "–", theme::SURFACE, theme::SURFACE_HOVER, Action::WinMin);
                self.draw_pill_btn(mini_r, "⧉", theme::SURFACE, theme::SURFACE_HOVER, Action::ToggleMini);
                self.draw_pin_btn(pin_r);
                self.draw_update_pill(pin_r.x - 8.0, 9.0);
            } else {
                let close_r = RectF::new(w - 38.0, 9.0, 28.0, 28.0);
                let exit_r = RectF::new(w - 72.0, 9.0, 30.0, 28.0);
                self.draw_pill_btn(close_r, "×", theme::SURFACE, theme::DANGER, Action::WinClose);
                self.draw_pill_btn(exit_r, "⤡", theme::SURFACE, theme::SURFACE_HOVER, Action::ToggleFullscreen);
            }

            // Floating translucent cinema control deck (centered moderate width by default, or full-width via Settings)
            let avail_w = (w - 44.0).max(240.0);
            let deck_w = if self.cfg.video_bar_full_width {
                avail_w
            } else {
                avail_w.min(920.0)
            };
            let deck = RectF::new((w - deck_w) * 0.5, h - 104.0, deck_w, 86.0);
            self.renderer.fill_rounded(deck, 20.0, theme::HUD_OVERLAY);
            self.renderer
                .stroke_rounded(deck, 20.0, theme::BORDER_SUBTLE, 1.0);
            // Absorb clicks/double-clicks between deck controls so they don't toggle fullscreen
            self.hits.push(HitZone {
                rect: deck,
                action: Action::Noop,
            });
            self.render_video_controls(deck.inset(12.0), s);
        }
    }

    fn render_video_controls(&mut self, area: RectF, s: &theme::Strings) {
        let (raw_pos, dur, is_playing) = self
            .player
            .as_ref()
            .map(|p| (p.position, p.duration, p.is_playing))
            .unwrap_or((0.0, 0.0, false));
        let pos = if self.drag == DragMode::Seek {
            self.scrub_target.unwrap_or(raw_pos)
        } else {
            raw_pos
        };
        let prog = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let time_w = 60.0;
        let seek_r = RectF::new(
            area.x + time_w + 8.0,
            area.y,
            (area.w - time_w * 2.0 - 16.0).max(80.0),
            22.0,
        );
        self.renderer.draw_text(
            &format_time(pos),
            RectF::new(area.x, area.y, time_w, 22.0),
            FontKind::Mono,
            theme::accent_soft(),
            TextAlign::Leading,
            Language::En,
        );
        self.renderer.draw_text(
            &format_time(dur),
            RectF::new(area.right() - time_w, area.y, time_w, 22.0),
            FontKind::Mono,
            theme::CREAM_MUTED,
            TextAlign::Trailing,
            Language::En,
        );
        self.draw_tick_seek_bar(seek_r, prog);
        // Chapter ticks (subtle cream) and user Bookmark dots (accent coral)
        if dur > 0.0 {
            let pad_x = 10.0;
            let usable = (seek_r.w - pad_x * 2.0).max(1.0);
            for (ct, _) in &self.chapters {
                if *ct > 0.5 && *ct < dur - 0.5 {
                    let cx = seek_r.x + pad_x + ((*ct / dur).clamp(0.0, 1.0) as f32) * usable;
                    self.renderer.line(
                        cx,
                        seek_r.y + 2.0,
                        cx,
                        seek_r.bottom() - 2.0,
                        theme::rgba(0xF5EBE1, 0.72),
                        1.8,
                    );
                }
            }
            if let Some(path) = self.current_path.as_deref() {
                if let Some(bms) = self.cfg.bookmarks.get(path) {
                    for &bt in bms {
                        let bx = seek_r.x + pad_x + ((bt / dur).clamp(0.0, 1.0) as f32) * usable;
                        self.renderer.fill_circle(bx, seek_r.y + 3.0, 3.2, theme::accent());
                    }
                }
            }
        }
        self.hits.push(HitZone {
            rect: seek_r,
            action: Action::SeekBar,
        });

        let row_y = seek_r.bottom() + 8.0;
        let row_h = (area.bottom() - row_y).clamp(28.0, 38.0);
        let play_r = RectF::new(area.x, row_y, 62.0, row_h);
        self.renderer.fill_rounded(
            play_r,
            12.0,
            if play_r.contains(self.mouse_x, self.mouse_y) {
                theme::accent_soft()
            } else {
                theme::CREAM
            },
        );
        if self.video_ended {
            self.renderer
                .draw_stop_icon(play_r.cx(), play_r.cy(), 13.0, theme::TEXT_DARK);
        } else if is_playing {
            self.renderer
                .draw_pause_icon(play_r.cx(), play_r.cy(), 14.0, theme::TEXT_DARK);
        } else {
            self.renderer
                .draw_play_icon(play_r.cx() + 1.5, play_r.cy(), 14.0, theme::TEXT_DARK);
        }
        self.hits.push(HitZone {
            rect: play_r,
            action: Action::PlayPause,
        });

        let mut x = play_r.right() + 8.0;
        let ib = row_h;
        let prev_r = RectF::new(x, row_y, ib, ib);
        self.renderer.fill_rounded(prev_r, 10.0, theme::SURFACE_ELEVATED);
        self.renderer.draw_prev_icon(prev_r.cx(), prev_r.cy(), 12.0, theme::CREAM);
        self.hits.push(HitZone { rect: prev_r, action: Action::Prev });
        x += ib + 6.0;

        let next_r = RectF::new(x, row_y, ib, ib);
        self.renderer.fill_rounded(next_r, 10.0, theme::SURFACE_ELEVATED);
        self.renderer.draw_next_icon(next_r.cx(), next_r.cy(), 12.0, theme::CREAM);
        self.hits.push(HitZone { rect: next_r, action: Action::Next });
        x += ib + 10.0;

        // Right: Fullscreen, Volume Dial, Mute
        let fs_r = RectF::new(area.right() - 38.0, row_y, 38.0, ib);
        self.draw_pill_btn(
            fs_r,
            if self.fullscreen { "⤡" } else { "⛶" },
            theme::SURFACE_ELEVATED,
            theme::SURFACE_HOVER,
            Action::ToggleFullscreen,
        );
        let dial_cx = fs_r.x - 36.0;
        let dial_cy = row_y + ib * 0.5;
        let dial_rad = 11.0;
        let dial_accent = if !self.cfg.muted && self.cfg.volume > 1.005 {
            theme::DANGER
        } else {
            theme::accent()
        };
        self.renderer.draw_rotary_dial(
            dial_cx,
            dial_cy,
            dial_rad,
            if self.cfg.muted { 0.0 } else { (self.cfg.volume * 0.5).clamp(0.0, 1.0) },
            theme::SURFACE_DEEP,
            theme::BORDER,
            theme::TICK_INACTIVE,
            dial_accent,
        );
        self.hits.push(HitZone {
            rect: RectF::new(
                dial_cx - dial_rad - 12.0,
                dial_cy - dial_rad - 12.0,
                (dial_rad + 12.0) * 2.0,
                (dial_rad + 12.0) * 2.0,
            ),
            action: Action::VolumeDial,
        });
        let mute_r = RectF::new(dial_cx - dial_rad - 54.0, row_y, 34.0, ib);
        self.renderer.fill_rounded(mute_r, 10.0, theme::SURFACE_ELEVATED);
        self.renderer.draw_speaker_icon(
            mute_r.cx(),
            mute_r.cy(),
            13.0,
            self.cfg.muted || self.cfg.volume <= 0.01,
            if self.cfg.muted { theme::accent() } else { theme::CREAM },
        );
        self.hits.push(HitZone { rect: mute_r, action: Action::ToggleMute });

        // Minimal numeric volume text (0%..200%) matching Audio player style (no box/border)
        let mut right_lim = mute_r.x - 10.0;
        if area.w >= 520.0 {
            let vol_r = RectF::new(mute_r.x - 52.0, row_y, 46.0, ib);
            let is_boost = !self.cfg.muted && self.cfg.volume > 1.005;
            let vol_lbl = if self.cfg.muted {
                s.muted.to_string()
            } else {
                format!("{:.0}%", self.cfg.volume * 100.0)
            };
            self.renderer.draw_text(
                &vol_lbl,
                vol_r,
                FontKind::Mono,
                if is_boost { theme::DANGER } else { theme::TEXT_MUTED },
                TextAlign::Center,
                if self.cfg.muted { self.cfg.language } else { Language::En },
            );
            right_lim = vol_r.x - 8.0;
        }

        // Video chips: Speed, Aspect, CC
        let speed_txt = format!("{:.2}x", self.cfg.speed);
        if x + 56.0 <= right_lim {
            self.draw_button(RectF::new(x, row_y + 2.0, 56.0, ib - 4.0), &speed_txt, theme::SURFACE_ELEVATED, theme::accent_soft(), None, 10.0, FontKind::Mono, Action::CycleSpeed);
            x += 62.0;
        }
        let aspect_txt = match self.cfg.aspect {
            AspectMode::Auto => s.aspect_auto,
            AspectMode::Fill => s.aspect_fill,
            AspectMode::Stretch => s.aspect_stretch,
            AspectMode::Ratio16x9 => s.aspect_16_9,
            AspectMode::Ratio4x3 => s.aspect_4_3,
        };
        if x + 68.0 <= right_lim {
            self.draw_button(RectF::new(x, row_y + 2.0, 68.0, ib - 4.0), aspect_txt, theme::SURFACE_ELEVATED, theme::CREAM_MUTED, None, 10.0, FontKind::Small, Action::CycleAspect);
        }
    }

    // ======================== MINI PLAYER ========================

    fn render_mini_audio_bar(&mut self, w: f32, h: f32) {
        let lang = self.cfg.language;
        // Top slim title + restore/close strip (draggable)
        let title_str = self
            .audio_meta
            .title
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                self.current_path
                    .as_deref()
                    .map(display_name)
                    .unwrap_or_else(|| "Vlapr".to_string())
            });
        let title_lang = if contains_arabic(&title_str) { Language::Ar } else { Language::En };
        self.renderer.draw_banana(RectF::new(10.0, 7.0, 16.0, 16.0), 0.95);
        self.renderer.draw_text(
            &title_str,
            RectF::new(30.0, 5.0, (w - 86.0).max(60.0), 20.0),
            FontKind::Small,
            theme::CREAM,
            TextAlign::Leading,
            title_lang,
        );
        self.draw_pill_btn(RectF::new(w - 52.0, 5.0, 21.0, 20.0), "⤢", theme::SURFACE, theme::SURFACE_HOVER, Action::ToggleMini);
        self.draw_pill_btn(RectF::new(w - 27.0, 5.0, 21.0, 20.0), "×", theme::SURFACE, theme::DANGER, Action::WinClose);

        // Main compact horizontal bar
        let body = RectF::new(8.0, 29.0, (w - 16.0).max(180.0), (h - 37.0).max(52.0));
        self.renderer.fill_rounded(body, 12.0, theme::SURFACE);
        self.renderer.stroke_rounded(body, 12.0, theme::BORDER, 1.0);

        let art_s = (body.h - 12.0).clamp(36.0, 52.0);
        let art_r = RectF::new(body.x + 6.0, body.cy() - art_s * 0.5, art_s, art_s);
        if self.renderer.has_cover() {
            self.renderer.draw_cover_rounded(art_r, 8.0);
            self.renderer.stroke_rounded(art_r, 8.0, theme::BORDER_SUBTLE, 0.8);
        } else {
            self.renderer.fill_rounded(art_r, 8.0, theme::SURFACE_DEEP);
            self.renderer.draw_banana(art_r.inset(8.0), 0.85);
        }

        let rx = art_r.right() + 10.0;
        let rw = (body.right() - rx - 8.0).max(90.0);

        // Slim seek bar on top
        let (pos, dur) = self.player.as_ref().map(|p| (p.position, p.duration)).unwrap_or((0.0, 0.0));
        let prog = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let seek_r = RectF::new(rx, body.y + 7.0, rw, 14.0);
        self.draw_tick_seek_bar(seek_r, prog);
        self.hits.push(HitZone { rect: seek_r, action: Action::SeekBar });

        // Compact controls row underneath: Prev, Play/Pause, Next, Mute + %
        let cy = seek_r.bottom() + 4.0;
        let ch = (body.bottom() - cy - 5.0).clamp(22.0, 28.0);
        let is_playing = self.player.as_ref().map(|p| p.is_playing).unwrap_or(false);

        let prev_r = RectF::new(rx, cy, 24.0, ch);
        self.renderer.draw_prev_icon(prev_r.cx(), prev_r.cy(), 10.0, theme::CREAM);
        self.hits.push(HitZone { rect: prev_r, action: Action::Prev });

        let play_r = RectF::new(prev_r.right() + 4.0, cy, 34.0, ch);
        self.renderer.fill_rounded(play_r, 8.0, theme::CREAM);
        if is_playing {
            self.renderer.draw_pause_icon(play_r.cx(), play_r.cy(), 10.0, theme::TEXT_DARK);
        } else {
            self.renderer.draw_play_icon(play_r.cx() + 1.0, play_r.cy(), 10.0, theme::TEXT_DARK);
        }
        self.hits.push(HitZone { rect: play_r, action: Action::PlayPause });

        let next_r = RectF::new(play_r.right() + 4.0, cy, 24.0, ch);
        self.renderer.draw_next_icon(next_r.cx(), next_r.cy(), 10.0, theme::CREAM);
        self.hits.push(HitZone { rect: next_r, action: Action::Next });

        let mute_r = RectF::new(body.right() - 32.0, cy, 24.0, ch);
        self.renderer.draw_speaker_icon(
            mute_r.cx(),
            mute_r.cy(),
            11.0,
            self.cfg.muted,
            if self.cfg.muted { theme::accent() } else { theme::CREAM },
        );
        self.hits.push(HitZone { rect: mute_r, action: Action::ToggleMute });

        let vol_lbl = if self.cfg.muted {
            strings(lang).muted.to_string()
        } else {
            format!("{:.0}%", self.cfg.volume * 100.0)
        };
        self.renderer.draw_text(
            &vol_lbl,
            RectF::new(mute_r.x - 42.0, cy, 40.0, ch),
            FontKind::Small,
            if !self.cfg.muted && self.cfg.volume > 1.005 { theme::DANGER } else { theme::TEXT_MUTED },
            TextAlign::Trailing,
            if self.cfg.muted { lang } else { Language::En },
        );
    }

    fn render_mini_stage(&mut self, stage: RectF) {
        self.renderer.fill_rounded(stage, 14.0, theme::SURFACE_DEEP);
        let clipped = self.renderer.push_rounded_clip(stage, 14.0);
        match self.current_kind {
            Some(MediaKind::Video) => {
                if self.video_ended {
                    let s_logo = (stage.h * 0.42).clamp(36.0, 68.0);
                    self.renderer.draw_banana(
                        RectF::new(stage.cx() - s_logo * 0.5, stage.cy() - s_logo * 0.5, s_logo, s_logo),
                        0.95,
                    );
                } else if let Some(p) = self.player.as_mut() {
                    let (vw, vh) = p.video_dimensions();
                    if let Some(tex) = p.video_texture() {
                        self.renderer.draw_video_texture_adjusted(
                            tex,
                            fit_rect(vw as f32, vh as f32, stage),
                            self.vid_brightness,
                            self.vid_contrast,
                            self.vid_saturation,
                        );
                    }
                }
            }
            Some(MediaKind::Image) => {
                self.renderer
                    .draw_image_transformed(stage.inset(4.0), self.img_zoom, self.img_pan_x, self.img_pan_y, self.img_rotation, self.img_flip_h, self.img_flip_v);
            }
            Some(MediaKind::Audio) => {
                if self.renderer.has_cover() {
                    let art_s = (stage.h * 0.56).clamp(56.0, 128.0);
                    let art_r = RectF::new(stage.cx() - art_s * 0.5, stage.y + 10.0, art_s, art_s);
                    self.renderer.draw_cover_rounded(art_r, 12.0);
                    self.renderer.stroke_rounded(art_r, 12.0, theme::BORDER, 1.0);
                    self.draw_visualizer(RectF::new(stage.x + 18.0, art_r.bottom() + 10.0, stage.w - 36.0, (stage.bottom() - art_r.bottom() - 18.0).max(24.0)));
                } else {
                    // Clean empty upper space when there is no album art (no big timer)
                    self.draw_visualizer(RectF::new(stage.x + 18.0, stage.y + stage.h * 0.62, stage.w - 36.0, stage.h * 0.28));
                }
            }
            None => {
                self.renderer.draw_banana(RectF::new(stage.cx() - 32.0, stage.cy() - 32.0, 64.0, 64.0), 0.9);
            }
        }
        self.renderer.pop_rounded_clip(clipped);
    }

    fn render_mini_controls(&mut self, bar: RectF) {
        self.renderer.fill_rounded(bar, 13.0, theme::SURFACE);
        self.renderer.stroke_rounded(bar, 13.0, theme::BORDER, 1.0);
        let is_playing = self.player.as_ref().map(|p| p.is_playing).unwrap_or(false);
        let play_r = RectF::new(bar.x + 5.0, bar.y + 4.0, 42.0, bar.h - 8.0);
        self.renderer.fill_rounded(play_r, 9.0, theme::CREAM);
        if self.current_kind == Some(MediaKind::Video) && self.video_ended {
            self.renderer.draw_stop_icon(play_r.cx(), play_r.cy(), 11.0, theme::TEXT_DARK);
        } else if is_playing {
            self.renderer.draw_pause_icon(play_r.cx(), play_r.cy(), 12.0, theme::TEXT_DARK);
        } else {
            self.renderer.draw_play_icon(play_r.cx() + 1.0, play_r.cy(), 12.0, theme::TEXT_DARK);
        }
        self.hits.push(HitZone { rect: play_r, action: Action::PlayPause });

        let prev_r = RectF::new(play_r.right() + 5.0, bar.y + 5.0, 26.0, bar.h - 10.0);
        self.renderer.draw_prev_icon(prev_r.cx(), prev_r.cy(), 11.0, theme::CREAM);
        self.hits.push(HitZone { rect: prev_r, action: Action::Prev });

        let next_r = RectF::new(prev_r.right() + 3.0, bar.y + 5.0, 26.0, bar.h - 10.0);
        self.renderer.draw_next_icon(next_r.cx(), next_r.cy(), 11.0, theme::CREAM);
        self.hits.push(HitZone { rect: next_r, action: Action::Next });

        let (pos, dur) = self.player.as_ref().map(|p| (p.position, p.duration)).unwrap_or((0.0, 0.0));
        let prog = if dur > 0.0 { (pos / dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let seek_r = RectF::new(next_r.right() + 8.0, bar.y + 7.0, (bar.right() - next_r.right() - 56.0).max(40.0), bar.h - 14.0);
        self.draw_tick_seek_bar(seek_r, prog);
        self.hits.push(HitZone { rect: seek_r, action: Action::SeekBar });

        let mute_r = RectF::new(bar.right() - 38.0, bar.y + 5.0, 30.0, bar.h - 10.0);
        self.renderer.draw_speaker_icon(mute_r.cx(), mute_r.cy(), 12.0, self.cfg.muted, if self.cfg.muted { theme::accent() } else { theme::CREAM });
        self.hits.push(HitZone { rect: mute_r, action: Action::ToggleMute });
    }

    // ======================== SHARED CHROME ========================

    fn render_header(&mut self, w: f32, mini: bool) {
        let h = if mini { 28.0 } else { 50.0 };
        let logo_s = if mini { 18.0 } else { 28.0 };
        self.renderer
            .draw_banana(RectF::new(12.0, (h - logo_s) * 0.5, logo_s, logo_s), 1.0);
        self.renderer.draw_wordmark(
            RectF::new(12.0 + logo_s + 6.0, (h - if mini { 13.0 } else { 21.0 }) * 0.5, if mini { 40.0 } else { 66.0 }, if mini { 13.0 } else { 21.0 }),
            1.0,
        );

        let bh = if mini { 20.0 } else { 28.0 };
        let bw = if mini { 22.0 } else { 28.0 };
        let btn_y = (h - bh) * 0.5;
        let close_r = RectF::new(w - bw - 8.0, btn_y, bw, bh);
        self.draw_pill_btn(close_r, "×", theme::SURFACE, theme::DANGER, Action::WinClose);
        if !mini {
            self.draw_win_max_btn(RectF::new(w - 72.0, btn_y, 28.0, 28.0));
            self.draw_pill_btn(RectF::new(w - 104.0, btn_y, 28.0, 28.0), "–", theme::SURFACE, theme::SURFACE_HOVER, Action::WinMin);
            self.draw_pill_btn(RectF::new(w - 142.0, btn_y, 32.0, 28.0), "⧉", theme::SURFACE, theme::SURFACE_HOVER, Action::ToggleMini);
            self.draw_update_pill(w - 150.0, btn_y);
        } else {
            self.draw_pill_btn(RectF::new(close_r.x - bw - 4.0, btn_y, bw, bh), "⤢", theme::SURFACE, theme::SURFACE_HOVER, Action::ToggleMini);
        }
    }

    fn draw_update_pill(&mut self, right_edge_x: f32, y: f32) {
        let state = self.updater.state();
        let ar = self.cfg.language == Language::Ar;
        let (label, pill_w, clickable, progress) = match &state {
            UpdateState::Idle => return,
            UpdateState::Available { version, .. } => {
                let txt = if ar {
                    format!("تحديث v{version} ↑")
                } else {
                    format!("Update v{version} ↑")
                };
                (txt, if ar { 112.0 } else { 116.0 }, true, None)
            }
            UpdateState::Downloading { percent, .. } => {
                let txt = if ar {
                    format!("تحديث {percent}%")
                } else {
                    format!("Updating {percent}%")
                };
                (txt, 108.0, false, Some(*percent))
            }
            UpdateState::ReadyToRestart { .. } => {
                let txt = if ar {
                    "أعد التشغيل للتحديث ↻".to_string()
                } else {
                    "Restart to Update ↻".to_string()
                };
                (txt, if ar { 148.0 } else { 146.0 }, true, None)
            }
        };

        if right_edge_x - pill_w < 130.0 {
            return;
        }
        let r = RectF::new(right_edge_x - pill_w, y, pill_w, 28.0);
        let hovered = clickable && r.contains(self.mouse_x, self.mouse_y);

        if let Some(pct) = progress {
            self.renderer.fill_rounded(r, 14.0, theme::accent_dim());
            let fill_w = (r.w * (pct as f32 / 100.0)).clamp(0.0, r.w);
            if fill_w > 6.0 {
                self.renderer
                    .fill_rounded(RectF::new(r.x, r.y, fill_w, r.h), 14.0, theme::accent());
            }
            self.renderer.stroke_rounded(r, 14.0, theme::accent(), 1.0);
            self.renderer.draw_text(
                &label,
                r,
                FontKind::Small,
                theme::CREAM,
                TextAlign::Center,
                self.cfg.language,
            );
        } else {
            let bg = if hovered {
                theme::accent_soft()
            } else {
                theme::accent()
            };
            self.renderer.fill_rounded(r, 14.0, bg);
            self.renderer.draw_text(
                &label,
                r,
                FontKind::Small,
                theme::TEXT_DARK,
                TextAlign::Center,
                self.cfg.language,
            );
            self.hits.push(HitZone {
                rect: r,
                action: Action::AppUpdate,
            });
        }
    }

    fn draw_pin_btn(&mut self, r: RectF) {
        let hovered = r.contains(self.mouse_x, self.mouse_y);
        let bg = if self.pinned {
            theme::accent()
        } else if hovered {
            theme::SURFACE_HOVER
        } else {
            theme::SURFACE
        };
        let fg = if self.pinned {
            theme::TEXT_DARK
        } else if hovered {
            theme::CREAM
        } else {
            theme::CREAM_MUTED
        };
        self.renderer.fill_rounded(r, (r.h * 0.5).min(14.0), bg);
        self.renderer.draw_pin_icon(r.cx(), r.cy(), 15.0, self.pinned, fg);
        self.hits.push(HitZone {
            rect: r,
            action: Action::TogglePin,
        });
    }

    fn draw_win_max_btn(&mut self, r: RectF) {
        let hovered = r.contains(self.mouse_x, self.mouse_y);
        let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
        self.renderer.fill_rounded(
            r,
            (r.h * 0.5).min(14.0),
            if hovered { theme::SURFACE_HOVER } else { theme::SURFACE },
        );
        let col = if hovered { theme::CREAM } else { theme::CREAM_MUTED };
        let cx = r.cx();
        let cy = r.cy();
        if zoomed {
            // Classic Windows Restore icon: front square + peeking back top/right corner
            let s = 7.6;
            let fx = cx - s * 0.5 - 1.2;
            let fy = cy - s * 0.5 + 1.2;
            self.renderer
                .stroke_rounded(RectF::new(fx, fy, s, s), 1.4, col, 1.35);
            let bx = fx + 2.4;
            let by = fy - 2.4;
            self.renderer.line(bx, by, bx + s, by, col, 1.35);
            self.renderer.line(bx + s, by, bx + s, by + s, col, 1.35);
            self.renderer.line(bx, by, bx, by + 2.2, col, 1.35);
            self.renderer.line(bx + s - 2.2, by + s, bx + s, by + s, col, 1.35);
        } else {
            // Clean Maximize single square
            let s = 9.2;
            self.renderer.stroke_rounded(
                RectF::new(cx - s * 0.5, cy - s * 0.5, s, s),
                1.6,
                col,
                1.4,
            );
        }
        self.hits.push(HitZone {
            rect: r,
            action: Action::WinMax,
        });
    }

    fn draw_pill_btn(
        &mut self,
        r: RectF,
        glyph: &str,
        bg: D2D1_COLOR_F,
        hover_bg: D2D1_COLOR_F,
        action: Action,
    ) {
        let hovered = r.contains(self.mouse_x, self.mouse_y);
        self.renderer
            .fill_rounded(r, (r.h * 0.5).min(14.0), if hovered { hover_bg } else { bg });
        self.renderer.draw_text(
            glyph,
            r,
            FontKind::Medium,
            if hovered { theme::CREAM } else { theme::CREAM_MUTED },
            TextAlign::Center,
            Language::En,
        );
        self.hits.push(HitZone { rect: r, action });
    }

    fn draw_button(
        &mut self,
        r: RectF,
        label: &str,
        bg: D2D1_COLOR_F,
        fg: D2D1_COLOR_F,
        border: Option<D2D1_COLOR_F>,
        radius: f32,
        font: FontKind,
        action: Action,
    ) {
        let hovered = r.contains(self.mouse_x, self.mouse_y);
        let fill = if hovered {
            D2D1_COLOR_F {
                r: (bg.r + 0.06).min(1.0),
                g: (bg.g + 0.06).min(1.0),
                b: (bg.b + 0.06).min(1.0),
                a: bg.a,
            }
        } else {
            bg
        };
        self.renderer.fill_rounded(r, radius, fill);
        if let Some(bc) = border {
            self.renderer.stroke_rounded(r, radius, bc, 1.0);
        }
        self.renderer
            .draw_text(label, r.inset(2.0), font, fg, TextAlign::Center, self.cfg.language);
        self.hits.push(HitZone { rect: r, action });
    }

    fn draw_visualizer(&self, rect: RectF) {
        let count = BAND_COUNT;
        let gap = (rect.w / count as f32) * 0.28;
        let bw = ((rect.w - gap * (count as f32 - 1.0)) / count as f32).max(4.0);
        match self.cfg.visualizer {
            VisualizerMode::Bars => {
                for i in 0..count {
                    let v = self.bars[i].clamp(0.05, 1.0);
                    let bh = (v * rect.h).max(6.0);
                    let x = rect.x + i as f32 * (bw + gap);
                    let y = rect.bottom() - bh;
                    let col = if v > 0.62 {
                        theme::accent()
                    } else if i % 4 == 0 {
                        theme::accent_soft()
                    } else {
                        theme::CREAM
                    };
                    self.renderer.fill_rounded(RectF::new(x, y, bw, bh), bw * 0.28, col);
                }
            }
            VisualizerMode::Dots => {
                let rows = 9usize;
                let dot_s = (rect.h / rows as f32 * 0.68).min(bw * 0.85).max(3.5);
                let row_step = rect.h / rows as f32;
                for i in 0..count {
                    let v = self.bars[i].clamp(0.05, 1.0);
                    let active_rows = (v * rows as f32).ceil() as usize;
                    let cx = rect.x + i as f32 * (bw + gap) + bw * 0.5;
                    for r in 0..rows {
                        let cy = rect.bottom() - (r as f32 + 0.5) * row_step;
                        let col = if r < active_rows {
                            if r >= rows - 2 {
                                theme::accent()
                            } else if r >= rows - 4 {
                                theme::accent_soft()
                            } else {
                                theme::CREAM
                            }
                        } else {
                            theme::rgba(0x4D423A, 0.35)
                        };
                        self.renderer.fill_circle(cx, cy, dot_s * 0.48, col);
                    }
                }
            }
            VisualizerMode::Off => {}
            VisualizerMode::Wave => {
                let mid_y = rect.cy();
                for i in 0..count {
                    let v = self.bars[i].clamp(0.04, 1.0);
                    let half = (v * rect.h * 0.48).max(3.0);
                    let x = rect.x + i as f32 * (bw + gap) + bw * 0.5;
                    let col = if v > 0.55 {
                        theme::accent()
                    } else {
                        theme::accent_soft()
                    };
                    self.renderer
                        .line(x, mid_y - half, x, mid_y + half, col, (bw * 0.55).clamp(2.5, 8.0));
                }
            }
        }
    }

    fn draw_tick_seek_bar(&self, rect: RectF, progress: f32) {
        self.renderer.fill_rounded(rect, 9.0, theme::SURFACE_DEEP);
        let pad_x = 10.0;
        let usable = (rect.w - pad_x * 2.0).max(20.0);
        let ticks = (usable / 7.5).floor().clamp(16.0, 88.0) as usize;
        for i in 0..ticks {
            let t = i as f32 / (ticks - 1).max(1) as f32;
            let x = rect.x + pad_x + t * usable;
            let passed = t <= progress + 0.001;
            let major = i % 5 == 0;
            let th = if major { rect.h * 0.54 } else { rect.h * 0.34 };
            let col = if passed {
                if (t - progress).abs() < 0.025 {
                    theme::CREAM
                } else {
                    theme::accent()
                }
            } else {
                theme::TICK_INACTIVE
            };
            self.renderer
                .line(x, rect.cy() - th * 0.5, x, rect.cy() + th * 0.5, col, if major { 2.0 } else { 1.3 });
        }
        let px = rect.x + pad_x + progress.clamp(0.0, 1.0) * usable;
        // Draw subtle A-B repeat loop markers on the seek bar when active
        if let Some(dur) = self.player.as_ref().map(|p| p.duration).filter(|&d| d > 0.0) {
            if let Some(a) = self.ab_start {
                let ax = rect.x + pad_x + ((a / dur).clamp(0.0, 1.0) as f32) * usable;
                self.renderer.fill_rounded(RectF::new(ax - 1.5, rect.y + 1.0, 3.0, rect.h - 2.0), 1.5, theme::accent());
                if let Some(b) = self.ab_end {
                    let bx = rect.x + pad_x + ((b / dur).clamp(0.0, 1.0) as f32) * usable;
                    if bx > ax {
                        self.renderer.fill_rounded(
                            RectF::new(ax, rect.y + 2.0, bx - ax, rect.h - 4.0),
                            4.0,
                            theme::rgba(0xE86E42, 0.24),
                        );
                    }
                    self.renderer.fill_rounded(RectF::new(bx - 1.5, rect.y + 1.0, 3.0, rect.h - 2.0), 1.5, theme::accent());
                }
            }
        }
        self.renderer
            .fill_rounded(RectF::new(px - 2.5, rect.y + 2.0, 5.0, rect.h - 4.0), 2.5, theme::accent_soft());
    }

    // ======================== MERGED FILES & PLAYLISTS / STATS TABS ========================

    fn render_browse_tab(&mut self, area: RectF) {
        let lang = self.cfg.language;
        let s = strings(lang);
        let pl_count = self.cfg.playlists[self.cfg.active_playlist].items.len();

        // Single clean top toolbar: [All] [Video] [Audio] [Images] | [Playlists (N)]   [Search] [Play All] [+ Folder]
        let top = RectF::new(area.x, area.y, area.w, 54.0);
        self.renderer.fill_rounded(top, 18.0, theme::SURFACE);
        self.renderer.stroke_rounded(top, 18.0, theme::BORDER, 1.0);

        let mut fx = top.x + 12.0;
        for (label, f) in [
            (s.filter_all, BrowseFilter::All),
            (s.filter_video, BrowseFilter::Video),
            (s.filter_audio, BrowseFilter::Audio),
            (s.filter_image, BrowseFilter::Image),
        ] {
            let active = self.lib_filter == f;
            let bw = 62.0;
            self.draw_button(
                RectF::new(fx, top.y + 10.0, bw, 34.0),
                label,
                if active { theme::accent_soft() } else { theme::SURFACE_DEEP },
                if active { theme::TEXT_DARK } else { theme::CREAM_MUTED },
                Some(if active { theme::accent_soft() } else { theme::BORDER_SUBTLE }),
                17.0,
                FontKind::Small,
                Action::LibFilter(f),
            );
            fx += bw + 6.0;
        }

        // Subtle divider before Playlists pill
        self.renderer
            .line(fx + 2.0, top.y + 14.0, fx + 2.0, top.bottom() - 14.0, theme::BORDER, 1.0);
        fx += 10.0;

        let pl_active = self.lib_filter == BrowseFilter::Playlists;
        let pl_label = if pl_count > 0 {
            format!("{} ({pl_count})", s.filter_playlist)
        } else {
            s.filter_playlist.to_string()
        };
        let pl_w = if pl_count > 0 { 98.0 } else { 78.0 };
        self.draw_button(
            RectF::new(fx, top.y + 10.0, pl_w, 34.0),
            &pl_label,
            if pl_active { theme::accent() } else { theme::SURFACE_DEEP },
            if pl_active { theme::TEXT_DARK } else { theme::accent_soft() },
            Some(if pl_active { theme::accent() } else { theme::BORDER }),
            17.0,
            FontKind::Small,
            Action::LibFilter(BrowseFilter::Playlists),
        );
        fx += pl_w + 10.0;

        if pl_active {
            // Right quick actions for active playlist
            let mut rx = top.right() - 12.0;
            for (label, act, bg, fg) in [
                (s.clear_list, Action::PlaylistClear, theme::SURFACE_ELEVATED, theme::CREAM_MUTED),
                (s.add_folder, Action::PlaylistAddFolder, theme::SURFACE_ELEVATED, theme::CREAM),
                (s.add_files, Action::PlaylistAddFiles, theme::CREAM, theme::TEXT_DARK),
            ] {
                let bw = 96.0;
                rx -= bw;
                self.draw_button(RectF::new(rx, top.y + 10.0, bw, 34.0), label, bg, fg, Some(theme::BORDER_SUBTLE), 17.0, FontKind::Small, act);
                rx -= 8.0;
            }

            // Compact playlist switcher row + inline rename & delete buttons
            let pills_y = top.bottom() + 10.0;
            let mut px = area.x;
            let count = self.cfg.playlists.len();
            for i in 0..count {
                let active = i == self.cfg.active_playlist;
                let is_renaming = active && self.renaming_playlist;
                let name = if is_renaming {
                    format!("{}|", self.rename_buf)
                } else {
                    self.cfg.playlists[i].name.clone()
                };
                let pw = if is_renaming { 136.0 } else { 96.0 };
                self.draw_button(
                    RectF::new(px, pills_y, pw, 32.0),
                    &name,
                    if is_renaming {
                        theme::SURFACE_DEEP
                    } else if active {
                        theme::accent()
                    } else {
                        theme::SURFACE
                    },
                    if is_renaming {
                        theme::CREAM
                    } else if active {
                        theme::TEXT_DARK
                    } else {
                        theme::CREAM_MUTED
                    },
                    Some(if active { theme::accent() } else { theme::BORDER_SUBTLE }),
                    16.0,
                    FontKind::Small,
                    Action::SelectPlaylist(i),
                );
                px += pw + 8.0;
            }
            if count < 8 && px + 78.0 <= area.right() - 80.0 {
                self.draw_button(RectF::new(px, pills_y, 78.0, 32.0), s.new_list, theme::SURFACE_ELEVATED, theme::CREAM_MUTED, Some(theme::BORDER_SUBTLE), 16.0, FontKind::Small, Action::NewPlaylist);
            }
            // Right-aligned M3U Import/Export + Rename (✎ / ✓) and Delete (−) buttons
            let mut act_x = area.right();
            if count > 1 {
                act_x -= 34.0;
                self.draw_pill_btn(
                    RectF::new(act_x, pills_y, 34.0, 32.0),
                    "−",
                    theme::SURFACE_ELEVATED,
                    theme::DANGER,
                    Action::DeleteActivePlaylist,
                );
                act_x -= 8.0;
            }
            act_x -= 34.0;
            self.draw_button(
                RectF::new(act_x, pills_y, 34.0, 32.0),
                if self.renaming_playlist { "✓" } else { "✎" },
                if self.renaming_playlist { theme::accent_soft() } else { theme::SURFACE_ELEVATED },
                if self.renaming_playlist { theme::TEXT_DARK } else { theme::CREAM_MUTED },
                Some(theme::BORDER_SUBTLE),
                16.0,
                FontKind::Small,
                Action::RenamePlaylistStart,
            );
            act_x -= 64.0;
            self.draw_button(
                RectF::new(act_x, pills_y, 56.0, 32.0),
                "M3U ↓",
                theme::SURFACE_ELEVATED,
                theme::CREAM_MUTED,
                Some(theme::BORDER_SUBTLE),
                16.0,
                FontKind::Mono,
                Action::ExportM3u,
            );
            act_x -= 64.0;
            self.draw_button(
                RectF::new(act_x, pills_y, 56.0, 32.0),
                "M3U ↑",
                theme::SURFACE_ELEVATED,
                theme::CREAM_MUTED,
                Some(theme::BORDER_SUBTLE),
                16.0,
                FontKind::Mono,
                Action::ImportM3u,
            );

            // Reorderable queue list
            let list_card = RectF::new(area.x, pills_y + 42.0, area.w, (area.bottom() - pills_y - 42.0).max(80.0));
            self.renderer.fill_rounded(list_card, 20.0, theme::SURFACE);
            self.renderer.stroke_rounded(list_card, 20.0, theme::BORDER, 1.0);

            let items = self.cfg.playlists[self.cfg.active_playlist].items.clone();
            if items.is_empty() {
                self.renderer.draw_text(s.empty_playlist, list_card.inset(20.0), FontKind::Medium, theme::TEXT_MUTED, TextAlign::Center, lang);
                return;
            }

            let row_h = 46.0;
            let max_scroll = ((items.len() as f32 * row_h) - (list_card.h - 20.0)).max(0.0);
            self.playlist_scroll = self.playlist_scroll.clamp(0.0, max_scroll);
            let inner = list_card.inset(10.0);
            self.renderer.push_clip(inner);
            for (idx, item) in items.iter().enumerate() {
                let y = inner.y + idx as f32 * row_h - self.playlist_scroll;
                if y + row_h < inner.y || y > inner.bottom() {
                    continue;
                }
                let row = RectF::new(inner.x, y, inner.w, row_h - 4.0);
                let is_cur = self.current_path.as_deref() == Some(item.as_str());
                let hovered = row.contains(self.mouse_x, self.mouse_y);
                let bg = if is_cur {
                    theme::accent_dim()
                } else if hovered {
                    theme::SURFACE_HOVER
                } else {
                    theme::SURFACE_DEEP
                };
                self.renderer.fill_rounded(row, 12.0, bg);
                if is_cur {
                    self.renderer.stroke_rounded(row, 12.0, theme::accent(), 1.0);
                }
                let badge_col = match classify_path(Path::new(item)) {
                    Some(MediaKind::Video) => theme::accent(),
                    Some(MediaKind::Audio) => theme::accent_soft(),
                    _ => theme::CREAM_MUTED,
                };
                let grip = RectF::new(row.x + 6.0, row.y + 7.0, 20.0, 28.0);
                self.renderer.draw_text("⋮⋮", grip, FontKind::Small, theme::TEXT_MUTED, TextAlign::Center, Language::En);
                if let Some(gr) = clip_rect_to(grip, inner) {
                    self.hits.push(HitZone {
                        rect: gr,
                        action: Action::PlaylistDragHandle(idx),
                    });
                }
                let badge = RectF::new(grip.right() + 4.0, row.y + 9.0, 50.0, 24.0);
                self.renderer.fill_rounded(badge, 8.0, theme::SURFACE);
                self.renderer.draw_text(&file_ext_upper(item), badge, FontKind::Mono, badge_col, TextAlign::Center, Language::En);
                let text_r = RectF::new(badge.right() + 12.0, row.y, (row.w - 220.0).max(80.0), row.h);
                let fname = display_name(item);
                let fname_lang = if contains_arabic(&fname) { Language::Ar } else { Language::En };
                self.renderer.draw_text(
                    &fname,
                    text_r,
                    FontKind::Body,
                    if is_cur { theme::accent_soft() } else { theme::CREAM },
                    TextAlign::Leading,
                    fname_lang,
                );
                if let Some(hr) = clip_rect_to(
                    RectF::new(badge.x, row.y, (row.w - 140.0).max(80.0), row.h),
                    inner,
                ) {
                    self.hits.push(HitZone {
                        rect: hr,
                        action: Action::PlaylistPlay(idx),
                    });
                }
                let btn_in_view = row.y + 7.0 >= inner.y && row.y + 35.0 <= inner.bottom();
                if btn_in_view {
                    self.draw_pill_btn(RectF::new(row.right() - 100.0, row.y + 7.0, 28.0, 28.0), "↑", theme::SURFACE, theme::SURFACE_HOVER, Action::PlaylistMoveUp(idx));
                    self.draw_pill_btn(RectF::new(row.right() - 68.0, row.y + 7.0, 28.0, 28.0), "↓", theme::SURFACE, theme::SURFACE_HOVER, Action::PlaylistMoveDown(idx));
                    self.draw_pill_btn(RectF::new(row.right() - 36.0, row.y + 7.0, 28.0, 28.0), "×", theme::SURFACE, theme::DANGER, Action::PlaylistRemove(idx));
                }
            }
            self.renderer.pop_clip();
            return;
        }

        // Right controls for Library view
        let add_r = RectF::new(top.right() - 114.0, top.y + 10.0, 102.0, 34.0);
        let play_all_r = RectF::new(add_r.x - 88.0, top.y + 10.0, 80.0, 34.0);
        let sort_r = RectF::new(play_all_r.x - 76.0, top.y + 10.0, 68.0, 34.0);
        let sort_lbl = match (self.lib_sort, lang.is_rtl()) {
            (LibSort::Name, true) => "الاسم",
            (LibSort::Newest, true) => "الأحدث",
            (LibSort::Size, true) => "الحجم",
            (LibSort::Name, false) => "Name",
            (LibSort::Newest, false) => "Newest",
            (LibSort::Size, false) => "Size",
        };
        self.draw_button(sort_r, sort_lbl, theme::SURFACE_ELEVATED, theme::accent_soft(), Some(theme::BORDER_SUBTLE), 17.0, FontKind::Small, Action::CycleLibSort);
        self.draw_button(play_all_r, s.play_all, theme::accent(), theme::TEXT_DARK, None, 17.0, FontKind::Small, Action::LibPlayAll);
        self.draw_button(add_r, s.add_folder, theme::CREAM, theme::TEXT_DARK, None, 17.0, FontKind::Small, Action::LibAddFolder);

        let search_w = (sort_r.x - fx - 10.0).max(90.0);
        if sort_r.x - fx > 96.0 {
            let search_r = RectF::new(fx, top.y + 10.0, search_w.min(280.0), 34.0);
            self.renderer.fill_rounded(search_r, 17.0, theme::SURFACE_DEEP);
            self.renderer.stroke_rounded(
                search_r,
                17.0,
                if self.lib_search_focused { theme::accent() } else { theme::BORDER_SUBTLE },
                1.2,
            );
            let stxt = if self.lib_search.is_empty() { s.search_hint } else { &self.lib_search };
            self.renderer.draw_text(
                stxt,
                search_r.inset(12.0),
                FontKind::Small,
                if self.lib_search.is_empty() { theme::TEXT_MUTED } else { theme::CREAM },
                TextAlign::Leading,
                lang,
            );
            self.hits.push(HitZone { rect: search_r, action: Action::LibSearchBox });
        }

        // Folder chips strip
        let fold_y = top.bottom() + 10.0;
        let mut chx = area.x;
        let folders = self.cfg.library_folders.clone();
        for (i, folder) in folders.iter().enumerate() {
            let short = Path::new(folder)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| folder.clone());
            let cw = (short.chars().count() as f32 * 8.0 + 42.0).clamp(76.0, 180.0);
            if chx + cw > area.right() - 80.0 {
                break;
            }
            let chip = RectF::new(chx, fold_y, cw, 28.0);
            self.renderer.fill_rounded(chip, 14.0, theme::SURFACE);
            self.renderer.stroke_rounded(chip, 14.0, theme::BORDER_SUBTLE, 1.0);
            self.renderer.draw_text(&short, RectF::new(chip.x + 10.0, chip.y, chip.w - 30.0, chip.h), FontKind::Small, theme::CREAM_MUTED, TextAlign::Leading, lang);
            let rm = RectF::new(chip.right() - 22.0, chip.y + 4.0, 20.0, 20.0);
            self.renderer.draw_text("×", rm, FontKind::Small, theme::TEXT_MUTED, TextAlign::Center, Language::En);
            self.hits.push(HitZone { rect: rm, action: Action::LibRemoveFolder(i) });
            chx += cw + 8.0;
        }

        let items = self.filtered_library();
        let cnt_lbl = format!("{} {}", items.len(), s.items_label);
        self.renderer.draw_text(&cnt_lbl, RectF::new(area.right() - 90.0, fold_y, 88.0, 28.0), FontKind::Small, theme::TEXT_MUTED, TextAlign::Trailing, lang);

        let grid_card = RectF::new(area.x, fold_y + 38.0, area.w, (area.bottom() - fold_y - 38.0).max(80.0));
        self.renderer.fill_rounded(grid_card, 20.0, theme::SURFACE);
        self.renderer.stroke_rounded(grid_card, 20.0, theme::BORDER, 1.0);

        if items.is_empty() {
            self.renderer.draw_text(s.empty_library, grid_card.inset(20.0), FontKind::Medium, theme::TEXT_MUTED, TextAlign::Center, lang);
            return;
        }

        let inner = grid_card.inset(12.0);
        let cols = ((inner.w / 220.0).floor() as usize).clamp(2, 6);
        let cgap = 10.0;
        let card_w = (inner.w - cgap * (cols as f32 - 1.0)) / cols as f32;
        let card_h = 74.0;
        let rows = (items.len() + cols - 1) / cols;
        let max_scroll = ((rows as f32 * (card_h + cgap)) - inner.h).max(0.0);
        self.lib_scroll = self.lib_scroll.clamp(0.0, max_scroll);

        self.renderer.push_clip(inner);
        for (idx, item) in items.iter().enumerate() {
            let col = idx % cols;
            let row = idx / cols;
            let x = inner.x + col as f32 * (card_w + cgap);
            let y = inner.y + row as f32 * (card_h + cgap) - self.lib_scroll;
            if y + card_h < inner.y || y > inner.bottom() {
                continue;
            }
            let r = RectF::new(x, y, card_w, card_h);
            let hov = r.contains(self.mouse_x, self.mouse_y);
            self.renderer.fill_rounded(r, 14.0, if hov { theme::SURFACE_HOVER } else { theme::SURFACE_DEEP });
            self.renderer.stroke_rounded(r, 14.0, if hov { theme::accent() } else { theme::BORDER_SUBTLE }, 1.0);
            let (kind_lbl, accent) = match classify_path(Path::new(item)) {
                Some(MediaKind::Video) => (s.video_kind, theme::accent()),
                Some(MediaKind::Audio) => (s.audio_kind, theme::accent_soft()),
                _ => (s.image_kind, theme::CREAM),
            };
            let tag = RectF::new(r.x + 10.0, r.y + 10.0, 48.0, 20.0);
            self.renderer.fill_rounded(tag, 6.0, theme::SURFACE);
            self.renderer.draw_text(&file_ext_upper(item), tag, FontKind::Mono, accent, TextAlign::Center, Language::En);
            self.renderer.draw_text(kind_lbl, RectF::new(tag.right() + 8.0, r.y + 10.0, (r.w - 104.0).max(40.0), 20.0), FontKind::Small, theme::TEXT_MUTED, TextAlign::Leading, lang);
            let fname = display_name(item);
            let fname_lang = if contains_arabic(&fname) { Language::Ar } else { Language::En };
            self.renderer.draw_text(&fname, RectF::new(r.x + 10.0, r.y + 34.0, r.w - 20.0, 30.0), FontKind::Body, theme::CREAM, TextAlign::Leading, fname_lang);
            if let Some(hr) = clip_rect_to(r, inner) {
                self.hits.push(HitZone { rect: hr, action: Action::LibOpenItem(idx) });
            }
            // Quick '+' pill on corner to add directly to active playlist
            let plus_r = RectF::new(r.right() - 30.0, r.y + 8.0, 22.0, 22.0);
            if plus_r.y >= inner.y && plus_r.bottom() <= inner.bottom() {
                self.draw_pill_btn(plus_r, "+", theme::SURFACE, theme::accent(), Action::LibAddToPlaylist(idx));
            }
        }
        self.renderer.pop_clip();
    }

    fn render_stats_tab(&mut self, area: RectF) {
        let lang = self.cfg.language;
        let s = strings(lang);
        let (year, month, day) = today_parts();
        let today = today_key();
        let month_prefix = format!("{year:04}-{month:02}-");
        let gap = 12.0;

        // Gather accurate per-media-type stats (Video / Audio / Images)
        let live_min = self.playback_accum_sec / 60.0;
        let vid_today = self.cfg.daily_video_minutes.get(&today).copied().unwrap_or(0.0)
            + if self.current_kind == Some(MediaKind::Video) { live_min } else { 0.0 };
        let aud_today = self.cfg.daily_audio_minutes.get(&today).copied().unwrap_or(0.0)
            + if self.current_kind == Some(MediaKind::Audio) { live_min } else { 0.0 };
        let img_today = self.cfg.daily_image_views.get(&today).copied().unwrap_or(0);

        let vid_month: f64 = self.cfg.daily_video_minutes.iter()
            .filter(|(k, _)| k.starts_with(&month_prefix)).map(|(_, v)| *v).sum::<f64>()
            + if self.current_kind == Some(MediaKind::Video) { live_min } else { 0.0 };
        let aud_month: f64 = self.cfg.daily_audio_minutes.iter()
            .filter(|(k, _)| k.starts_with(&month_prefix)).map(|(_, v)| *v).sum::<f64>()
            + if self.current_kind == Some(MediaKind::Audio) { live_min } else { 0.0 };
        let vid_plays: u32 = self.cfg.daily_video_plays.iter()
            .filter(|(k, _)| k.starts_with(&month_prefix)).map(|(_, v)| *v).sum();
        let aud_plays: u32 = self.cfg.daily_audio_plays.iter()
            .filter(|(k, _)| k.starts_with(&month_prefix)).map(|(_, v)| *v).sum();
        let img_month: u32 = self.cfg.daily_image_views.iter()
            .filter(|(k, _)| k.starts_with(&month_prefix)).map(|(_, v)| *v).sum();

        let _ = day;
        let fmt_dur = |m: f64| -> String {
            if m >= 60.0 {
                format!("{:.1} {}", m / 60.0, s.hours_short)
            } else {
                format!("{:.1} {}", m, s.minutes_short)
            }
        };

        // 1) Top Row — 3 crisp per-type Stat Cards
        let stat_h = 92.0;
        let col_w = (area.w - gap * 2.0) / 3.0;
        let col_x = |logical_idx: usize| -> f32 {
            let visual_idx = if lang.is_rtl() { 2 - logical_idx } else { logical_idx };
            area.x + visual_idx as f32 * (col_w + gap)
        };

        let stat_cards: [(usize, &str, String, String, D2D1_COLOR_F); 3] = [
            (
                0,
                s.filter_video,
                fmt_dur(vid_today),
                format!("{}: {}  •  {}: {}", s.stat_month, fmt_dur(vid_month), s.stat_videos, vid_plays),
                theme::accent(),
            ),
            (
                1,
                s.filter_audio,
                fmt_dur(aud_today),
                format!("{}: {}  •  {}: {}", s.stat_month, fmt_dur(aud_month), s.stat_tracks, aud_plays),
                theme::accent_soft(),
            ),
            (
                2,
                s.filter_image,
                format!("{} {}", img_today, s.stat_photos),
                format!("{}: {} {}", s.stat_month, img_month, s.stat_photos),
                theme::CREAM,
            ),
        ];

        let mut hovered_kbd: Option<(usize, RectF)> = None;
        for (idx, title, big, sub, accent) in stat_cards {
            let cr = RectF::new(col_x(idx), area.y, col_w, stat_h);
            self.renderer.fill_rounded(cr, 18.0, theme::SURFACE);
            self.renderer.stroke_rounded(cr, 18.0, theme::BORDER, 1.0);
            // Subtle accent dot at the inner leading edge
            let dot_x = if lang.is_rtl() { cr.right() - 22.0 } else { cr.x + 22.0 };
            self.renderer.fill_circle(dot_x, cr.y + 22.0, 4.5, accent);

            // Small circular keyboard shortcuts icon at the trailing top corner of each card
            let kbd_s = 26.0;
            let kbd_r = if lang.is_rtl() {
                RectF::new(cr.x + 12.0, cr.y + 10.0, kbd_s, kbd_s)
            } else {
                RectF::new(cr.right() - 12.0 - kbd_s, cr.y + 10.0, kbd_s, kbd_s)
            };
            let kbd_hov = kbd_r.contains(self.mouse_x, self.mouse_y);
            self.renderer.fill_circle(
                kbd_r.cx(),
                kbd_r.cy(),
                kbd_s * 0.5,
                if kbd_hov { theme::accent() } else { theme::SURFACE_ELEVATED },
            );
            self.renderer.stroke_rounded(
                kbd_r,
                kbd_s * 0.5,
                if kbd_hov { theme::accent_soft() } else { theme::BORDER },
                1.0,
            );
            let kcol = if kbd_hov { theme::TEXT_DARK } else { theme::CREAM_MUTED };
            // Crisp vector keyboard icon (rounded body + 2 key rows + spacebar)
            let kb_w = 13.0;
            let kb_h = 8.6;
            let kbx = kbd_r.cx() - kb_w * 0.5;
            let kby = kbd_r.cy() - kb_h * 0.5;
            self.renderer
                .stroke_rounded(RectF::new(kbx, kby, kb_w, kb_h), 1.8, kcol, 1.15);
            for ki in 0..4 {
                let dx = kbx + 2.5 + ki as f32 * 2.6;
                self.renderer.fill_circle(dx, kby + 2.8, 0.75, kcol);
            }
            self.renderer
                .line(kbx + 3.2, kby + 5.8, kbx + kb_w - 3.2, kby + 5.8, kcol, 1.2);
            if kbd_hov {
                hovered_kbd = Some((idx, kbd_r));
            }

            let title_r = if lang.is_rtl() {
                RectF::new(kbd_r.right() + 8.0, cr.y + 10.0, (cr.right() - 34.0 - (kbd_r.right() + 8.0)).max(60.0), 24.0)
            } else {
                RectF::new(cr.x + 34.0, cr.y + 10.0, (kbd_r.x - 8.0 - (cr.x + 34.0)).max(60.0), 24.0)
            };
            let today_r = if lang.is_rtl() {
                RectF::new(kbd_r.right() + 8.0, cr.y + 10.0, 58.0, 24.0)
            } else {
                RectF::new(kbd_r.x - 66.0, cr.y + 10.0, 58.0, 24.0)
            };
            self.renderer.draw_text(title, title_r, FontKind::BodyBold, accent, TextAlign::Leading, lang);
            self.renderer.draw_text(s.today_label, today_r, FontKind::Small, theme::TEXT_MUTED, TextAlign::Trailing, lang);
            self.renderer.draw_text(&big, RectF::new(cr.x + 16.0, cr.y + 33.0, cr.w - 32.0, 32.0), FontKind::Medium, theme::CREAM, TextAlign::Leading, lang);
            self.renderer.draw_text(&sub, RectF::new(cr.x + 16.0, cr.y + 64.0, cr.w - 32.0, 20.0), FontKind::Small, theme::TEXT_MUTED, TextAlign::Leading, lang);
        }

        // 2) Main Row — 3 Balanced Settings Cards (full height now that old bottom shortcuts strip is removed!)
        let mid_y = area.y + stat_h + gap;
        let mid_h = (area.bottom() - mid_y).max(280.0);

        let draw_card_header = |r: &Renderer, card: RectF, title: &str, dot: D2D1_COLOR_F| {
            r.fill_rounded(card, 20.0, theme::SURFACE);
            r.stroke_rounded(card, 20.0, theme::BORDER, 1.0);
            let dx = if lang.is_rtl() { card.right() - 22.0 } else { card.x + 22.0 };
            r.fill_circle(dx, card.y + 24.0, 4.5, dot);
            let tr = if lang.is_rtl() {
                RectF::new(card.x + 16.0, card.y + 10.0, card.w - 48.0, 28.0)
            } else {
                RectF::new(card.x + 34.0, card.y + 10.0, card.w - 50.0, 28.0)
            };
            r.draw_text(title, tr, FontKind::BodyBold, theme::CREAM, TextAlign::Leading, lang);
            r.line(card.x + 16.0, card.y + 44.0, card.right() - 16.0, card.y + 44.0, theme::BORDER_SUBTLE, 0.8);
        };

        // Card 1: Windows & Opening
        let c1 = RectF::new(col_x(0), mid_y, col_w, mid_h);
        draw_card_header(&self.renderer, c1, s.sec_windows, theme::accent());
        let r1_h = ((c1.h - 130.0) / 3.0).clamp(52.0, 74.0);
        let mut ry = c1.y + 54.0;
        self.draw_setting_row(
            c1, ry, r1_h, s.open_image_mode,
            if self.cfg.image_new_window { s.new_window } else { s.same_window },
            106.0, Action::ToggleImageNewWin, self.cfg.image_new_window, true,
        );
        ry += r1_h;
        self.draw_setting_row(
            c1, ry, r1_h, s.open_video_mode,
            if self.cfg.video_new_window { s.new_window } else { s.same_window },
            106.0, Action::ToggleVideoNewWin, self.cfg.video_new_window, true,
        );
        ry += r1_h;
        self.draw_setting_row(
            c1, ry, r1_h, s.startup_label,
            if self.cfg.open_last_on_start { s.startup_last } else { s.startup_home },
            106.0, Action::ToggleOpenLast, self.cfg.open_last_on_start, false,
        );
        let def_r = RectF::new(c1.x + 16.0, c1.bottom() - 56.0, c1.w - 32.0, 40.0);
        self.renderer.line(c1.x + 16.0, def_r.y - 14.0, c1.right() - 16.0, def_r.y - 14.0, theme::BORDER_SUBTLE, 0.6);
        self.draw_button(def_r, s.set_default_btn, theme::accent(), theme::TEXT_DARK, None, 14.0, FontKind::Small, Action::OpenDefaultApps);

        // Card 2: Audio & Video
        let c2 = RectF::new(col_x(1), mid_y, col_w, mid_h);
        draw_card_header(&self.renderer, c2, s.sec_playback, theme::accent_soft());
        let vis_lbl = match self.cfg.visualizer {
            VisualizerMode::Bars => s.vis_bars,
            VisualizerMode::Dots => s.vis_dots,
            VisualizerMode::Wave => s.vis_wave,
            VisualizerMode::Off => s.vis_off,
        };
        let sub_sz_lbl = match self.cfg.subtitle_size {
            SubtitleSize::Small => s.size_sm,
            SubtitleSize::Medium => s.size_md,
            SubtitleSize::Large => s.size_lg,
        };
        let seek_lbl = format!("{}s", self.cfg.seek_step_secs);
        let vbar_lbl = if self.cfg.video_bar_full_width {
            if lang.is_rtl() { "كامل" } else { "Full" }
        } else if lang.is_rtl() {
            "معتدل"
        } else {
            "Compact"
        };
        let vqual_lbl = self.cfg.video_quality.label(lang.is_rtl());
        let r2_h = ((c2.h - 62.0) / 7.0).clamp(38.0, 56.0);
        let mut ry2 = c2.y + 52.0;
        let rows2: [(&str, &str, Action, bool); 7] = [
            (s.visualizer_mode, vis_lbl, Action::CycleVisualizer, self.cfg.visualizer != VisualizerMode::Off),
            (s.seek_step, &seek_lbl, Action::CycleSeekStep, true),
            (s.auto_subtitle, if self.cfg.auto_subtitle { s.on } else { s.off }, Action::ToggleAutoSub, self.cfg.auto_subtitle),
            (s.sub_size, sub_sz_lbl, Action::CycleSubSize, true),
            (s.remember_pos, if self.cfg.remember_position { s.on } else { s.off }, Action::ToggleRememberPos, self.cfg.remember_position),
            (
                if lang.is_rtl() { "شريط تحكم الفيديو" } else { "Video Control Bar" },
                vbar_lbl,
                Action::ToggleVideoBarWidth,
                !self.cfg.video_bar_full_width,
            ),
            (
                if lang.is_rtl() { "جودة عرض الفيديو" } else { "Video Scaling" },
                vqual_lbl,
                Action::CycleVideoQuality,
                true,
            ),
        ];
        for (i, (lbl, val, act, on)) in rows2.into_iter().enumerate() {
            self.draw_setting_row(c2, ry2, r2_h, lbl, val, 92.0, act, on, i < 6);
            ry2 += r2_h;
        }

        // Card 3: Data & App
        let c3 = RectF::new(col_x(2), mid_y, col_w, mid_h);
        draw_card_header(&self.renderer, c3, s.sec_data, theme::CREAM);
        let r3_h = ((c3.h - 122.0) / 5.0).clamp(42.0, 62.0);
        let mut ry3 = c3.y + 52.0;
        self.draw_setting_row(
            c3, ry3, r3_h, s.lang_label,
            if lang == Language::Ar { "العربية" } else { "English" },
            92.0, Action::ToggleLang, true, true,
        );
        ry3 += r3_h;
        self.draw_setting_row(
            c3, ry3, r3_h,
            if lang.is_rtl() { "لون الواجهة" } else { "Accent Color" },
            self.cfg.accent.label(lang.is_rtl()),
            92.0, Action::CycleAccent, true, true,
        );
        ry3 += r3_h;
        let rec_lbl = format!("{} ({})", s.recent_history, self.cfg.recent.len());
        self.draw_setting_row(
            c3, ry3, r3_h, &rec_lbl, s.clear_btn,
            76.0, Action::ClearRecent, !self.cfg.recent.is_empty(), true,
        );
        ry3 += r3_h;
        let pos_lbl = format!("{} ({})", s.saved_positions, self.cfg.positions.len());
        self.draw_setting_row(
            c3, ry3, r3_h, &pos_lbl, s.clear_btn,
            76.0, Action::ClearPositions, !self.cfg.positions.is_empty(), true,
        );
        ry3 += r3_h;
        let has_stats = !self.cfg.daily_minutes.is_empty()
            || !self.cfg.daily_video_minutes.is_empty()
            || !self.cfg.daily_audio_minutes.is_empty()
            || !self.cfg.daily_image_views.is_empty()
            || self.playback_accum_sec > 0.5;
        self.draw_setting_row(
            c3, ry3, r3_h, s.usage_stats, s.reset_btn,
            76.0, Action::ResetStats, has_stats, false,
        );
        // Bottom app info chip
        let info_r = RectF::new(c3.x + 16.0, c3.bottom() - 56.0, c3.w - 32.0, 40.0);
        self.renderer.fill_rounded(info_r, 12.0, theme::SURFACE_DEEP);
        self.renderer.stroke_rounded(info_r, 12.0, theme::BORDER_SUBTLE, 0.8);
        let eng_lbl = self
            .player
            .as_ref()
            .map(|p| p.engine_label())
            .unwrap_or("libmpv");
        let info_txt = format!("Vlapr v{}  •  {eng_lbl}", env!("CARGO_PKG_VERSION"));
        self.renderer.draw_text(&info_txt, info_r, FontKind::Mono, theme::TEXT_MUTED, TextAlign::Center, Language::En);

        // 3) Floating Per-Category Keyboard Shortcuts Popover on Hover
        if let Some((cat_idx, anchor)) = hovered_kbd {
            let ar = lang.is_rtl();
            let seek_desc = if ar {
                format!("تقديم / ترجيع ({}s)", self.cfg.seek_step_secs)
            } else {
                format!("Seek Forward / Back ({}s)", self.cfg.seek_step_secs)
            };
            let (pop_title, rows): (&str, Vec<(&str, &str)>) = match cat_idx {
                0 => (
                    if ar { "اختصارات الفيديوهات" } else { "Video Shortcuts" },
                    if ar {
                        vec![
                            ("Space", "تشغيل / إيقاف مؤقت"),
                            ("← / →", &seek_desc),
                            ("↑ / ↓", "رفع / خفض الصوت (0–200%)"),
                            ("F11 / M / P", "ملء الشاشة / كتم / نافذة مصغّرة"),
                            ("N / B", "الفيديو التالي / السابق"),
                            ("R", "تدوير الفيديو 90°"),
                            ("Ctrl+عجلة / + -", "تكبير المشهد (وسحب للتحريك)"),
                            ("S", "لقطة شاشة PNG"),
                            ("L", "تكرار مقطع A-B"),
                            ("K / PgUp-Dn", "حفظ والتنقل بين العلامات والفصول"),
                            ("D / E", "صوت محيطي (3D/8D) / معادل الصوت EQ"),
                            (", / .", "تقديم أو ترجيع إطار واحد"),
                            ("[ / ]", "تقديم / تأخير الترجمة 0.5s"),
                            ("1–6 / 0", "السطوع، التباين، التشبّع / إعادة ضبط"),
                        ]
                    } else {
                        vec![
                            ("Space", "Play / Pause"),
                            ("← / →", &seek_desc),
                            ("↑ / ↓", "Volume Up / Down (0–200%)"),
                            ("F11 / M / P", "Fullscreen / Mute / Mini Player"),
                            ("N / B", "Next / Previous Video"),
                            ("R", "Rotate Video 90°"),
                            ("Ctrl+Wheel / +-", "Zoom Video (drag to pan)"),
                            ("S", "Save Screenshot PNG"),
                            ("L", "A-B Loop Repeat"),
                            ("K / PgUp-Dn", "Bookmark & Jump Chapters"),
                            ("D / E", "Spatial 3D/8D / Equalizer EQ"),
                            (", / .", "Step 1 Frame Back / Forward"),
                            ("[ / ]", "Subtitle Sync ±0.5s"),
                            ("1–6 / 0", "Brightness, Contrast, Sat / Reset"),
                        ]
                    },
                ),
                1 => (
                    if ar { "اختصارات الصوتيات" } else { "Audio Shortcuts" },
                    if ar {
                        vec![
                            ("Space", "تشغيل / إيقاف مؤقت"),
                            ("← / →", &seek_desc),
                            ("↑ / ↓", "رفع / خفض الصوت (0–200%)"),
                            ("M", "كتم الصوت"),
                            ("P", "النافذة المصغّرة"),
                            ("N / B", "الأغنية التالية / السابقة"),
                            ("D", "صوت محيطي (3D / 8D)"),
                            ("E", "معادل الصوت (بيز / واضح / سينما / بوب)"),
                            ("L", "تكرار مقطع A-B"),
                            ("K / PgUp-Dn", "حفظ والتنقل بين العلامات المرجعية"),
                            ("O", "فتح ملف صوتي"),
                        ]
                    } else {
                        vec![
                            ("Space", "Play / Pause"),
                            ("← / →", &seek_desc),
                            ("↑ / ↓", "Volume Up / Down (0–200%)"),
                            ("M", "Mute"),
                            ("P", "Mini Player"),
                            ("N / B", "Next / Previous Track"),
                            ("D", "Spatial Audio (3D / 8D)"),
                            ("E", "Equalizer (Bass / Vocal / Cinema / Pop)"),
                            ("L", "A-B Loop Repeat"),
                            ("K / PgUp-Dn", "Bookmark & Jump"),
                            ("O", "Open Audio File"),
                        ]
                    },
                ),
                _ => (
                    if ar { "اختصارات الصور" } else { "Image Shortcuts" },
                    if ar {
                        vec![
                            ("← / →", "الصورة السابقة / التالية"),
                            ("+ / - / عجلة", "تكبير / تصغير الصورة"),
                            ("سحب الماوس", "تحريك الصورة بعد التكبير"),
                            ("X", "قصّ سريع (Enter للحفظ، Ctrl+C للنسخ)"),
                            ("Ctrl+S", "حفظ الصورة بصيغة أخرى (PNG/JPG/BMP)"),
                            ("T", "إظهار / إخفاء شريط المصغّرات"),
                            ("I", "عرض معلومات الصورة"),
                            ("H / V", "قلب أفقي / عمودي"),
                            ("F11", "ملء الشاشة"),
                            ("Del", "حذف الصورة لسلة المحذوفات"),
                        ]
                    } else {
                        vec![
                            ("← / →", "Previous / Next Image"),
                            ("+ / - / Wheel", "Zoom In / Out"),
                            ("Mouse Drag", "Pan Zoomed Image"),
                            ("X", "Quick Crop (Enter save, Ctrl+C copy)"),
                            ("Ctrl+S", "Save Image As (PNG / JPG / BMP)"),
                            ("T", "Toggle Filmstrip"),
                            ("I", "Toggle Image Info"),
                            ("H / V", "Flip Horizontal / Vertical"),
                            ("F11", "Fullscreen"),
                            ("Del", "Move to Recycle Bin"),
                        ]
                    },
                ),
            };

            let row_h = 26.0;
            let pop_w = 348.0f32.min(area.w - 16.0);
            let pop_h = 46.0 + rows.len() as f32 * row_h + 10.0;
            let px = (anchor.cx() - pop_w * 0.5)
                .clamp(area.x + 6.0, (area.right() - pop_w - 6.0).max(area.x + 6.0));
            let py = (anchor.bottom() + 8.0).min((area.bottom() - pop_h - 6.0).max(area.y + 4.0));
            let pr = RectF::new(px, py, pop_w, pop_h);

            // Soft drop backdrop + crisp elevated popover card
            self.renderer
                .fill_rounded(RectF::new(pr.x - 2.0, pr.y + 3.0, pr.w + 4.0, pr.h + 4.0), 18.0, theme::rgba(0x000000, 0.45));
            self.renderer.fill_rounded(pr, 16.0, theme::SURFACE_ELEVATED);
            self.renderer.stroke_rounded(pr, 16.0, theme::accent(), 1.2);
            self.renderer.draw_text(
                pop_title,
                RectF::new(pr.x + 14.0, pr.y + 10.0, pr.w - 28.0, 24.0),
                FontKind::BodyBold,
                theme::accent_soft(),
                TextAlign::Leading,
                lang,
            );
            self.renderer
                .line(pr.x + 12.0, pr.y + 38.0, pr.right() - 12.0, pr.y + 38.0, theme::BORDER_SUBTLE, 0.8);

            let key_w = 108.0;
            for (ri, (key, desc)) in rows.iter().enumerate() {
                let ry = pr.y + 44.0 + ri as f32 * row_h;
                let (kr, dr) = if ar {
                    (
                        RectF::new(pr.x + 12.0, ry + 2.0, key_w, row_h - 4.0),
                        RectF::new(pr.x + key_w + 20.0, ry, pr.w - key_w - 32.0, row_h),
                    )
                } else {
                    (
                        RectF::new(pr.x + 12.0, ry + 2.0, key_w, row_h - 4.0),
                        RectF::new(pr.x + key_w + 20.0, ry, pr.w - key_w - 32.0, row_h),
                    )
                };
                self.renderer.fill_rounded(kr, 6.0, theme::SURFACE_DEEP);
                self.renderer.stroke_rounded(kr, 6.0, theme::BORDER_SUBTLE, 0.8);
                self.renderer.draw_text(
                    key,
                    kr.inset(2.0),
                    FontKind::Mono,
                    theme::accent_soft(),
                    TextAlign::Center,
                    Language::En,
                );
                self.renderer.draw_text(
                    desc,
                    dr,
                    FontKind::Small,
                    theme::CREAM,
                    TextAlign::Leading,
                    lang,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_setting_row(
        &mut self,
        card: RectF,
        ry: f32,
        rh: f32,
        lbl: &str,
        val: &str,
        pill_w: f32,
        act: Action,
        active: bool,
        divider: bool,
    ) {
        let lang = self.cfg.language;
        let lbl_r = if lang.is_rtl() {
            RectF::new(card.x + pill_w + 26.0, ry, (card.w - pill_w - 42.0).max(80.0), rh)
        } else {
            RectF::new(card.x + 16.0, ry, (card.w - pill_w - 42.0).max(80.0), rh)
        };
        let pill_r = if lang.is_rtl() {
            RectF::new(card.x + 16.0, ry + (rh - 28.0) * 0.5, pill_w, 28.0)
        } else {
            RectF::new(card.right() - 16.0 - pill_w, ry + (rh - 28.0) * 0.5, pill_w, 28.0)
        };
        self.renderer
            .draw_text(lbl, lbl_r, FontKind::Body, theme::CREAM_MUTED, TextAlign::Leading, lang);
        self.draw_button(
            pill_r,
            val,
            if active { theme::accent_soft() } else { theme::SURFACE_DEEP },
            if active { theme::TEXT_DARK } else { theme::TEXT_MUTED },
            Some(theme::BORDER_SUBTLE),
            14.0,
            FontKind::Small,
            act,
        );
        if divider {
            self.renderer.line(
                card.x + 16.0,
                ry + rh,
                card.right() - 16.0,
                ry + rh,
                theme::BORDER_SUBTLE,
                0.6,
            );
        }
    }

    fn render_bottom_nav(&mut self, w: f32, h: f32) {
        let dock_w = 268.0f32.min(w - 40.0);
        let dock_h = 54.0;
        let dock = RectF::new((w - dock_w) * 0.5, h - dock_h - 14.0, dock_w, dock_h);
        self.renderer.fill_rounded(dock, 27.0, theme::NAV_PILL_BG);
        self.renderer.stroke_rounded(dock, 27.0, theme::BORDER, 1.0);
        // Absorb clicks on the dock bar padding/gaps and bottom strip so nothing behind it triggers.
        self.hits.push(HitZone {
            rect: RectF::new(0.0, dock.y - 6.0, w, h - (dock.y - 6.0)),
            action: Action::Noop,
        });

        let tabs = [Tab::Player, Tab::Browse, Tab::Stats];
        let seg_w = (dock.w - 16.0) / 3.0;
        for (i, &tab) in tabs.iter().enumerate() {
            let active = self.tab == tab;
            let r = RectF::new(dock.x + 8.0 + i as f32 * seg_w, dock.y + 7.0, seg_w, dock.h - 14.0);
            if active {
                self.renderer.fill_rounded(r, 20.0, theme::accent_soft());
            } else if r.contains(self.mouse_x, self.mouse_y) {
                self.renderer.fill_rounded(r, 20.0, theme::SURFACE_HOVER);
            }
            let icon_col = if active { theme::TEXT_DARK } else { theme::accent_soft() };
            self.renderer.draw_nav_icon(i, r.cx(), r.cy(), 19.0, icon_col);
            self.hits.push(HitZone { rect: r, action: Action::Tab(tab) });
        }
    }
}

fn clip_rect_to(r: RectF, bounds: RectF) -> Option<RectF> {
    let x0 = r.x.max(bounds.x);
    let y0 = r.y.max(bounds.y);
    let x1 = r.right().min(bounds.right());
    let y1 = r.bottom().min(bounds.bottom());
    if x1 > x0 && y1 > y0 {
        Some(RectF::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

fn contains_arabic(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{0600}'..='\u{06FF}').contains(&c) || ('\u{0750}'..='\u{077F}').contains(&c))
}

fn set_window_icon(hwnd: HWND, frame: &crate::wic_image::DecodedFrame) {
    use windows::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject, HBITMAP};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconIndirect, ICONINFO, ICON_BIG, ICON_SMALL, WM_SETICON,
    };
    unsafe {
        let w = frame.width as i32;
        let h = frame.height as i32;
        if w <= 0 || h <= 0 {
            return;
        }
        let color_bmp: HBITMAP = CreateBitmap(w, h, 1, 32, Some(frame.pixels.as_ptr() as *const _));
        let mask_bytes = vec![0u8; (((w + 15) / 16) * 2 * h) as usize];
        let mask_bmp: HBITMAP = CreateBitmap(w, h, 1, 1, Some(mask_bytes.as_ptr() as *const _));
        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        if let Ok(hicon) = CreateIconIndirect(&info) {
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                windows::Win32::Foundation::WPARAM(ICON_BIG as usize),
                windows::Win32::Foundation::LPARAM(hicon.0 as isize),
            );
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                windows::Win32::Foundation::WPARAM(ICON_SMALL as usize),
                windows::Win32::Foundation::LPARAM(hicon.0 as isize),
            );
        }
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
    }
}
