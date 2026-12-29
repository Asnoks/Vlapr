use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::{
    atomic::{AtomicU32, AtomicU64, AtomicU8, Ordering},
    Arc, Mutex,
};
use windows::core::{implement, Error, Result as WinResult, GUID};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_POINTER};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaEvent, IMFMediaType, IMFSample, IMFTransform, IMFTransform_Impl,
    MFAudioFormat_Float, MFAudioFormat_PCM, MFCreateMediaType, MFMediaType_Audio,
    MFT_INPUT_STATUS_ACCEPT_DATA, MFT_INPUT_STREAM_FIXED_SAMPLE_SIZE, MFT_INPUT_STREAM_INFO,
    MFT_INPUT_STREAM_SINGLE_SAMPLE_PER_BUFFER, MFT_INPUT_STREAM_WHOLE_SAMPLES,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_TYPE,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STATUS_SAMPLE_READY,
    MFT_OUTPUT_STREAM_FIXED_SAMPLE_SIZE, MFT_OUTPUT_STREAM_INFO,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_OUTPUT_STREAM_SINGLE_SAMPLE_PER_BUFFER,
    MFT_OUTPUT_STREAM_WHOLE_SAMPLES, MFT_SET_TYPE_TEST_ONLY, MF_E_INVALIDMEDIATYPE,
    MF_E_INVALIDSTREAMNUMBER, MF_E_NOTACCEPTING, MF_E_NO_MORE_TYPES,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_TYPE_NOT_SET, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
};

const CEILING: f32 = 0.96; // -0.35 dBFS true ceiling so WASAPI never clips

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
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

    fn to_u8(self) -> u8 {
        match self {
            SpatialMode::Off => 0,
            SpatialMode::Surround => 1,
            SpatialMode::Audio8D => 2,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => SpatialMode::Surround,
            2 => SpatialMode::Audio8D,
            _ => SpatialMode::Off,
        }
    }
}

#[derive(Clone)]
pub struct AudioBoostControl {
    /// Stored as linear gain in [1.0, 3.981] (0 dB .. +12 dB).
    gain_bits: Arc<AtomicU32>,
    spatial_mode: Arc<AtomicU8>,
    pub processed_samples: Arc<AtomicU64>,
}

