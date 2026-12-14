//! Playback: Symphonia decodes (FLAC, ALAC, MP3, AAC, Vorbis, WAV, AIFF…), Rubato resamples
//! to the output device's rate, cpal plays through WASAPI. One decoder thread per song;
//! the output stream lives on its own thread and is rebuilt when the default device changes.
//!
//! Samples leave through a queue of interleaved stereo f32 at the device rate. The output
//! callback counts what it actually played (the clock) and copies it to the visualizer tap,
//! so the picture follows what you hear.

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::{Condvar, Mutex};
use rubato::{FftFixedIn, Resampler};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

use crate::jobs::Wake;
use crate::viz::Tap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Idle,
    Loading,
    Playing,
    Paused,
    Error,
}

/// What to play.
#[derive(Clone, Debug)]
pub enum Source {
    File(PathBuf),
    Url(String),
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub status: Status,
    pub position: f64,
    pub duration: f64,
    pub format: Option<String>,
    pub error: Option<String>,
    /// Bumped every time a song plays to its end (the UI moves on).
    pub ended: u64,
    pub device: Option<String>,
}

struct State {
    status: Status,
    duration: f64,
    format: Option<String>,
    error: Option<String>,
    ended: u64,
    device: Option<String>,
}

struct Shared {
    queue: Mutex<VecDeque<f32>>,
    out_rate: AtomicU32,
    paused: AtomicBool,
    volume: AtomicU32,
    epoch: AtomicU64,
    played: AtomicU64,
    base: Mutex<f64>,
    decoder_done: AtomicBool,
    seek_req: Mutex<Option<f64>>,
    stream_error: AtomicBool,
    /// Callbacks that found the queue empty mid-song (logged per song).
    underruns: AtomicU64,
    /// Equalizer settings (bumped `eq_ver` tells the callback to pick them up).
    eq: Mutex<crate::dsp::Config>,
    eq_ver: AtomicU64,
    /// ReplayGain for the playing song, linear (f32 bits).
    track_gain: AtomicU32,
    state: Mutex<State>,
    tap: Arc<Tap>,
    wake: Wake,
}

pub struct Player {
    s: Arc<Shared>,
    http: ureq::Agent,
}

/// Two seconds decoded ahead: rides out a slow disk, a OneDrive file being fetched, or a busy PC.
const QUEUE_SECS: f64 = 2.0;

impl Player {
    pub fn new(tap: Arc<Tap>, wake: Wake) -> Self {
        let s = Arc::new(Shared {
            queue: Mutex::new(VecDeque::with_capacity(48_000 * 2)),
            out_rate: AtomicU32::new(48_000),
            paused: AtomicBool::new(true),
            volume: AtomicU32::new(0.8f32.to_bits()),
            epoch: AtomicU64::new(0),
            played: AtomicU64::new(0),
            base: Mutex::new(0.0),
            decoder_done: AtomicBool::new(true),
            seek_req: Mutex::new(None),
            stream_error: AtomicBool::new(false),
            underruns: AtomicU64::new(0),
            eq: Mutex::new(crate::dsp::Config::default()),
            eq_ver: AtomicU64::new(0),
            track_gain: AtomicU32::new(1.0f32.to_bits()),
            state: Mutex::new(State { status: Status::Idle, duration: 0.0, format: None, error: None, ended: 0, device: None }),
            tap,
            wake,
        });
        let out = s.clone();
        thread::Builder::new().name("aura-output".into()).spawn(move || output_thread(out)).expect("output thread");
        Self { s, http: crate::api::agent(Some(Duration::from_secs(60 * 30))) }
    }

