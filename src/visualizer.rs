use std::f32::consts::PI;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::core::{implement, IUnknown, Interface, Result as WinResult};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::Audio::{
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IAudioCaptureClient, IAudioClient,
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_LOOPBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcessId, SetEvent, WaitForSingleObject,
};
use windows_core::PROPVARIANT;

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

pub const BAND_COUNT: usize = 28;
const FFT_SIZE: usize = 2048;

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct ActivationHandler {
    event: HANDLE,
}

impl windows::Win32::Media::Audio::IActivateAudioInterfaceCompletionHandler_Impl
    for ActivationHandler_Impl
{
    fn ActivateCompleted(
        &self,
        _operation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> WinResult<()> {
        unsafe {
            let _ = SetEvent(self.event);
        }
        Ok(())
    }
}

pub struct AudioVisualizer {
    bands: Arc<Mutex<[f32; BAND_COUNT]>>,
    stop: Arc<AtomicBool>,
    ever_got_audio: Arc<AtomicBool>,
    has_signal: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    last_raw: [f32; BAND_COUNT],
    smoothed: [f32; BAND_COUNT],
    phase: f32,
}

impl AudioVisualizer {
    pub fn new() -> Self {
        let bands = Arc::new(Mutex::new([0.0f32; BAND_COUNT]));
        let stop = Arc::new(AtomicBool::new(false));
        let ever_got_audio = Arc::new(AtomicBool::new(false));
        let has_signal = Arc::new(AtomicBool::new(false));
        let bands_bg = Arc::clone(&bands);
        let stop_bg = Arc::clone(&stop);
        let ever_bg = Arc::clone(&ever_got_audio);
        let sig_bg = Arc::clone(&has_signal);

        let worker = thread::Builder::new()
            .name("vlapr-vis".into())
            .spawn(move || {
                let _ = run_process_loopback(bands_bg, stop_bg, ever_bg, sig_bg);
            })
            .ok();

        Self {
            bands,
            stop,
            ever_got_audio,
            has_signal,
            worker,
            last_raw: [0.0; BAND_COUNT],
            smoothed: [0.0; BAND_COUNT],
            phase: 0.0,
        }
    }

    pub fn update(&mut self, dt: f32, is_playing: bool) -> &[f32; BAND_COUNT] {
        let dt = dt.clamp(0.001, 0.05);
        self.phase += dt;
        // Non-blocking read so the UI thread never stalls waiting for the audio worker.
        if let Ok(g) = self.bands.try_lock() {
            self.last_raw = *g;
        }
        let ever_audio = self.ever_got_audio.load(Ordering::Relaxed);
        let active_sig = self.has_signal.load(Ordering::Relaxed);

        // True frame-rate-independent exponential smoothing (no snapping on dt spikes).
        let attack_alpha = 1.0 - (-18.0 * dt).exp();
        let release_alpha = 1.0 - (-5.8 * dt).exp();

        for i in 0..BAND_COUNT {
            let target = if !is_playing {
                0.04
            } else if ever_audio {
                // Once WASAPI loopback is delivering real audio, never snap to fake sine fallback
                // during quiet intros, pauses between beats, or low-volume listening.
                if active_sig {
                    self.last_raw[i].clamp(0.04, 1.0)
                } else {
                    0.04
                }
            } else {
                // Soft fallback pulse only if loopback isn't delivering any audio at all
                let fi = i as f32;
                (0.14
                    + 0.14 * (self.phase * 2.8 + fi * 0.42).sin().abs()
                    + 0.09 * (self.phase * 4.6 - fi * 0.27).cos().abs())
                .clamp(0.05, 0.42)
            };

            let cur = self.smoothed[i];
            let alpha = if target > cur { attack_alpha } else { release_alpha };
            self.smoothed[i] = cur + (target - cur) * alpha;
        }
        &self.smoothed
    }
}

impl Drop for AudioVisualizer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn run_process_loopback(
    bands: Arc<Mutex<[f32; BAND_COUNT]>>,
    stop: Arc<AtomicBool>,
    ever_got_audio: Arc<AtomicBool>,
    has_signal: Arc<AtomicBool>,
) -> WinResult<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);

        let result = (|| -> WinResult<()> {
            let pid = GetCurrentProcessId();
            let mut activation_params = AUDIOCLIENT_ACTIVATION_PARAMS {
                ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                    ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                        TargetProcessId: pid,
                        ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                    },
                },
            };

            #[repr(C)]
            struct RawBlobPropVariant {
                vt: u16,
                reserved1: u16,
                reserved2: u16,
                reserved3: u16,
                cb_size: u32,
                _pad: u32,
                p_blob_data: *mut u8,
            }
            let raw_prop = RawBlobPropVariant {
                vt: 65, // VT_BLOB
                reserved1: 0,
                reserved2: 0,
                reserved3: 0,
                cb_size: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                _pad: 0,
                p_blob_data: &mut activation_params as *mut _ as *mut u8,
            };
            let prop_ptr = &raw_prop as *const RawBlobPropVariant as *const PROPVARIANT;

            let event = CreateEventW(None, false, false, None)?;
            let handler: IActivateAudioInterfaceCompletionHandler =
                ActivationHandler { event }.into();

            let op = ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(prop_ptr),
                &handler,
            )?;

            WaitForSingleObject(event, 2000);
            let _ = windows::Win32::Foundation::CloseHandle(event);
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }

            let mut activate_hr = windows::core::HRESULT(0);
            let mut unk: Option<IUnknown> = None;
            op.GetActivateResult(&mut activate_hr, &mut unk)?;
            activate_hr.ok()?;

            let Some(unk) = unk else {
                return Ok(());
            };
            let client: IAudioClient = windows::core::Interface::cast(&unk)?;

            let sample_rate = 44100u32;
            let channels = 1u16;
            let bits = 32u16;
            let block_align = channels * (bits / 8);
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
                nChannels: channels,
                nSamplesPerSec: sample_rate,
                nAvgBytesPerSec: sample_rate * block_align as u32,
                nBlockAlign: block_align,
                wBitsPerSample: bits,
                cbSize: 0,
            };

            let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            // 100ms buffer
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &fmt, None)?;

            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;

            let mut ring = [0.0f32; FFT_SIZE];
            let mut ring_pos = 0usize;
            let mut re = [0.0f32; FFT_SIZE];
            let mut im = [0.0f32; FFT_SIZE];
            let mut window = [0.0f32; FFT_SIZE];
            for i in 0..FFT_SIZE {
                window[i] = 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_SIZE - 1) as f32).cos());
            }
            let mut agc_peak = 2.0f32;
            let mut ema = [0.0f32; BAND_COUNT];
            let mut silent_streak = 0u32;

            while !stop.load(Ordering::Relaxed) {
                let mut packet_len = capture.GetNextPacketSize().unwrap_or(0);
                let mut got_data = false;
                let mut pkt_energy = 0.0f32;
                let mut pkt_samples = 0usize;
                while packet_len > 0 {
                    let mut data_ptr: *mut u8 = std::ptr::null_mut();
                    let mut num_frames = 0u32;
                    let mut buf_flags = 0u32;
                    if capture
                        .GetBuffer(&mut data_ptr, &mut num_frames, &mut buf_flags, None, None)
                        .is_err()
                    {
                        break;
                    }
                    if !data_ptr.is_null() && num_frames > 0 {
                        let samples = std::slice::from_raw_parts(
                            data_ptr as *const f32,
                            num_frames as usize,
                        );
                        let silent = (buf_flags & 0x2) != 0;
                        for &s in samples {
                            let val = if silent { 0.0 } else { s };
                            ring[ring_pos] = val;
                            ring_pos = (ring_pos + 1) % FFT_SIZE;
                            pkt_energy += val * val;
                            pkt_samples += 1;
                        }
                        got_data = true;
                    }
                    let _ = capture.ReleaseBuffer(num_frames);
                    packet_len = capture.GetNextPacketSize().unwrap_or(0);
                }

                if got_data {
                    // Check ring energy across a full frame so brief gaps don't kill signal flag.
                    let mut ring_energy = pkt_energy;
                    if pkt_samples == 0 {
                        ring_energy = 0.0;
                    }
                    for i in 0..FFT_SIZE {
                        let idx = (ring_pos + i) % FFT_SIZE;
                        let v = ring[idx];
                        ring_energy += v * v;
                        re[i] = v * window[i];
                        im[i] = 0.0;
                    }
                    let rms = (ring_energy / (FFT_SIZE + pkt_samples).max(1) as f32).sqrt();
                    let sig_present = rms > 0.00004;
                    if sig_present {
                        ever_got_audio.store(true, Ordering::Relaxed);
                        has_signal.store(true, Ordering::Relaxed);
                        silent_streak = 0;
                    } else {
                        silent_streak = silent_streak.saturating_add(1);
                        if silent_streak > 18 {
                            has_signal.store(false, Ordering::Relaxed);
                        }
                    }

                    if sig_present {
                        fft_radix2(&mut re, &mut im);

                        let half = FFT_SIZE / 2;
                        let bin_hz = sample_rate as f32 / FFT_SIZE as f32;
                        let f_min = 50.0f32;
                        let f_max = 12500.0f32;
                        let ratio = f_max / f_min;
                        let mut mags = [0.0f32; FFT_SIZE / 2];
                        for k in 1..half {
                            mags[k] = (re[k] * re[k] + im[k] * im[k]).sqrt();
                        }

                        let mut raw_bands = [0.0f32; BAND_COUNT];
                        let mut frame_peak = 0.0f32;
                        for b in 0..BAND_COUNT {
                            let lo_hz = f_min * ratio.powf(b as f32 / BAND_COUNT as f32);
                            let hi_hz = f_min * ratio.powf((b + 1) as f32 / BAND_COUNT as f32);
                            let center_hz = (lo_hz * hi_hz).sqrt();
                            let k_center = (center_hz / bin_hz).clamp(1.0, (half - 2) as f32);
                            let f0 = ((lo_hz / bin_hz).floor() as usize).clamp(1, half - 2);
                            let f1 = ((hi_hz / bin_hz).ceil() as usize).clamp(f0, half - 1);
                            let mag = if f1 == f0 {
                                let i0 = k_center.floor() as usize;
                                let frac = k_center - i0 as f32;
                                mags[i0] * (1.0 - frac) + mags[(i0 + 1).min(half - 1)] * frac
                            } else {
                                let mut peak = 0.0f32;
                                for k in f0..=f1 {
                                    if mags[k] > peak {
                                        peak = mags[k];
                                    }
                                }
                                peak
                            };
                            // Gentle tilt balances bass, vocals, and treble across all 28 bars.
                            let tilt = 1.0 + (b as f32 / BAND_COUNT as f32) * 1.1;
                            let v = mag * tilt;
                            raw_bands[b] = v;
                            if v > frame_peak {
                                frame_peak = v;
                            }
                        }

                        // Volume-invariant AGC: works vividly at 5% volume as well as 100%.
                        if frame_peak > agc_peak {
                            agc_peak += (frame_peak - agc_peak) * 0.25;
                        } else {
                            agc_peak = (agc_peak * 0.992).max(frame_peak * 1.15).max(0.6);
                        }
                        let denom = agc_peak.max(0.6);

                        let mut out = [0.0f32; BAND_COUNT];
                        for b in 0..BAND_COUNT {
                            let norm = (raw_bands[b] / denom).clamp(0.0, 1.0);
                            out[b] = norm.powf(0.72).clamp(0.0, 1.0);
                        }

                        // Spatial smoothing across neighbors + gentle worker-side temporal EMA.
                        for b in 0..BAND_COUNT {
                            let spatial = if b == 0 {
                                out[0] * 0.72 + out[1] * 0.28
                            } else if b + 1 == BAND_COUNT {
                                out[b - 1] * 0.28 + out[b] * 0.72
                            } else {
                                out[b - 1] * 0.22 + out[b] * 0.56 + out[b + 1] * 0.22
                            };
                            let k = if spatial > ema[b] { 0.52 } else { 0.26 };
                            ema[b] += (spatial - ema[b]) * k;
                        }
                    } else {
                        for b in 0..BAND_COUNT {
                            ema[b] *= 0.85;
                        }
                    }

                    if let Ok(mut g) = bands.lock() {
                        *g = ema;
                    }
                    // Sleep briefly to stay locked to ~10ms WASAPI packet cadence without busy-waiting.
                    thread::sleep(Duration::from_millis(if sig_present { 6 } else { 18 }));
                } else {
                    thread::sleep(Duration::from_millis(if silent_streak > 40 { 20 } else { 6 }));
                }
            }

            let _ = client.Stop();
            Ok(())
        })();

        CoUninitialize();
        result
    }
}

fn fft_radix2(re: &mut [f32; FFT_SIZE], im: &mut [f32; FFT_SIZE]) {
    // Bit-reversal permutation
    let mut j = 0usize;
    for i in 1..FFT_SIZE {
        let mut bit = FFT_SIZE >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }

    let mut len = 2usize;
    while len <= FFT_SIZE {
        let ang = -2.0 * PI / len as f32;
        let wlen_re = ang.cos();
        let wlen_im = ang.sin();
        let half = len / 2;
        let mut i = 0;
        while i < FFT_SIZE {
            let mut wr = 1.0f32;
            let mut wi = 0.0f32;
            for k in 0..half {
                let u_re = re[i + k];
                let u_im = im[i + k];
                let v_re = re[i + k + half] * wr - im[i + k + half] * wi;
                let v_im = re[i + k + half] * wi + im[i + k + half] * wr;
                re[i + k] = u_re + v_re;
                im[i + k] = u_im + v_im;
                re[i + k + half] = u_re - v_re;
                im[i + k + half] = u_im - v_im;
                let next_wr = wr * wlen_re - wi * wlen_im;
                wi = wr * wlen_im + wi * wlen_re;
                wr = next_wr;
            }
            i += len;
        }
        len <<= 1;
    }
}