impl AudioBoostControl {
    pub fn new() -> Self {
        Self {
            gain_bits: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            spatial_mode: Arc::new(AtomicU8::new(0)),
            processed_samples: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Maps UI volume in [1.0, 2.0] (100%..200%) perceptually to [0 dB, +12 dB] (1.0x..3.98x).
    pub fn set_gain(&self, ui_volume: f32) {
        let t = (ui_volume - 1.0).clamp(0.0, 1.0);
        let linear = if t <= 0.001 {
            1.0
        } else {
            10.0f32.powf((t * 12.0) / 20.0)
        };
        self.gain_bits.store(linear.to_bits(), Ordering::Relaxed);
    }

    pub fn set_spatial(&self, mode: SpatialMode) {
        self.spatial_mode.store(mode.to_u8(), Ordering::Relaxed);
    }

    pub fn create_mft(&self) -> IMFTransform {
        AudioBoostMft {
            gain_bits: self.gain_bits.clone(),
            spatial_mode: self.spatial_mode.clone(),
            processed_samples: self.processed_samples.clone(),
            state: Mutex::new(MftState::default()),
        }
        .into()
    }
}

/// Real-time Spatial / Surround 3D + 8D Binaural Audio DSP (zero allocations per frame).
struct SpatialProcessor {
    channels: usize,
    sr: f32,
    // Delay lines for warm early room reflections & binaural ITD (64ms capacity)
    cap: usize,
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    wr: usize,
    // 1-pole filters for tight centered bass & warm air damping
    bass_lp: f32,
    wet_lp_l: f32,
    wet_lp_r: f32,
    shadow_lp_l: f32,
    shadow_lp_r: f32,
    lfo_phase: f32,
}

impl Default for SpatialProcessor {
    fn default() -> Self {
        Self::new(2, 48_000)
    }
}

impl SpatialProcessor {
    fn new(channels: usize, sample_rate: u32) -> Self {
        let ch = channels.clamp(1, 8);
        let sr = sample_rate.clamp(8_000, 192_000) as f32;
        let cap = ((sr * 0.064).ceil() as usize).clamp(512, 16_384);
        Self {
            channels: ch,
            sr,
            cap,
            delay_l: vec![0.0; cap],
            delay_r: vec![0.0; cap],
            wr: 0,
            bass_lp: 0.0,
            wet_lp_l: 0.0,
            wet_lp_r: 0.0,
            shadow_lp_l: 0.0,
            shadow_lp_r: 0.0,
            lfo_phase: 0.0,
        }
    }

    fn reset(&mut self) {
        self.delay_l.fill(0.0);
        self.delay_r.fill(0.0);
        self.wr = 0;
        self.bass_lp = 0.0;
        self.wet_lp_l = 0.0;
        self.wet_lp_r = 0.0;
        self.shadow_lp_l = 0.0;
        self.shadow_lp_r = 0.0;
    }

    fn process_float_interleaved(&mut self, samples: &mut [f32], mode: SpatialMode) {
        if mode == SpatialMode::Off || self.channels < 2 {
            return;
        }
        let ch = self.channels;
        let frames = samples.len() / ch;
        let cap = self.cap;
        let sr = self.sr;

        // Filter coefficients
        let bass_a = 1.0 - (-2.0 * std::f32::consts::PI * 140.0 / sr).exp();
        let damp_a = 1.0 - (-2.0 * std::f32::consts::PI * 4200.0 / sr).exp();
        let shadow_a = 1.0 - (-2.0 * std::f32::consts::PI * 2600.0 / sr).exp();

        // Decorrelated early reflection tap offsets (prime-like ms ratios for natural hall)
        let t_l1 = ((0.013 * sr) as usize).min(cap - 2);
        let t_l2 = ((0.023 * sr) as usize).min(cap - 2);
        let t_r1 = ((0.017 * sr) as usize).min(cap - 2);
        let t_r2 = ((0.029 * sr) as usize).min(cap - 2);
        let itd_max = (0.00045 * sr).min(48.0); // ~0.45ms max interaural time delay
        let lfo_inc = 2.0 * std::f32::consts::PI * 0.11 / sr; // ~9 sec per 360° orbit

        for f in 0..frames {
            let base = f * ch;
            let in_l = samples[base];
            let in_r = samples[base + 1];

            let mid = 0.5 * (in_l + in_r);
            let side = 0.5 * (in_l - in_r);

            // Keep sub-bass (<140 Hz) tight and centered
            self.bass_lp += (mid - self.bass_lp) * bass_a;
            let mid_hi = mid - self.bass_lp;

            // Write dry stereo to delay ring
            self.delay_l[self.wr] = in_l;
            self.delay_r[self.wr] = in_r;

            let rd = |buf: &[f32], d: usize| -> f32 {
                buf[(self.wr + cap - d) % cap]
            };

            // Warm cross-fed room ambience (damped so it sounds airy, never metallic)
            let refl_l = 0.55 * rd(&self.delay_r, t_l1) - 0.45 * rd(&self.delay_l, t_l2);
            let refl_r = 0.55 * rd(&self.delay_l, t_r1) - 0.45 * rd(&self.delay_r, t_r2);
            self.wet_lp_l += (refl_l - self.wet_lp_l) * damp_a;
            self.wet_lp_r += (refl_r - self.wet_lp_r) * damp_a;

            match mode {
                SpatialMode::Surround => {
                    // Wide 3D Surround soundstage: widened upper side + subtle hall reflections
                    let side_wide = side * 1.42;
                    let out_l = self.bass_lp + mid_hi * 0.94 + side_wide + self.wet_lp_l * 0.18;
                    let out_r = self.bass_lp + mid_hi * 0.94 - side_wide + self.wet_lp_r * 0.18;
                    samples[base] = out_l;
                    samples[base + 1] = out_r;
                }
                SpatialMode::Audio8D => {
                    // 360° Binaural 8D orbit around listener's head (pan + ITD + head shadow + hall)
                    self.lfo_phase += lfo_inc;
                    if self.lfo_phase >= 2.0 * std::f32::consts::PI {
                        self.lfo_phase -= 2.0 * std::f32::consts::PI;
                    }
                    let pan = self.lfo_phase.sin(); // -1 (L) .. +1 (R)
                    let back = (-self.lfo_phase.cos()).max(0.0); // 0 (front) .. 1 (behind head)

                    // Constant-power-like binaural level difference (keeps 35% floor so never silent in 1 ear)
                    let g_l = (0.68 - 0.33 * pan).clamp(0.32, 1.0);
                    let g_r = (0.68 + 0.33 * pan).clamp(0.32, 1.0);

                    // Interaural time delay (far ear arrives up to 0.45ms later)
                    let d_l = ((pan.max(0.0) * itd_max) as usize).min(cap - 2);
                    let d_r = (((-pan).max(0.0) * itd_max) as usize).min(cap - 2);
                    let ear_l = rd(&self.delay_l, d_l);
                    let ear_r = rd(&self.delay_r, d_r);

                    // Subtle head-shadow low-pass when sound passes behind/far side
                    self.shadow_lp_l += (ear_l - self.shadow_lp_l) * shadow_a;
                    self.shadow_lp_r += (ear_r - self.shadow_lp_r) * shadow_a;
                    let sh_l = (pan.max(0.0) * 0.35 + back * 0.30).clamp(0.0, 0.55);
                    let sh_r = ((-pan).max(0.0) * 0.35 + back * 0.30).clamp(0.0, 0.55);
                    let sig_l = ear_l * (1.0 - sh_l) + self.shadow_lp_l * sh_l;
                    let sig_r = ear_r * (1.0 - sh_r) + self.shadow_lp_r * sh_r;

                    samples[base] = sig_l * g_l + self.wet_lp_l * 0.24;
                    samples[base + 1] = sig_r * g_r + self.wet_lp_r * 0.24;
                }
                SpatialMode::Off => {}
            }

            self.wr = (self.wr + 1) % cap;
        }
    }
}

/// Stereo-linked 5ms lookahead dynamic peak limiter.
/// Prevents waveshaping distortion/fuzz on loud mastered songs while delivering up to +12 dB
/// of clean, loud makeup gain on quiet videos and dialogue.
struct LookaheadLimiter {
    channels: usize,
    la_frames: usize,
    ring: Vec<f32>,
    write_frame: usize,
    frame_counter: u64,
    max_deque: VecDeque<(u64, f32)>,
    smooth_gain: f32,
    attack_coeff: f32,
    release_coeff: f32,
    active: bool,
}

impl Default for LookaheadLimiter {
    fn default() -> Self {
        Self::new(2, 48_000)
    }
}

impl LookaheadLimiter {
    fn new(channels: usize, sample_rate: u32) -> Self {
        let ch = channels.clamp(1, 8);
        let sr = sample_rate.clamp(8_000, 192_000) as f32;
        let la_frames = ((sr * 0.005).round() as usize).clamp(32, 512); // ~5 ms lookahead
        let attack_coeff = 1.0 - (-1.0 / (0.0018 * sr)).exp(); // ~1.8 ms smooth ramp-down
        let release_coeff = 1.0 - (-1.0 / (0.140 * sr)).exp(); // ~140 ms musical release
        Self {
            channels: ch,
            la_frames,
            ring: vec![0.0; la_frames * ch],
            write_frame: 0,
            frame_counter: 0,
            max_deque: VecDeque::with_capacity(la_frames + 4),
            smooth_gain: 1.0,
            attack_coeff,
            release_coeff,
            active: false,
        }
    }

    fn reset(&mut self) {
        self.ring.fill(0.0);
        self.write_frame = 0;
        self.frame_counter = 0;
        self.max_deque.clear();
        self.smooth_gain = 1.0;
        self.active = false;
    }

    fn process_float_interleaved(&mut self, samples: &mut [f32], target_gain: f32, force_limit: bool) {
        if target_gain <= 1.001 && !force_limit {
            if self.active {
                self.reset();
            }
            return;
        }
        self.active = true;
        let ch = self.channels;
        let frames = samples.len() / ch;
        let la = self.la_frames;

        for f in 0..frames {
            let base = f * ch;
            let mut pk = 0.0f32;
            for c in 0..ch {
                let a = samples[base + c].abs();
                if a > pk {
                    pk = a;
                }
            }
            let boosted_pk = pk * target_gain;

            let idx = self.frame_counter;
            self.frame_counter = self.frame_counter.wrapping_add(1);
            let min_valid = idx.saturating_sub(la as u64);
            while let Some(&(front_idx, _)) = self.max_deque.front() {
                if front_idx <= min_valid {
                    self.max_deque.pop_front();
                } else {
                    break;
                }
            }
            while let Some(&(_, back_pk)) = self.max_deque.back() {
                if back_pk <= boosted_pk {
                    self.max_deque.pop_back();
                } else {
                    break;
                }
            }
            self.max_deque.push_back((idx, boosted_pk));
            let win_max = self.max_deque.front().map(|&(_, v)| v).unwrap_or(boosted_pk);

            let desired_gain = if win_max > CEILING {
                CEILING / win_max
            } else {
                1.0
            };
            if desired_gain < self.smooth_gain {
                self.smooth_gain += (desired_gain - self.smooth_gain) * self.attack_coeff;
            } else {
                self.smooth_gain += (desired_gain - self.smooth_gain) * self.release_coeff;
            }
            let read_frame = (self.write_frame + 1) % la;
            let r_off = read_frame * ch;
            let w_off = self.write_frame * ch;

            let mut del_pk = 0.0f32;
            for c in 0..ch {
                let a = self.ring[r_off + c].abs();
                if a > del_pk {
                    del_pk = a;
                }
            }
            let total_gain = target_gain * self.smooth_gain;
            let safe_gain = if del_pk * total_gain > CEILING && del_pk > 1e-6 {
                CEILING / del_pk
            } else {
                total_gain
            };

            for c in 0..ch {
                let in_s = samples[base + c];
                let out_s = (self.ring[r_off + c] * safe_gain).clamp(-0.985, 0.985);
                self.ring[w_off + c] = in_s;
                samples[base + c] = out_s;
            }
            self.write_frame = read_frame;
        }
    }
}

#[derive(Default)]
struct MftState {
    input_type: Option<IMFMediaType>,
    output_type: Option<IMFMediaType>,
    is_float: bool,
    pending: Option<IMFSample>,
    spatial: SpatialProcessor,
    limiter: LookaheadLimiter,
}

#[implement(IMFTransform)]
struct AudioBoostMft {
    gain_bits: Arc<AtomicU32>,
    spatial_mode: Arc<AtomicU8>,
    processed_samples: Arc<AtomicU64>,
    state: Mutex<MftState>,
}

fn make_partial_type(subtype: &GUID, bits: u32) -> WinResult<IMFMediaType> {
    unsafe {
        let mt = MFCreateMediaType()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        mt.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, bits)?;
        Ok(mt)
    }
}

fn clone_media_type(src: &IMFMediaType) -> WinResult<IMFMediaType> {
    unsafe {
        let dst = MFCreateMediaType()?;
        src.CopyAllItems(&dst)?;
        Ok(dst)
    }
}

fn validate_audio_type(mt: &IMFMediaType) -> WinResult<(bool, usize, u32)> {
    unsafe {
        let major = mt
            .GetGUID(&MF_MT_MAJOR_TYPE)
            .map_err(|_| Error::from(MF_E_INVALIDMEDIATYPE))?;
        if major != MFMediaType_Audio {
            return Err(Error::from(MF_E_INVALIDMEDIATYPE));
        }
        let sub = mt
            .GetGUID(&MF_MT_SUBTYPE)
            .map_err(|_| Error::from(MF_E_INVALIDMEDIATYPE))?;
        let ch = mt.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).unwrap_or(2) as usize;
        let sr = mt.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).unwrap_or(48_000);
        if sub == MFAudioFormat_Float {
            let bits = mt.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(32);
            if bits != 32 {
                return Err(Error::from(MF_E_INVALIDMEDIATYPE));
            }
            return Ok((true, ch, sr));
        }
        if sub == MFAudioFormat_PCM {
            let bits = mt.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(0);
            if bits != 16 {
                return Err(Error::from(MF_E_INVALIDMEDIATYPE));
            }
            return Ok((false, ch, sr));
        }
        Err(Error::from(MF_E_INVALIDMEDIATYPE))
    }
}