    /// Starts a song. `duration_hint` (seconds) is used until the file says otherwise.
    pub fn load(&self, src: Source, start: f64, autoplay: bool, duration_hint: f64) {
        let epoch = self.s.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        self.s.queue.lock().clear();
        self.s.played.store(0, Ordering::SeqCst);
        *self.s.base.lock() = start.max(0.0);
        *self.s.seek_req.lock() = None;
        self.s.decoder_done.store(false, Ordering::SeqCst);
        self.s.paused.store(!autoplay, Ordering::SeqCst);
        {
            let mut st = self.s.state.lock();
            st.status = Status::Loading;
            st.duration = duration_hint;
            st.format = None;
            st.error = None;
        }
        let s = self.s.clone();
        let http = self.http.clone();
        thread::Builder::new()
            .name("aura-decode".into())
            .spawn(move || {
                if let Err(e) = decode(&s, epoch, src, start, &http) {
                    if s.epoch.load(Ordering::SeqCst) == epoch {
                        let mut st = s.state.lock();
                        st.status = Status::Error;
                        st.error = Some(e);
                        s.decoder_done.store(true, Ordering::SeqCst);
                    }
                }
                s.wake.wake();
            })
            .expect("decoder thread");
    }

    pub fn play(&self) {
        self.s.paused.store(false, Ordering::SeqCst);
        let mut st = self.s.state.lock();
        if st.status == Status::Paused {
            st.status = Status::Playing;
        }
    }
    pub fn pause(&self) {
        self.s.paused.store(true, Ordering::SeqCst);
        let mut st = self.s.state.lock();
        if st.status == Status::Playing {
            st.status = Status::Paused;
        }
    }
    pub fn is_paused(&self) -> bool {
        self.s.paused.load(Ordering::SeqCst)
    }
    pub fn stop(&self) {
        self.s.epoch.fetch_add(1, Ordering::SeqCst);
        self.s.queue.lock().clear();
        self.s.paused.store(true, Ordering::SeqCst);
        self.s.decoder_done.store(true, Ordering::SeqCst);
        self.s.state.lock().status = Status::Idle;
    }
    pub fn seek(&self, t: f64) {
        let t = t.max(0.0);
        *self.s.seek_req.lock() = Some(t);
        self.s.queue.lock().clear();
        self.s.played.store(0, Ordering::SeqCst);
        *self.s.base.lock() = t;
        self.s.decoder_done.store(false, Ordering::SeqCst);
    }
    /// Equalizer, applied live.
    pub fn set_eq(&self, cfg: crate::dsp::Config) {
        *self.s.eq.lock() = cfg;
        self.s.eq_ver.fetch_add(1, Ordering::SeqCst);
    }

    /// ReplayGain for the song that's playing (dB).
    pub fn set_track_gain_db(&self, db: f64) {
        let g = 10f64.powf(db.clamp(-30.0, 15.0) / 20.0) as f32;
        self.s.track_gain.store(g.to_bits(), Ordering::SeqCst);
    }

