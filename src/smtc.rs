use windows::core::{factory, HSTRING};
use windows::Foundation::TypedEventHandler;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_SMTC_CMD: u32 = 0x8001; // WM_APP + 1

pub struct SmtcController {
    smtc: SystemMediaTransportControls,
    last_status: Option<i32>,
}

impl SmtcController {
    pub fn new(hwnd: HWND) -> Option<Self> {
        let interop: ISystemMediaTransportControlsInterop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>().ok()?;
        let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd).ok()? };
        let _ = smtc.SetIsEnabled(false);
        let _ = smtc.SetIsPlayEnabled(true);
        let _ = smtc.SetIsPauseEnabled(true);
        let _ = smtc.SetIsNextEnabled(true);
        let _ = smtc.SetIsPreviousEnabled(true);
        let _ = smtc.SetIsStopEnabled(true);

        let hwnd_raw = hwnd.0 as isize;
        let handler = TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_sender, args| {
            if let Some(a) = args.as_ref() {
                if let Ok(btn) = a.Button() {
                    unsafe {
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_SMTC_CMD,
                            WPARAM(btn.0 as usize),
                            LPARAM(0),
                        );
                    }
                }
            }
            Ok(())
        });
        let _ = smtc.ButtonPressed(&handler);

        Some(Self {
            smtc,
            last_status: None,
        })
    }

    pub fn update_metadata(
        &self,
        is_video: bool,
        title: &str,
        artist: &str,
        cover_bytes: Option<&[u8]>,
    ) {
        let _ = self.smtc.SetIsEnabled(true);
        let Ok(updater) = self.smtc.DisplayUpdater() else {
            return;
        };
        let _ = updater.ClearAll();
        if is_video {
            let _ = updater.SetType(MediaPlaybackType::Video);
            if let Ok(vp) = updater.VideoProperties() {
                let _ = vp.SetTitle(&HSTRING::from(title));
            }
        } else {
            let _ = updater.SetType(MediaPlaybackType::Music);
            if let Ok(mp) = updater.MusicProperties() {
                let _ = mp.SetTitle(&HSTRING::from(title));
                let _ = mp.SetArtist(&HSTRING::from(artist));
            }
        }
        if let Some(bytes) = cover_bytes {
            if let Some(thumb) = make_thumbnail_ref(bytes) {
                let _ = updater.SetThumbnail(&thumb);
            }
        }
        let _ = updater.Update();
    }

    pub fn update_status(&mut self, loaded: bool, playing: bool) {
        let status = if !loaded {
            MediaPlaybackStatus::Closed
        } else if playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        if self.last_status == Some(status.0) {
            return;
        }
        self.last_status = Some(status.0);
        let _ = self.smtc.SetIsEnabled(loaded);
        let _ = self.smtc.SetPlaybackStatus(status);
    }

    pub fn clear(&mut self) {
        self.last_status = Some(MediaPlaybackStatus::Closed.0);
        let _ = self.smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);
        let _ = self.smtc.SetIsEnabled(false);
    }
}

fn make_thumbnail_ref(bytes: &[u8]) -> Option<RandomAccessStreamReference> {
    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let writer = DataWriter::CreateDataWriter(&stream).ok()?;
    writer.WriteBytes(bytes).ok()?;
    let _ = writer.StoreAsync().ok()?.get();
    let _ = writer.FlushAsync().ok()?.get();
    let _ = writer.DetachStream();
    let _ = stream.Seek(0);
    RandomAccessStreamReference::CreateFromStream(&stream).ok()
}

pub fn smtc_button_kind(wparam: usize) -> Option<&'static str> {
    match SystemMediaTransportControlsButton(wparam as i32) {
        SystemMediaTransportControlsButton::Play => Some("play"),
        SystemMediaTransportControlsButton::Pause => Some("pause"),
        SystemMediaTransportControlsButton::Stop => Some("stop"),
        SystemMediaTransportControlsButton::Next => Some("next"),
        SystemMediaTransportControlsButton::Previous => Some("prev"),
        _ => None,
    }
}