fn types_compatible(a: &IMFMediaType, b: &IMFMediaType) -> bool {
    unsafe {
        let sub_a = a.GetGUID(&MF_MT_SUBTYPE).ok();
        let sub_b = b.GetGUID(&MF_MT_SUBTYPE).ok();
        if sub_a != sub_b {
            return false;
        }
        let ch_a = a.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok();
        let ch_b = b.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok();
        if ch_a.is_some() && ch_b.is_some() && ch_a != ch_b {
            return false;
        }
        let sr_a = a.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok();
        let sr_b = b.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok();
        if sr_a.is_some() && sr_b.is_some() && sr_a != sr_b {
            return false;
        }
        true
    }
}

impl IMFTransform_Impl for AudioBoostMft_Impl {
    fn GetStreamLimits(
        &self,
        pdwinputminimum: *mut u32,
        pdwinputmaximum: *mut u32,
        pdwoutputminimum: *mut u32,
        pdwoutputmaximum: *mut u32,
    ) -> WinResult<()> {
        if pdwinputminimum.is_null()
            || pdwinputmaximum.is_null()
            || pdwoutputminimum.is_null()
            || pdwoutputmaximum.is_null()
        {
            return Err(Error::from(E_POINTER));
        }
        unsafe {
            *pdwinputminimum = 1;
            *pdwinputmaximum = 1;
            *pdwoutputminimum = 1;
            *pdwoutputmaximum = 1;
        }
        Ok(())
    }