    pub fn set_volume(&self, v: f32) {
        self.s.volume.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    /// Current state; also notices a song that played to its end.
    pub fn snapshot(&self) -> Snapshot {
        let rate = self.s.out_rate.load(Ordering::Relaxed).max(1) as f64;
        let pos = *self.s.base.lock() + self.s.played.load(Ordering::Relaxed) as f64 / rate;
        let mut st = self.s.state.lock();
        if self.s.decoder_done.load(Ordering::SeqCst) && matches!(st.status, Status::Playing) && self.s.queue.lock().len() < 2 && self.s.seek_req.lock().is_none() {
            st.status = Status::Idle;
            st.ended += 1;
        }
        Snapshot {
            status: st.status,
            position: if st.duration > 0.0 { pos.min(st.duration) } else { pos },
            duration: st.duration,
            format: st.format.clone(),
            error: st.error.clone(),
            ended: st.ended,
            device: st.device.clone(),
        }
    }
}

/* ───────────── Output ───────────── */

fn output_thread(s: Arc<Shared>) {
    let mut last_err = String::new();
    loop {
        match open_output(&s) {
            Ok(stream) => {
                s.stream_error.store(false, Ordering::SeqCst);
                last_err.clear();
                let dev_name = default_device_name();
                crate::log::line(format!("output opened: {}", s.state.lock().device.clone().unwrap_or_default()));
                // Watch for device errors and default-device changes (Bluetooth / USB DAC plugged in…).
                // A name lookup that fails for a moment is ignored; only a real, different device
                // (seen twice in a row) or a stream error rebuilds the stream.
                let mut changed = 0;
                loop {
                    thread::sleep(Duration::from_millis(1500));
                    if s.stream_error.load(Ordering::SeqCst) {
                        crate::log::line("output stream error; reopening");
                        break;
                    }
                    match default_device_name() {
                        Some(n) if Some(&n) != dev_name.as_ref() => {
                            changed += 1;
                            if changed >= 2 {
                                crate::log::line(format!("default output changed to {n}; reopening"));
                                break;
                            }
                        }
                        _ => changed = 0,
                    }
                }
                drop(stream);
            }
            Err(e) => {
                if e != last_err {
                    crate::log::line(format!("no output: {e}"));
                    last_err = e.clone();
                }
                s.state.lock().device = Some(format!("No output: {e}"));
                thread::sleep(Duration::from_secs(2));
            }
        }
    }
}

fn default_device_name() -> Option<String> {
    cpal::default_host().default_output_device().and_then(|d| d.name().ok())
}

fn open_output(s: &Arc<Shared>) -> Result<cpal::Stream, String> {
    let host = cpal::default_host();
    let device = host.default_output_device().ok_or("no output device")?;
    let cfg = device.default_output_config().map_err(|e| e.to_string())?;
    let fmt = cfg.sample_format();
    let config: cpal::StreamConfig = cfg.into();
    s.out_rate.store(config.sample_rate.0, Ordering::SeqCst);
    s.state.lock().device = Some(format!("{} · {} kHz", device.name().unwrap_or_else(|_| "Speakers".into()), config.sample_rate.0 as f32 / 1000.0));
    let stream = match fmt {
        cpal::SampleFormat::F32 => build::<f32>(&device, &config, s.clone()),
        cpal::SampleFormat::I16 => build::<i16>(&device, &config, s.clone()),
        cpal::SampleFormat::U16 => build::<u16>(&device, &config, s.clone()),
        cpal::SampleFormat::I32 => build::<i32>(&device, &config, s.clone()),
        other => return Err(format!("unsupported output format {other:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

fn build<T: cpal::SizedSample + cpal::FromSample<f32>>(device: &cpal::Device, config: &cpal::StreamConfig, s: Arc<Shared>) -> Result<cpal::Stream, String> {
    let ch = config.channels as usize;
    let err_s = s.clone();
    let mut mono = Vec::<f32>::with_capacity(4096);
    let mut eq = crate::dsp::Chain::new();
    let mut eq_seen = u64::MAX;
    let rate = config.sample_rate.0 as f64;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let frames = data.len() / ch.max(1);
                let silence = T::from_sample(0.0f32);
                if s.paused.load(Ordering::Relaxed) {
                    data.iter_mut().for_each(|x| *x = silence);
                    return;
                }
                let v = f32::from_bits(s.volume.load(Ordering::Relaxed));
                let gain = v * v; // perceptual curve
                let tg = f32::from_bits(s.track_gain.load(Ordering::Relaxed));
                let ver = s.eq_ver.load(Ordering::Relaxed);
                if ver != eq_seen {
                    eq_seen = ver;
                    eq.update(&s.eq.lock(), rate);
                }
                let mut played = 0u64;
                mono.clear();
                mono.reserve(frames);
                // Everyone else holds this lock for microseconds; waiting for it is far better than
                // dropping a whole buffer to silence (that was audible as gaps).
                {
                    let mut q = s.queue.lock();
                    {
                        for f in 0..frames {
                            let o = f * ch;
                            if q.len() >= 2 {
                                let l = q.pop_front().unwrap_or(0.0) * tg;
                                let r = q.pop_front().unwrap_or(0.0) * tg;
                                let (l, r) = eq.process(l, r);
                                if ch == 1 {
                                    data[o] = T::from_sample((l + r) * 0.5 * gain);
                                } else {
                                    data[o] = T::from_sample(l * gain);
                                    data[o + 1] = T::from_sample(r * gain);
                                    for c in 2..ch {
                                        data[o + c] = silence;
                                    }
                                }
                                mono.push((l + r) * 0.5);
                                played += 1;
                            } else {
                                for c in 0..ch {
                                    data[o + c] = silence;
                                }
                                if f == 0 && !s.decoder_done.load(Ordering::Relaxed) {
                                    s.underruns.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                }
                if played > 0 {
                    s.played.fetch_add(played, Ordering::Relaxed);
                    s.tap.push(&mono, s.out_rate.load(Ordering::Relaxed));
                }
            },
            move |e| {
                crate::log::line(format!("output stream error: {e}"));
                err_s.stream_error.store(true, Ordering::SeqCst);
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/* ───────────── Decoding ───────────── */

fn decode(s: &Arc<Shared>, epoch: u64, src: Source, start: f64, http: &ureq::Agent) -> Result<(), String> {
    let alive = || s.epoch.load(Ordering::SeqCst) == epoch;
    let mut hint = Hint::new();
    let src_name = match &src {
        Source::File(p) => p.display().to_string(),
        Source::Url(u) => u.clone(),
    };
    let media: Box<dyn MediaSource> = match &src {
        Source::File(p) => {
            if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                hint.with_extension(ext);
            }
            Box::new(std::fs::File::open(p).map_err(|e| format!("Can't open the file: {e}"))?)
        }
        Source::Url(u) => {
            let (src, mime) = HttpSource::open(http, u, s.clone(), epoch)?;
            if let Some(m) = mime {
                hint.mime_type(&m);
            }
            if let Some(ext) = u.split('?').next().and_then(|p| p.rsplit('.').next()).filter(|e| e.len() <= 4) {
                hint.with_extension(ext);
            }
            Box::new(src)
        }
    };
    let mss = MediaSourceStream::new(media, MediaSourceStreamOptions { buffer_len: 256 * 1024 });
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
        .map_err(|e| format!("Unsupported or damaged file: {e}"))?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or("No audio in this file")?.clone();
    let tid = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(|e| format!("Can't decode this file: {e}"))?;
    let in_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    {
        let mut st = s.state.lock();
        if let (Some(n), Some(r)) = (track.codec_params.n_frames, track.codec_params.sample_rate) {
            st.duration = n as f64 / r as f64;
        }
        let codec = symphonia::default::get_codecs().get_codec(track.codec_params.codec).map(|d| d.short_name.to_uppercase()).unwrap_or_default();
        let khz = if in_rate % 1000 == 0 { format!("{}", in_rate / 1000) } else { format!("{:.1}", in_rate as f32 / 1000.0) };
        st.format = Some(match track.codec_params.bits_per_sample {
            Some(b) => format!("{codec} {b}/{khz}"),
            None => format!("{codec} {khz} kHz"),
        });
    }
    if start > 0.5 {
        let _ = format.seek(SeekMode::Accurate, SeekTo::Time { time: to_time(start), track_id: Some(tid) });
        decoder.reset();
    }

    let mut rs = Rs::new(in_rate, s.out_rate.load(Ordering::SeqCst));
    let mut started = false;
    let mut read_errors = 0u32;
    s.underruns.store(0, Ordering::Relaxed);
    crate::log::line(format!("playing {src_name} → {} at {} Hz out", s.state.lock().format.clone().unwrap_or_default(), s.out_rate.load(Ordering::SeqCst)));
    loop {
        if !alive() {
            return Ok(());
        }
        // Seek?
        if let Some(t) = s.seek_req.lock().take() {
            let _ = format.seek(SeekMode::Accurate, SeekTo::Time { time: to_time(t), track_id: Some(tid) });
            decoder.reset();
            rs.reset();
            s.queue.lock().clear();
            s.played.store(0, Ordering::SeqCst);
            *s.base.lock() = t;
        }
        // The device rate can change (new default device).
        let out_rate = s.out_rate.load(Ordering::SeqCst);
        if out_rate != rs.out_rate {
            rs = Rs::new(in_rate, out_rate);
        }
        // Back-pressure: keep about a second queued.
        let cap = (out_rate as f64 * 2.0 * QUEUE_SECS) as usize;
        if s.queue.lock().len() > cap {
            thread::sleep(Duration::from_millis(8));
            continue;
        }
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                if !alive() {
                    return Ok(());
                }
                let tail = rs.flush();
                push(s, epoch, &tail);
                let at = *s.base.lock() + (s.played.load(Ordering::SeqCst) as f64 + s.queue.lock().len() as f64 / 2.0) / out_rate.max(1) as f64;
                crate::log::line(format!("end of file at {at:.1}s (duration {:.1}s), {} underruns", s.state.lock().duration, s.underruns.load(Ordering::Relaxed)));
                s.decoder_done.store(true, Ordering::SeqCst);
                s.wake.wake();
                // Stay alive for a seek back into the song.
                while alive() {
                    if s.seek_req.lock().is_some() {
                        s.decoder_done.store(false, Ordering::SeqCst);
                        break;
                    }
                    thread::sleep(Duration::from_millis(30));
                }
                if !alive() {
                    return Ok(());
                }
                continue;
            }
            Err(SymError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(e) => {
                if !alive() {
                    return Ok(());
                }
                // A damaged frame or a hiccup reading the file: skip ahead rather than stop.
                read_errors += 1;
                crate::log::line(format!("read error #{read_errors}: {e}"));
                if read_errors > 50 {
                    return Err(format!("Playback stopped: {e}"));
                }
                thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        read_errors = 0;
        if packet.track_id() != tid {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(SymError::DecodeError(e)) => {
                crate::log::line(format!("skipped a damaged frame: {e}"));
                continue;
            }
            Err(e) => return Err(format!("Decoding failed: {e}")),
        };
        let spec = *buf.spec();
        let mut sb = SampleBuffer::<f32>::new(buf.capacity() as u64, spec);
        sb.copy_interleaved_ref(buf);
        let stereo = to_stereo(sb.samples(), spec.channels.count());
        let out = rs.process(&stereo);
        push(s, epoch, &out);
        if !started && !out.is_empty() {
            started = true;
            let mut st = s.state.lock();
            if st.status == Status::Loading {
                st.status = if s.paused.load(Ordering::SeqCst) { Status::Paused } else { Status::Playing };
            }
            s.wake.wake();
        }
    }
}

fn to_time(t: f64) -> Time {
    Time::new(t.trunc() as u64, t.fract())
}

fn push(s: &Shared, epoch: u64, samples: &[f32]) {
    if samples.is_empty() || s.epoch.load(Ordering::SeqCst) != epoch {
        return;
    }
    s.queue.lock().extend(samples.iter().copied());
}

/// Interleaved N channels → interleaved stereo. 5.1 / 7.1 use the ITU downmix.
pub fn to_stereo(x: &[f32], ch: usize) -> Vec<f32> {
    match ch {
        0 => vec![],
        1 => x.iter().flat_map(|&v| [v, v]).collect(),
        2 => x.to_vec(),
        _ => {
            let frames = x.len() / ch;
            let mut out = Vec::with_capacity(frames * 2);
            let c = std::f32::consts::FRAC_1_SQRT_2;
            for f in 0..frames {
                let s = &x[f * ch..f * ch + ch];
                let (l, r) = if ch >= 6 {
                    // FL FR FC LFE BL BR [SL SR]
                    let (sl, sr) = if ch >= 8 { (s[6], s[7]) } else { (0.0, 0.0) };
                    let norm = 1.0 / (1.0 + c + c + if ch >= 8 { c } else { 0.0 });
                    ((s[0] + c * s[2] + c * s[4] + c * sl) * norm, (s[1] + c * s[2] + c * s[5] + c * sr) * norm)
                } else {
                    let (mut l, mut r) = (0.0, 0.0);
                    for (i, v) in s.iter().enumerate() {
                        if i % 2 == 0 { l += v } else { r += v }
                    }
                    (l / (ch as f32 / 2.0).ceil(), r / (ch as f32 / 2.0).floor().max(1.0))
                };
                out.push(l);
                out.push(r);
            }
            out
        }
    }
}

/// Stereo resampler (passes through when the rates match).
struct Rs {
    out_rate: u32,
    r: Option<FftFixedIn<f32>>,
    pending: [Vec<f32>; 2],
}

impl Rs {
    fn new(in_rate: u32, out_rate: u32) -> Self {
        let r = if in_rate == out_rate { None } else { FftFixedIn::<f32>::new(in_rate as usize, out_rate as usize, 1024, 2, 2).ok() };
        Self { out_rate, r, pending: [Vec::new(), Vec::new()] }
    }
    fn reset(&mut self) {
        if let Some(r) = &mut self.r {
            r.reset();
        }
        self.pending = [Vec::new(), Vec::new()];
    }
    fn process(&mut self, stereo: &[f32]) -> Vec<f32> {
        let Some(r) = &mut self.r else { return stereo.to_vec() };
        for f in stereo.chunks_exact(2) {
            self.pending[0].push(f[0]);
            self.pending[1].push(f[1]);
        }
        let mut out = Vec::new();
        loop {
            let need = r.input_frames_next();
            if self.pending[0].len() < need {
                break;
            }
            let chunk = [self.pending[0][..need].to_vec(), self.pending[1][..need].to_vec()];
            self.pending[0].drain(..need);
            self.pending[1].drain(..need);
            if let Ok(o) = r.process(&chunk, None) {
                interleave(&o, &mut out);
            }
        }
        out
    }
    fn flush(&mut self) -> Vec<f32> {
        let Some(r) = &mut self.r else { return vec![] };
        let mut out = Vec::new();
        if !self.pending[0].is_empty() {
            let chunk = [std::mem::take(&mut self.pending[0]), std::mem::take(&mut self.pending[1])];
            if let Ok(o) = r.process_partial(Some(&chunk), None) {
                interleave(&o, &mut out);
            }
        }
        out
    }
}

fn interleave(o: &[Vec<f32>], out: &mut Vec<f32>) {
    let n = o[0].len().min(o.get(1).map_or(0, Vec::len));
    out.reserve(n * 2);
    for i in 0..n {
        out.push(o[0][i]);
        out.push(o[1][i]);
    }
}

/* ───────────── Progressive HTTP source ───────────── */

struct HttpBuf {
    data: Vec<u8>,
    done: bool,
    error: Option<String>,
    total: Option<u64>,
}

/// Streams a URL into memory on a thread while Symphonia reads (and seeks) from it.
struct HttpSource {
    buf: Arc<(Mutex<HttpBuf>, Condvar)>,
    pos: u64,
    s: Arc<Shared>,
    epoch: u64,
}

impl HttpSource {
    fn open(agent: &ureq::Agent, url: &str, s: Arc<Shared>, epoch: u64) -> Result<(Self, Option<String>), String> {
        let res = agent.get(url).call().map_err(|e| format!("Couldn't start the stream: {e}"))?;
        let total = res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
        let mime = res.headers().get("content-type").and_then(|v| v.to_str().ok()).map(|v| v.split(';').next().unwrap_or(v).trim().to_owned());
        let buf = Arc::new((Mutex::new(HttpBuf { data: Vec::with_capacity(total.unwrap_or(8 << 20) as usize), done: false, error: None, total }), Condvar::new()));
        let b = buf.clone();
        let s2 = s.clone();
        thread::Builder::new()
            .name("aura-stream".into())
            .spawn(move || {
                let mut reader = res.into_body().into_reader();
                let mut chunk = vec![0u8; 64 * 1024];
                loop {
                    if s2.epoch.load(Ordering::SeqCst) != epoch {
                        break;
                    }
                    match reader.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            b.0.lock().data.extend_from_slice(&chunk[..n]);
                            b.1.notify_all();
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            b.0.lock().error = Some(e.to_string());
                            break;
                        }
                    }
                }
                let mut g = b.0.lock();
                g.done = true;
                if g.total.is_none() {
                    g.total = Some(g.data.len() as u64);
                }
                drop(g);
                b.1.notify_all();
            })
            .map_err(|e| e.to_string())?;
        Ok((Self { buf, pos: 0, s, epoch }, mime))
    }

    /// Waits until byte `upto` is downloaded (or the download ends).
    fn wait_for(&self, upto: u64) -> std::io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(40);
        let (m, cv) = &*self.buf;
        let mut g = m.lock();
        while (g.data.len() as u64) < upto && !g.done {
            if self.s.epoch.load(Ordering::SeqCst) != self.epoch {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "superseded"));
            }
            if Instant::now() > deadline {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the stream stalled"));
            }
            cv.wait_for(&mut g, Duration::from_millis(200));
        }
        if let Some(e) = &g.error
            && (g.data.len() as u64) < upto
        {
            return Err(std::io::Error::other(e.clone()));
        }
        Ok(())
    }
}

impl Read for HttpSource {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.wait_for(self.pos + 1)?;
        let g = self.buf.0.lock();
        let start = self.pos as usize;
        if start >= g.data.len() {
            return Ok(0);
        }
        let n = out.len().min(g.data.len() - start);
        out[..n].copy_from_slice(&g.data[start..start + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for HttpSource {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let new = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::Current(d) => self.pos as i64 + d,
            SeekFrom::End(d) => {
                let total = {
                    let g = self.buf.0.lock();
                    g.total
                };
                let total = match total {
                    Some(t) => t,
                    None => {
                        self.wait_for(u64::MAX)?;
                        self.buf.0.lock().data.len() as u64
                    }
                };
                total as i64 + d
            }
        };
        if new < 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.pos = new as u64;
        Ok(self.pos)
    }
}

impl MediaSource for HttpSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        self.buf.0.lock().total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes a whole file through the real pipeline (draining like a fast speaker) and returns
    /// the number of output frames at 48 kHz, plus the error if one happened.
    fn run_through(path: &str) -> (u64, Option<String>, f64) {
        let p = Player::new(Arc::new(Tap::default()), Wake::default());
        let s = p.s.clone();
        s.out_rate.store(48_000, Ordering::SeqCst);
        let epoch = s.epoch.fetch_add(1, Ordering::SeqCst) + 1;
        s.decoder_done.store(false, Ordering::SeqCst);
        let d = s.clone();
        let src = Source::File(std::path::PathBuf::from(path));
        let http = p.http.clone();
        let h = thread::spawn(move || decode(&d, epoch, src, 0.0, &http));
        let mut frames = 0u64;
        let t0 = std::time::Instant::now();
        loop {
            let n = { let mut q = s.queue.lock(); let n = q.len(); q.clear(); n };
            frames += n as u64 / 2;
            if s.decoder_done.load(Ordering::SeqCst) && s.queue.lock().is_empty() {
                break;
            }
            if h.is_finished() {
                break;
            }
            if t0.elapsed() > Duration::from_secs(240) {
                panic!("timed out");
            }
            thread::sleep(Duration::from_millis(1));
        }
        let dur = s.state.lock().duration;
        s.epoch.fetch_add(1, Ordering::SeqCst);
        let err = h.join().unwrap().err();
        (frames, err, dur)
    }

    #[test]
    #[ignore = "needs FLAC files in /tmp/flac (see docs)"]
    fn flac_plays_to_the_end() {
        let mut bad = vec![];
        for e in std::fs::read_dir(std::env::var("FLAC_DIR").unwrap_or("/tmp/flac".into())).unwrap() {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) != Some("flac") {
                continue;
            }
            let (frames, err, dur) = run_through(path.to_str().unwrap());
            let got = frames as f64 / 48_000.0;
            println!("{}: {got:.2}s of {dur:.2}s err={err:?}", path.display());
            if err.is_some() || (got - dur).abs() > 0.1 {
                bad.push(path);
            }
        }
        assert!(bad.is_empty(), "incomplete: {bad:?}");
    }

    #[test]
    fn stereo_passthrough_and_mono_dup() {
        assert_eq!(to_stereo(&[0.1, 0.2], 2), vec![0.1, 0.2]);
        assert_eq!(to_stereo(&[0.5], 1), vec![0.5, 0.5]);
    }

    #[test]
    fn surround_downmix_stays_in_range() {
        let frame = [1.0f32; 6];
        let s = to_stereo(&frame, 6);
        assert!(s[0] <= 1.0 && s[1] <= 1.0 && s[0] > 0.5);
    }

    #[test]
    fn resampler_changes_length_by_ratio() {
        let mut rs = Rs::new(44_100, 48_000);
        let input: Vec<f32> = (0..44_100 * 2).map(|i| ((i / 2) as f32 * 0.01).sin()).collect();
        let mut out = rs.process(&input);
        out.extend(rs.flush());
        let frames = out.len() / 2;
        assert!((frames as i64 - 48_000).abs() < 2_500, "got {frames}");
    }
}