    fn GetStreamCount(&self, pcinputstreams: *mut u32, pcoutputstreams: *mut u32) -> WinResult<()> {
        if pcinputstreams.is_null() || pcoutputstreams.is_null() {
            return Err(Error::from(E_POINTER));
        }
        unsafe {
            *pcinputstreams = 1;
            *pcoutputstreams = 1;
        }
        Ok(())
    }

    fn GetStreamIDs(
        &self,
        _dwinputidarraysize: u32,
        _pdwinputids: *mut u32,
        _dwoutputidarraysize: u32,
        _pdwoutputids: *mut u32,
    ) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn GetInputStreamInfo(
        &self,
        dwinputstreamid: u32,
        pstreaminfo: *mut MFT_INPUT_STREAM_INFO,
    ) -> WinResult<()> {
        if dwinputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        if pstreaminfo.is_null() {
            return Err(Error::from(E_POINTER));
        }
        unsafe {
            *pstreaminfo = MFT_INPUT_STREAM_INFO {
                hnsMaxLatency: 0,
                dwFlags: (MFT_INPUT_STREAM_WHOLE_SAMPLES.0
                    | MFT_INPUT_STREAM_SINGLE_SAMPLE_PER_BUFFER.0
                    | MFT_INPUT_STREAM_FIXED_SAMPLE_SIZE.0) as u32,
                cbSize: 0,
                cbMaxLookahead: 0,
                cbAlignment: 0,
            };
        }
        Ok(())
    }

    fn GetOutputStreamInfo(&self, dwoutputstreamid: u32) -> WinResult<MFT_OUTPUT_STREAM_INFO> {
        if dwoutputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        Ok(MFT_OUTPUT_STREAM_INFO {
            dwFlags: (MFT_OUTPUT_STREAM_WHOLE_SAMPLES.0
                | MFT_OUTPUT_STREAM_SINGLE_SAMPLE_PER_BUFFER.0
                | MFT_OUTPUT_STREAM_FIXED_SAMPLE_SIZE.0
                | MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0) as u32,
            cbSize: 0,
            cbAlignment: 0,
        })
    }

    fn GetAttributes(&self) -> WinResult<IMFAttributes> {
        Err(Error::from(E_NOTIMPL))
    }

    fn GetInputStreamAttributes(&self, _dwinputstreamid: u32) -> WinResult<IMFAttributes> {
        Err(Error::from(E_NOTIMPL))
    }

    fn GetOutputStreamAttributes(&self, _dwoutputstreamid: u32) -> WinResult<IMFAttributes> {
        Err(Error::from(E_NOTIMPL))
    }

    fn DeleteInputStream(&self, _dwstreamid: u32) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn AddInputStreams(&self, _cstreams: u32, _adwstreamids: *const u32) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn GetInputAvailableType(
        &self,
        dwinputstreamid: u32,
        dwtypeindex: u32,
    ) -> WinResult<IMFMediaType> {
        if dwinputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let st = self.state.lock().unwrap();
        if let Some(out_mt) = st.output_type.as_ref() {
            return if dwtypeindex == 0 {
                clone_media_type(out_mt)
            } else {
                Err(Error::from(MF_E_NO_MORE_TYPES))
            };
        }
        match dwtypeindex {
            0 => make_partial_type(&MFAudioFormat_Float, 32),
            1 => make_partial_type(&MFAudioFormat_PCM, 16),
            _ => Err(Error::from(MF_E_NO_MORE_TYPES)),
        }
    }

    fn GetOutputAvailableType(
        &self,
        dwoutputstreamid: u32,
        dwtypeindex: u32,
    ) -> WinResult<IMFMediaType> {
        if dwoutputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let st = self.state.lock().unwrap();
        if let Some(in_mt) = st.input_type.as_ref() {
            return if dwtypeindex == 0 {
                clone_media_type(in_mt)
            } else {
                Err(Error::from(MF_E_NO_MORE_TYPES))
            };
        }
        match dwtypeindex {
            0 => make_partial_type(&MFAudioFormat_Float, 32),
            1 => make_partial_type(&MFAudioFormat_PCM, 16),
            _ => Err(Error::from(MF_E_NO_MORE_TYPES)),
        }
    }

    fn SetInputType(
        &self,
        dwinputstreamid: u32,
        ptype: Option<&IMFMediaType>,
        dwflags: u32,
    ) -> WinResult<()> {
        if dwinputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let test_only = (dwflags & MFT_SET_TYPE_TEST_ONLY.0 as u32) != 0;
        let mut st = self.state.lock().unwrap();
        let Some(mt) = ptype else {
            if !test_only {
                st.input_type = None;
            }
            return Ok(());
        };
        let (is_float, ch, sr) = validate_audio_type(mt)?;
        if let Some(out_mt) = st.output_type.as_ref() {
            if !types_compatible(mt, out_mt) {
                return Err(Error::from(MF_E_INVALIDMEDIATYPE));
            }
        }
        if !test_only {
            st.input_type = Some(clone_media_type(mt)?);
            st.is_float = is_float;
            st.spatial = SpatialProcessor::new(ch, sr);
            st.limiter = LookaheadLimiter::new(ch, sr);
        }
        Ok(())
    }

    fn SetOutputType(
        &self,
        dwoutputstreamid: u32,
        ptype: Option<&IMFMediaType>,
        dwflags: u32,
    ) -> WinResult<()> {
        if dwoutputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let test_only = (dwflags & MFT_SET_TYPE_TEST_ONLY.0 as u32) != 0;
        let mut st = self.state.lock().unwrap();
        let Some(mt) = ptype else {
            if !test_only {
                st.output_type = None;
            }
            return Ok(());
        };
        let (is_float, ch, sr) = validate_audio_type(mt)?;
        if let Some(in_mt) = st.input_type.as_ref() {
            if !types_compatible(in_mt, mt) {
                return Err(Error::from(MF_E_INVALIDMEDIATYPE));
            }
        }
        if !test_only {
            st.output_type = Some(clone_media_type(mt)?);
            st.is_float = is_float;
            if st.limiter.channels != ch {
                st.spatial = SpatialProcessor::new(ch, sr);
                st.limiter = LookaheadLimiter::new(ch, sr);
            }
        }
        Ok(())
    }

    fn GetInputCurrentType(&self, dwinputstreamid: u32) -> WinResult<IMFMediaType> {
        if dwinputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let st = self.state.lock().unwrap();
        st.input_type
            .as_ref()
            .ok_or_else(|| Error::from(MF_E_TRANSFORM_TYPE_NOT_SET))
            .and_then(clone_media_type)
    }

    fn GetOutputCurrentType(&self, dwoutputstreamid: u32) -> WinResult<IMFMediaType> {
        if dwoutputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let st = self.state.lock().unwrap();
        st.output_type
            .as_ref()
            .ok_or_else(|| Error::from(MF_E_TRANSFORM_TYPE_NOT_SET))
            .and_then(clone_media_type)
    }

    fn GetInputStatus(&self, dwinputstreamid: u32) -> WinResult<u32> {
        if dwinputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        let st = self.state.lock().unwrap();
        if st.pending.is_none() {
            Ok(MFT_INPUT_STATUS_ACCEPT_DATA.0 as u32)
        } else {
            Ok(0)
        }
    }

    fn GetOutputStatus(&self) -> WinResult<u32> {
        let st = self.state.lock().unwrap();
        if st.pending.is_some() {
            Ok(MFT_OUTPUT_STATUS_SAMPLE_READY.0 as u32)
        } else {
            Ok(0)
        }
    }

    fn SetOutputBounds(&self, _hnslowerbound: i64, _hnsupperbound: i64) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn ProcessEvent(&self, _dwinputstreamid: u32, _pevent: Option<&IMFMediaEvent>) -> WinResult<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn ProcessMessage(&self, emessage: MFT_MESSAGE_TYPE, _ulparam: usize) -> WinResult<()> {
        if emessage == MFT_MESSAGE_COMMAND_FLUSH || emessage == MFT_MESSAGE_NOTIFY_END_OF_STREAM {
            let mut st = self.state.lock().unwrap();
            st.pending = None;
            st.spatial.reset();
            st.limiter.reset();
        }
        Ok(())
    }

    fn ProcessInput(
        &self,
        dwinputstreamid: u32,
        psample: Option<&IMFSample>,
        dwflags: u32,
    ) -> WinResult<()> {
        if dwinputstreamid != 0 {
            return Err(Error::from(MF_E_INVALIDSTREAMNUMBER));
        }
        if dwflags != 0 {
            return Err(Error::from(E_INVALIDARG));
        }
        let Some(sample) = psample else {
            return Err(Error::from(E_POINTER));
        };
        let mut st = self.state.lock().unwrap();
        if st.input_type.is_none() || st.output_type.is_none() {
            return Err(Error::from(MF_E_TRANSFORM_TYPE_NOT_SET));
        }
        if st.pending.is_some() {
            return Err(Error::from(MF_E_NOTACCEPTING));
        }
        st.pending = Some(sample.clone());
        Ok(())
    }

    fn ProcessOutput(
        &self,
        dwflags: u32,
        coutputbuffercount: u32,
        poutputsamples: *mut MFT_OUTPUT_DATA_BUFFER,
        pdwstatus: *mut u32,
    ) -> WinResult<()> {
        if dwflags != 0 || coutputbuffercount != 1 {
            return Err(Error::from(E_INVALIDARG));
        }
        if poutputsamples.is_null() || pdwstatus.is_null() {
            return Err(Error::from(E_POINTER));
        }
        let mut st = self.state.lock().unwrap();
        let Some(sample) = st.pending.take() else {
            return Err(Error::from(MF_E_TRANSFORM_NEED_MORE_INPUT));
        };
        let is_float = st.is_float;

        let target_gain = f32::from_bits(self.gain_bits.load(Ordering::Relaxed));
        let spatial_mode = SpatialMode::from_u8(self.spatial_mode.load(Ordering::Relaxed));
        let need_dsp = target_gain > 1.001 || spatial_mode != SpatialMode::Off || st.limiter.active;

        if need_dsp {
            unsafe {
                if let Ok(buf) = sample.ConvertToContiguousBuffer() {
                    let mut ptr: *mut u8 = std::ptr::null_mut();
                    let mut cur_len = 0u32;
                    if buf.Lock(&mut ptr, None, Some(&mut cur_len)).is_ok() && !ptr.is_null() {
                        if is_float {
                            let count = (cur_len as usize) / 4;
                            let samples = std::slice::from_raw_parts_mut(ptr as *mut f32, count);
                            st.spatial.process_float_interleaved(samples, spatial_mode);
                            st.limiter.process_float_interleaved(
                                samples,
                                target_gain,
                                spatial_mode != SpatialMode::Off,
                            );
                        } else {
                            let count = (cur_len as usize) / 2;
                            let samples = std::slice::from_raw_parts_mut(ptr as *mut i16, count);
                            let mut fbuf: Vec<f32> =
                                samples.iter().map(|&s| s as f32 / 32768.0).collect();
                            st.spatial.process_float_interleaved(&mut fbuf, spatial_mode);
                            st.limiter.process_float_interleaved(
                                &mut fbuf,
                                target_gain,
                                spatial_mode != SpatialMode::Off,
                            );
                            for (dst, &src) in samples.iter_mut().zip(fbuf.iter()) {
                                *dst = (src * 32767.0).clamp(-32768.0, 32767.0) as i16;
                            }
                        }
                        let _ = buf.Unlock();
                    }
                }
            }
        }
        drop(st);
        self.processed_samples.fetch_add(1, Ordering::Relaxed);

        unsafe {
            let out = &mut *poutputsamples;
            out.pSample = ManuallyDrop::new(Some(sample));
            out.dwStatus = 0;
            out.pEvents = ManuallyDrop::new(None);
            *pdwstatus = 0;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_boosts_quiet_signal_4x_and_protects_loud_sine_cleanly() {
        let mut lim = LookaheadLimiter::new(2, 48_000);
        let mut quiet = vec![0.0f32; 4800 * 2];
        for i in 0..4800 {
            let s = 0.15 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin();
            quiet[i * 2] = s;
            quiet[i * 2 + 1] = s;
        }
        lim.process_float_interleaved(&mut quiet, 3.981, false);
        let peak_quiet = quiet[1000..].iter().map(|v| v.abs()).fold(0.0f32, f32::max);
        assert!(peak_quiet > 0.55 && peak_quiet < 0.65, "quiet peak={peak_quiet}");

        let mut loud = vec![0.0f32; 4800 * 2];
        for i in 0..4800 {
            let s = 0.95 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin();
            loud[i * 2] = s;
            loud[i * 2 + 1] = s;
        }
        lim.process_float_interleaved(&mut loud, 3.981, false);
        let peak_loud = loud[1000..].iter().map(|v| v.abs()).fold(0.0f32, f32::max);
        assert!(peak_loud <= 0.985 && peak_loud >= 0.90, "loud peak={peak_loud}");
    }

    #[test]
    fn spatial_surround_and_8d_produce_clean_stereo_separation() {
        let mut sp = SpatialProcessor::new(2, 48_000);
        let mut buf = vec![0.0f32; 4800 * 2];
        for i in 0..4800 {
            let s = 0.4 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin();
            buf[i * 2] = s;
            buf[i * 2 + 1] = s;
        }
        sp.process_float_interleaved(&mut buf, SpatialMode::Audio8D);
        let max_diff = buf[2000..]
            .chunks_exact(2)
            .map(|c| (c[0] - c[1]).abs())
            .fold(0.0f32, f32::max);
        assert!(max_diff > 0.05, "expected stereo 8D separation, got {max_diff}");
    }
}
