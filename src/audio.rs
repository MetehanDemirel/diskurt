//! Voice pipeline: WASAPI (cpal) capture -> 48 kHz -> gain -> RNNoise -> gate -> Opus -> UDP,
//! and UDP -> per-peer jitter buffer + Opus decode/PLC/FEC -> stereo mixer -> output device.

use crate::proto::*;
use crate::settings::Settings;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::{Mutex, RwLock};
use std::collections::{HashMap, VecDeque};
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const RATE: u32 = 48_000;

#[derive(Clone, Copy)]
pub enum Sfx {
    Join,
    Leave,
    Message,
    Mention,
    Mute,
    Unmute,
    Stream,
}

/// Live-tweakable parameters (applied without restarting the engine).
#[derive(Clone)]
pub struct LiveCfg {
    pub gain: f32,
    pub out_volume: f32,
    pub noise_suppression: bool,
    pub mode: String,
    pub threshold_db: f32,
    pub hold_ms: u32,
    pub ptt_key: u32,
    pub ptt_release_ms: u32,
    pub jitter_target: usize,
    pub jitter_max: usize,
    pub agc: bool,
    pub agc_target_db: f32,
    pub mute_key: u32,
    pub deafen_key: u32,
    pub sfx_volume: f32,
}

impl LiveCfg {
    pub fn from(s: &Settings) -> Self {
        Self {
            gain: s.input_volume.clamp(0.0, 2.0) * 10f32.powf(s.input_gain_db / 20.0),
            out_volume: s.output_volume,
            noise_suppression: s.noise_suppression,
            mode: s.input_mode.clone(),
            threshold_db: s.vad_threshold_db,
            hold_ms: s.vad_hold_ms,
            ptt_key: s.ptt_key,
            ptt_release_ms: s.ptt_release_ms,
            jitter_target: (s.jitter_target_ms as usize * RATE as usize / 1000).max(480),
            jitter_max: (s.jitter_max_ms as usize * RATE as usize / 1000).max(1920),
            agc: s.agc,
            agc_target_db: s.agc_target_db,
            mute_key: s.mute_key,
            deafen_key: s.deafen_key,
            sfx_volume: s.sfx_volume,
        }
    }
}

struct Peer {
    dec: opus::Decoder,
    ch: usize,
    buf: VecDeque<f32>,
    last_seq: Option<u32>,
    last_frame: usize,
    playing: bool,
}

pub struct Shared {
    pub muted: AtomicBool,
    pub deafened: AtomicBool,
    pub mic_db: AtomicU32,
    pub transmitting: AtomicBool,
    pub cfg: RwLock<LiveCfg>,
    pub volumes: RwLock<HashMap<u16, f32>>,
    pub stream_volumes: RwLock<HashMap<u16, f32>>,
    /// set by the hotkey poller when mute/deafen changed outside the UI
    pub state_dirty: AtomicBool,
    pub agc_gain_db: AtomicU32,
    sfx: Mutex<VecDeque<f32>>,
    pub speaking: Mutex<HashMap<u16, Instant>>,
    pub log: Mutex<Vec<String>>,
    /// problems the user should see (shown as toasts by the UI)
    pub notices: Mutex<Vec<String>>,
    peers: Mutex<HashMap<(u16, u8), Peer>>,
}

impl Shared {
    pub fn mic_db(&self) -> f32 {
        f32::from_bits(self.mic_db.load(Ordering::Relaxed))
    }
    pub fn is_speaking(&self, id: u16) -> bool {
        self.speaking.lock().get(&id).map(|t| t.elapsed() < Duration::from_millis(250)).unwrap_or(false)
    }
    pub fn remove_peer(&self, id: u16) {
        self.peers.lock().retain(|k, _| k.0 != id);
    }
    /// Queue a short synthesized UI sound (stereo 48 kHz) into the output mix.
    pub fn play(&self, s: Sfx) {
        let vol = self.cfg.read().sfx_volume * 0.35;
        if vol <= 0.0 {
            return;
        }
        let notes: &[(f32, f32)] = match s {
            Sfx::Join => &[(587.3, 0.07), (880.0, 0.11)],
            Sfx::Leave => &[(880.0, 0.07), (587.3, 0.11)],
            Sfx::Message => &[(1318.5, 0.06)],
            Sfx::Mention => &[(987.8, 0.07), (1318.5, 0.09)],
            Sfx::Mute => &[(440.0, 0.05)],
            Sfx::Unmute => &[(660.0, 0.05)],
            Sfx::Stream => &[(523.3, 0.06), (659.3, 0.06), (784.0, 0.1)],
        };
        let mut out = Vec::new();
        for (f, dur) in notes {
            let n = (RATE as f32 * dur) as usize;
            for i in 0..n {
                let t = i as f32 / RATE as f32;
                let env = (1.0 - i as f32 / n as f32).powf(1.5) * (i as f32 / 120.0).min(1.0);
                let v = ((t * f * std::f32::consts::TAU).sin() * 0.8 + (t * f * 2.0 * std::f32::consts::TAU).sin() * 0.2) * env * vol;
                out.push(v);
                out.push(v);
            }
        }
        let mut q = self.sfx.lock();
        if q.len() < RATE as usize * 4 {
            q.extend(out);
        }
    }

    fn log(&self, s: String) {
        let mut l = self.log.lock();
        l.push(s);
        if l.len() > 200 {
            l.remove(0);
        }
    }
}

pub struct Engine {
    pub shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    loopback_stop: Option<Arc<AtomicBool>>,
    udp: Arc<UdpSocket>,
    my_id: u16,
    token: u32,
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.stop_loopback();
    }
}

/// Streaming linear resampler for interleaved audio.
pub struct Resampler {
    step: f64,
    ch: usize,
    pos: f64,
    inbuf: Vec<f32>,
    out: VecDeque<f32>,
}

impl Resampler {
    pub fn new(from: u32, to: u32, ch: usize) -> Self {
        Self { step: from as f64 / to as f64, ch, pos: 0.0, inbuf: Vec::new(), out: VecDeque::new() }
    }
    pub fn push(&mut self, input: &[f32]) {
        if (self.step - 1.0).abs() < 1e-9 {
            self.out.extend(input.iter().copied());
            return;
        }
        let ch = self.ch;
        self.inbuf.extend_from_slice(input);
        let frames = self.inbuf.len() / ch;
        while self.pos + 1.0 < frames as f64 {
            let i = self.pos as usize;
            let f = (self.pos - i as f64) as f32;
            for c in 0..ch {
                let a = self.inbuf[i * ch + c];
                let b = self.inbuf[(i + 1) * ch + c];
                self.out.push_back(a + (b - a) * f);
            }
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(frames);
        self.inbuf.drain(..used * ch);
        self.pos -= used as f64;
    }
    pub fn frames(&self) -> usize {
        self.out.len() / self.ch
    }
    pub fn pull(&mut self, n_frames: usize, dst: &mut Vec<f32>) {
        dst.clear();
        dst.extend(self.out.drain(..(n_frames * self.ch).min(self.out.len())));
    }
}

pub fn list_devices(input: bool) -> Vec<String> {
    let host = cpal::default_host();
    let devs = if input { host.input_devices() } else { host.output_devices() };
    devs.map(|d| d.filter_map(|d| d.name().ok()).collect()).unwrap_or_default()
}

fn find_device(input: bool, name: &str) -> Option<cpal::Device> {
    let host = cpal::default_host();
    if !name.is_empty() {
        let devs = if input { host.input_devices() } else { host.output_devices() };
        if let Ok(mut d) = devs {
            if let Some(d) = d.find(|d| d.name().map(|n| n == name).unwrap_or(false)) {
                return Some(d);
            }
        }
    }
    if input { host.default_input_device() } else { host.default_output_device() }
}

pub fn key_down(vk: u32) -> bool {
    unsafe { (windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn build_input<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, tx: Sender<Vec<f32>>, mono: bool, shared: Arc<Shared>) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample + Send + 'static,
    f32: FromSample<T>,
{
    let ch = cfg.channels as usize;
    let s = dev.build_input_stream(
        cfg,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let mut v = Vec::with_capacity(data.len());
            if mono {
                for f in data.chunks(ch) {
                    v.push(f.iter().map(|x| x.to_sample::<f32>()).sum::<f32>() / ch as f32);
                }
            } else {
                for f in data.chunks(ch) {
                    let l = f[0].to_sample::<f32>();
                    let r = if ch > 1 { f[1].to_sample::<f32>() } else { l };
                    v.push(l);
                    v.push(r);
                }
            }
            let _ = tx.try_send(v);
        },
        move |e| shared.log(format!("input stream error: {e}")),
        None,
    )?;
    Ok(s)
}

fn build_output<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, shared: Arc<Shared>) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let ch = cfg.channels as usize;
    let mut rs = Resampler::new(RATE, cfg.sample_rate.0, 2);
    let mut mix = vec![0f32; 480 * 2];
    let mut tmp = Vec::new();
    let mut lim = 1.0f32;
    let sh = shared.clone();
    let s = dev.build_output_stream(
        cfg,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let frames = data.len() / ch;
            while rs.frames() < frames {
                mix_block(&sh, &mut mix, &mut lim);
                rs.push(&mix);
            }
            rs.pull(frames, &mut tmp);
            for (i, f) in data.chunks_mut(ch).enumerate() {
                let l = tmp.get(i * 2).copied().unwrap_or(0.0);
                let r = tmp.get(i * 2 + 1).copied().unwrap_or(0.0);
                if ch == 1 {
                    f[0] = T::from_sample((l + r) * 0.5);
                } else {
                    for (c, s) in f.iter_mut().enumerate() {
                        *s = T::from_sample(match c {
                            0 => l,
                            1 => r,
                            _ => 0.0,
                        });
                    }
                }
            }
        },
        move |e| shared.log(format!("output stream error: {e}")),
        None,
    )?;
    Ok(s)
}

/// Mix 10ms (480 stereo frames) from all peers.
fn mix_block(sh: &Shared, mix: &mut [f32], lim: &mut f32) {
    mix.iter_mut().for_each(|s| *s = 0.0);
    let cfg = sh.cfg.read();
    let deaf = sh.deafened.load(Ordering::Relaxed);
    let vols = sh.volumes.read();
    let svols = sh.stream_volumes.read();
    let mut peers = sh.peers.lock();
    let frames = mix.len() / 2;
    for ((id, kind), p) in peers.iter_mut() {
        if !p.playing {
            if p.buf.len() / p.ch >= cfg.jitter_target {
                p.playing = true;
            } else {
                continue;
            }
        }
        let v = if *kind == U_VOICE { vols.get(id) } else { svols.get(id) };
        let vol = v.copied().unwrap_or(1.0) * cfg.out_volume;
        for i in 0..frames {
            let (l, r) = if p.ch == 1 {
                match p.buf.pop_front() {
                    Some(s) => (s, s),
                    None => {
                        p.playing = false;
                        break;
                    }
                }
            } else {
                match (p.buf.pop_front(), p.buf.pop_front()) {
                    (Some(l), Some(r)) => (l, r),
                    _ => {
                        p.playing = false;
                        break;
                    }
                }
            };
            if !deaf {
                mix[i * 2] += l * vol;
                mix[i * 2 + 1] += r * vol;
            }
        }
    }
    drop(peers);
    {
        let mut q = sh.sfx.lock();
        for s in mix.iter_mut() {
            match q.pop_front() {
                Some(v) => *s += v,
                None => break,
            }
        }
    }
    // soft knee above 0.6: boosted (already loud) stream sound gets louder instead of the
    // limiter just pulling it back down
    const KNEE: f32 = 0.6;
    for s in mix.iter_mut() {
        let a = s.abs();
        if a > KNEE {
            *s = s.signum() * (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh());
        }
    }
    // peak limiter: instant attack, ~150 ms release, so boosted voices don't clip
    const CEIL: f32 = 0.97;
    for f in mix.chunks_mut(2) {
        let peak = f[0].abs().max(f[1].abs());
        let need = if peak * *lim > CEIL { CEIL / peak } else { 1.0 };
        if need < *lim {
            *lim = need;
        } else {
            *lim += (1.0 - *lim) * 0.00015;
        }
        f[0] *= *lim;
        f[1] *= *lim;
    }
}

fn rms_db(x: &[f32]) -> f32 {
    let e = x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32;
    10.0 * (e + 1e-12).log10()
}

impl Engine {
    pub fn start(s: &Settings, udp: Arc<UdpSocket>, my_id: u16, token: u32) -> Engine {
        let shared = Arc::new(Shared {
            muted: AtomicBool::new(false),
            deafened: AtomicBool::new(false),
            mic_db: AtomicU32::new((-100f32).to_bits()),
            transmitting: AtomicBool::new(false),
            cfg: RwLock::new(LiveCfg::from(s)),
            volumes: RwLock::new(HashMap::new()),
            stream_volumes: RwLock::new(HashMap::new()),
            state_dirty: AtomicBool::new(false),
            agc_gain_db: AtomicU32::new(0f32.to_bits()),
            sfx: Mutex::new(VecDeque::new()),
            speaking: Mutex::new(HashMap::new()),
            log: Mutex::new(Vec::new()),
            notices: Mutex::new(Vec::new()),
            peers: Mutex::new(HashMap::new()),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let (cap_tx, cap_rx) = bounded::<Vec<f32>>(64);
        let (rate_tx, rate_rx) = bounded::<u32>(1);

        // device thread: cpal streams are !Send, keep them on one thread
        {
            let (sh, st) = (shared.clone(), stop.clone());
            let (in_name, out_name) = (s.input_device.clone(), s.output_device.clone());
            std::thread::Builder::new()
                .name("audio-dev".into())
                .spawn(move || {
                    let mut streams = Vec::new();
                    match open_input(&in_name, cap_tx, sh.clone()) {
                        Ok((st, rate)) => {
                            let _ = rate_tx.send(rate);
                            streams.push(st)
                        }
                        Err(e) => sh.log(format!("mic: {e}")),
                    }
                    match open_output(&out_name, sh.clone()) {
                        Ok(st) => streams.push(st),
                        Err(e) => sh.log(format!("speakers: {e}")),
                    }
                    for s in &streams {
                        let _ = s.play();
                    }
                    while !st.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                })
                .unwrap();
        }
        {
            let (sh, st, udp) = (shared.clone(), stop.clone(), udp.clone());
            let (bitrate, frame_ms, fec, loss) = (s.opus_bitrate, s.opus_frame_ms, s.opus_fec, s.opus_loss_perc);
            std::thread::Builder::new()
                .name("audio-enc".into())
                .spawn(move || {
                    let Ok(rate) = rate_rx.recv_timeout(Duration::from_secs(5)) else { return };
                    if let Err(e) = encode_loop(sh.clone(), st, cap_rx, rate, udp, my_id, token, bitrate, frame_ms, fec, loss) {
                        sh.log(format!("encoder: {e}"));
                    }
                })
                .unwrap();
        }
        {
            let (sh, st, udp) = (shared.clone(), stop.clone(), udp.clone());
            std::thread::Builder::new().name("audio-net".into()).spawn(move || recv_loop(sh, st, udp)).unwrap();
        }
        Engine { shared, stop, loopback_stop: None, udp, my_id, token }
    }

    /// Capture system audio for screen share: everything the PC plays except diskurt itself.
    /// Full-system capture would also grab the voice chat diskurt plays, so viewers would hear
    /// everyone twice (the "echo"); it's only used when `allow_full` is set.
    pub fn start_loopback(&mut self, kbps: u32, allow_full: bool, duck: bool) {
        self.stop_loopback();
        let stop = Arc::new(AtomicBool::new(false));
        self.loopback_stop = Some(stop.clone());
        let (sh, udp, id, token) = (self.shared.clone(), self.udp.clone(), self.my_id, self.token);
        std::thread::Builder::new()
            .name("audio-loop".into())
            .spawn(move || {
                let (tx, rx) = bounded::<Vec<f32>>(64);
                // preferred: everything except diskurt itself, so viewers don't hear the voice chat twice
                let (res_tx, res_rx) = bounded::<Result<(), String>>(2);
                {
                    let (stop, tx, ok_tx) = (stop.clone(), tx.clone(), res_tx.clone());
                    std::thread::Builder::new()
                        .name("audio-procloop".into())
                        .spawn(move || {
                            let r = crate::loopback::capture_excluding_self(
                                stop,
                                move || {
                                    let _ = ok_tx.try_send(Ok(()));
                                },
                                |d| {
                                    let _ = tx.try_send(d.to_vec());
                                },
                            );
                            if let Err(e) = r {
                                let _ = res_tx.try_send(Err(e.to_string()));
                            }
                        })
                        .unwrap();
                }
                let mut _keep: Option<cpal::Stream> = None;
                // activation can take a moment; wait for a real answer
                let res = res_rx.recv_timeout(Duration::from_secs(6)).unwrap_or_else(|_| Err("timed out".into()));
                let rate = match res {
                    Ok(()) => {
                        sh.log("stream audio: capturing system sound without diskurt (process loopback)".into());
                        crate::loopback::RATE
                    }
                    Err(e) if !allow_full => {
                        sh.log(format!("stream audio: process loopback unavailable ({e}); not sharing sound"));
                        sh.notices.lock().push(format!("Couldn't share your PC's sound without also sending the voice chat ({e}), so stream sound is off. Windows 10 2004 or newer is needed."));
                        stop.store(true, Ordering::SeqCst);
                        return;
                    }
                    Err(e) => {
                        sh.log(format!("stream audio: process loopback unavailable ({e}), using full system loopback"));
                        sh.notices.lock().push("Sharing all PC sound, voice chat included — viewers may hear an echo.".into());
                        match fallback_loopback(tx, sh.clone()) {
                            Ok((s, r)) => {
                                _keep = Some(s);
                                r
                            }
                            Err(e) => {
                                sh.log(format!("loopback: {e}"));
                                return;
                            }
                        }
                    }
                };
                let mut enc = match opus::Encoder::new(RATE, opus::Channels::Stereo, opus::Application::Audio) {
                    Ok(e) => e,
                    Err(e) => return sh.log(format!("loopback opus: {e}")),
                };
                let _ = enc.set_bitrate(opus::Bitrate::Bits(kbps as i32 * 1000));
                let mut rs = Resampler::new(rate, RATE, 2);
                let mut frame = Vec::new();
                let mut out = [0u8; 4000];
                let mut seq = 0u32;
                // echo guard: if the streamer's own voice reaches the PC's output (mic monitoring,
                // sidetone, "listen to this device", another voice app), viewers would hear them
                // twice. Turn the shared sound down while they talk, like Discord's attenuation.
                let mut gain = 1.0f32;
                let mut talk_until = Instant::now();
                while !stop.load(Ordering::SeqCst) {
                    let Ok(chunk) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
                    rs.push(&chunk);
                    while rs.frames() >= 960 {
                        rs.pull(960, &mut frame);
                        if duck {
                            let now = Instant::now();
                            // also while muted: a monitored mic would otherwise leak through the stream
                            // a little below the voice gate so quiet words count too
                            let thr = sh.cfg.read().threshold_db.max(-60.0) - 6.0;
                            if sh.transmitting.load(Ordering::Relaxed) || sh.mic_db() > thr {
                                talk_until = now + Duration::from_millis(450);
                            }
                            // fully off while you talk: whatever replays your mic on this PC
                            // (sidetone, "listen to this device", Sonar / G HUB) can't reach viewers
                            let target = if now < talk_until { 0.0 } else { 1.0 };
                            // ~20 ms down, ~400 ms back up, smoothed per sample
                            let k = if target < gain { 1.0 / 960.0 } else { 1.0 / 19_200.0 };
                            for f in frame.chunks_mut(2) {
                                gain += (target - gain) * k * 4.0;
                                f.iter_mut().for_each(|x| *x *= gain);
                            }
                        }
                        if let Ok(n) = enc.encode_float(&frame, &mut out) {
                            send_audio(&udp, U_STREAM_AUDIO, id, token, seq, &out[..n]);
                            seq = seq.wrapping_add(1);
                        }
                    }
                }
            })
            .unwrap();
    }

    pub fn stop_loopback(&mut self) {
        if let Some(s) = self.loopback_stop.take() {
            s.store(true, Ordering::SeqCst);
        }
    }
}

/// Whole-system loopback of the default output (includes diskurt's own audio).
fn fallback_loopback(tx: Sender<Vec<f32>>, sh: Arc<Shared>) -> anyhow::Result<(cpal::Stream, u32)> {
    let dev = cpal::default_host().default_output_device().ok_or_else(|| anyhow::anyhow!("no output device"))?;
    let sc = dev.default_output_config()?;
    let cfg: cpal::StreamConfig = sc.clone().into();
    let st = match sc.sample_format() {
        cpal::SampleFormat::F32 => build_input::<f32>(&dev, &cfg, tx, false, sh)?,
        cpal::SampleFormat::I16 => build_input::<i16>(&dev, &cfg, tx, false, sh)?,
        f => anyhow::bail!("unsupported format {f:?}"),
    };
    st.play()?;
    Ok((st, cfg.sample_rate.0))
}

fn open_input(name: &str, tx: Sender<Vec<f32>>, sh: Arc<Shared>) -> anyhow::Result<(cpal::Stream, u32)> {
    let dev = find_device(true, name).ok_or_else(|| anyhow::anyhow!("no input device"))?;
    // prefer 48 kHz if the device offers it
    let mut sc = dev.default_input_config()?;
    if let Ok(cfgs) = dev.supported_input_configs() {
        for c in cfgs {
            if c.min_sample_rate().0 <= RATE && c.max_sample_rate().0 >= RATE && c.sample_format() == sc.sample_format() {
                sc = c.with_sample_rate(cpal::SampleRate(RATE));
                break;
            }
        }
    }
    let cfg: cpal::StreamConfig = sc.clone().into();
    sh.log(format!("mic: {} @ {} Hz, {} ch", dev.name().unwrap_or_default(), cfg.sample_rate.0, cfg.channels));
    let st = match sc.sample_format() {
        cpal::SampleFormat::F32 => build_input::<f32>(&dev, &cfg, tx, true, sh)?,
        cpal::SampleFormat::I16 => build_input::<i16>(&dev, &cfg, tx, true, sh)?,
        cpal::SampleFormat::I32 => build_input::<i32>(&dev, &cfg, tx, true, sh)?,
        f => anyhow::bail!("unsupported sample format {f:?}"),
    };
    Ok((st, cfg.sample_rate.0))
}

fn open_output(name: &str, sh: Arc<Shared>) -> anyhow::Result<cpal::Stream> {
    let dev = find_device(false, name).ok_or_else(|| anyhow::anyhow!("no output device"))?;
    let sc = dev.default_output_config()?;
    let cfg: cpal::StreamConfig = sc.clone().into();
    sh.log(format!("speakers: {} @ {} Hz, {} ch", dev.name().unwrap_or_default(), cfg.sample_rate.0, cfg.channels));
    Ok(match sc.sample_format() {
        cpal::SampleFormat::F32 => build_output::<f32>(&dev, &cfg, sh)?,
        cpal::SampleFormat::I16 => build_output::<i16>(&dev, &cfg, sh)?,
        cpal::SampleFormat::I32 => build_output::<i32>(&dev, &cfg, sh)?,
        f => anyhow::bail!("unsupported sample format {f:?}"),
    })
}

fn send_audio(udp: &UdpSocket, kind: u8, id: u16, token: u32, seq: u32, data: &[u8]) {
    let mut p = Vec::with_capacity(data.len() + 11);
    p.push(kind);
    p.extend_from_slice(&id.to_le_bytes());
    p.extend_from_slice(&token.to_le_bytes());
    p.extend_from_slice(&seq.to_le_bytes());
    p.extend_from_slice(data);
    let _ = udp.send(&p);
}

#[allow(clippy::too_many_arguments)]
fn encode_loop(
    sh: Arc<Shared>,
    stop: Arc<AtomicBool>,
    rx: Receiver<Vec<f32>>,
    rate: u32,
    udp: Arc<UdpSocket>,
    id: u16,
    token: u32,
    bitrate: u32,
    frame_ms: u32,
    fec: bool,
    loss: u8,
) -> anyhow::Result<()> {
    let mut enc = opus::Encoder::new(RATE, opus::Channels::Mono, opus::Application::Voip)?;
    enc.set_bitrate(opus::Bitrate::Bits(bitrate.clamp(6000, 510_000) as i32))?;
    enc.set_inband_fec(fec)?;
    enc.set_packet_loss_perc(loss as i32)?;
    let frame_len = (RATE / 1000 * frame_ms.clamp(10, 60)) as usize;
    let mut rs = Resampler::new(rate, RATE, 1);
    let mut denoise = nnnoiseless::DenoiseState::new();
    let mut block = Vec::with_capacity(480);
    let mut ns_in = [0f32; 480];
    let mut ns_out = [0f32; 480];
    let mut pending: Vec<f32> = Vec::with_capacity(frame_len);
    let mut out = [0u8; 4000];
    let mut seq = 0u32;
    let mut gate_until = Instant::now();
    let mut ptt_until = Instant::now();
    let mut was_tx = false;
    let mut agc = 1.0f32;
    let (mut mute_down, mut deaf_down) = (false, false);
    while !stop.load(Ordering::SeqCst) {
        let Ok(chunk) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        rs.push(&chunk);
        while rs.frames() >= 480 {
            rs.pull(480, &mut block);
            let cfg = sh.cfg.read().clone();
            for s in block.iter_mut() {
                *s *= cfg.gain;
            }
            if cfg.noise_suppression {
                for (d, s) in ns_in.iter_mut().zip(block.iter()) {
                    *d = s * 32767.0;
                }
                denoise.process_frame(&mut ns_out, &ns_in);
                for (d, s) in block.iter_mut().zip(ns_out.iter()) {
                    *d = s / 32767.0;
                }
            }
            // global mute/deafen hotkeys (edge-triggered)
            if cfg.mute_key != 0 {
                let d = key_down(cfg.mute_key);
                if d && !mute_down {
                    let m = !sh.muted.load(Ordering::Relaxed);
                    sh.muted.store(m, Ordering::Relaxed);
                    if !m {
                        sh.deafened.store(false, Ordering::Relaxed);
                    }
                    sh.state_dirty.store(true, Ordering::Relaxed);
                }
                mute_down = d;
            }
            if cfg.deafen_key != 0 {
                let d = key_down(cfg.deafen_key);
                if d && !deaf_down {
                    let v = !sh.deafened.load(Ordering::Relaxed);
                    sh.deafened.store(v, Ordering::Relaxed);
                    sh.muted.store(v, Ordering::Relaxed);
                    sh.state_dirty.store(true, Ordering::Relaxed);
                }
                deaf_down = d;
            }
            let mut db = rms_db(&block);
            // automatic gain: adapt only while speech is present, rise slowly, fall fast
            if cfg.agc {
                if db > cfg.threshold_db.max(-60.0) {
                    let want = 10f32.powf((cfg.agc_target_db - db) / 20.0).clamp(0.3, 12.0);
                    let rate = if want < agc { 0.08 } else { 0.01 };
                    agc += (want - agc) * rate;
                }
                for s in block.iter_mut() {
                    *s *= agc;
                }
                db = rms_db(&block);
                sh.agc_gain_db.store((20.0 * agc.log10()).to_bits(), Ordering::Relaxed);
            }
            sh.mic_db.store(db.to_bits(), Ordering::Relaxed);
            let now = Instant::now();
            let open = match cfg.mode.as_str() {
                "always" => true,
                "ptt" => {
                    if key_down(cfg.ptt_key) {
                        ptt_until = now + Duration::from_millis(cfg.ptt_release_ms as u64);
                    }
                    now < ptt_until
                }
                _ => {
                    if db > cfg.threshold_db {
                        gate_until = now + Duration::from_millis(cfg.hold_ms as u64);
                    }
                    now < gate_until
                }
            };
            let tx = open && !sh.muted.load(Ordering::Relaxed) && !sh.deafened.load(Ordering::Relaxed);
            if tx != was_tx {
                pending.clear();
                if !tx {
                    let _ = enc.reset_state();
                }
                was_tx = tx;
            }
            sh.transmitting.store(tx, Ordering::Relaxed);
            if !tx {
                continue;
            }
            for s in block.iter_mut() {
                *s = s.clamp(-1.0, 1.0);
            }
            pending.extend_from_slice(&block);
            if pending.len() >= frame_len {
                if let Ok(n) = enc.encode_float(&pending[..frame_len], &mut out) {
                    send_audio(&udp, U_VOICE, id, token, seq, &out[..n]);
                    seq = seq.wrapping_add(1);
                }
                pending.drain(..frame_len);
            }
        }
    }
    Ok(())
}

fn recv_loop(sh: Arc<Shared>, stop: Arc<AtomicBool>, udp: Arc<UdpSocket>) {
    let mut buf = [0u8; 4096];
    let mut pcm = vec![0f32; 5760 * 2];
    while !stop.load(Ordering::SeqCst) {
        let n = match udp.recv(&mut buf) {
            Ok(n) => n,
            Err(_) => continue,
        };
        if n < 8 || (buf[0] != U_VOICE && buf[0] != U_STREAM_AUDIO) {
            continue;
        }
        let kind = buf[0];
        let from = u16::from_le_bytes([buf[1], buf[2]]);
        let seq = u32::from_le_bytes([buf[3], buf[4], buf[5], buf[6]]);
        let data = &buf[7..n];
        let ch = if kind == U_VOICE { 1 } else { 2 };
        let jmax = sh.cfg.read().jitter_max;
        let mut peers = sh.peers.lock();
        let p = match peers.entry((from, kind)) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let chs = if ch == 1 { opus::Channels::Mono } else { opus::Channels::Stereo };
                let Ok(dec) = opus::Decoder::new(RATE, chs) else { continue };
                v.insert(Peer { dec, ch, buf: VecDeque::new(), last_seq: None, last_frame: 480, playing: false })
            }
        };
        if let Some(last) = p.last_seq {
            let d = seq.wrapping_sub(last);
            if d == 0 || d > u32::MAX / 2 {
                continue; // duplicate or late
            }
            let missing = d - 1;
            if (1..=5).contains(&missing) {
                // PLC for older gaps, FEC from this packet for the most recent one
                for _ in 0..missing - 1 {
                    let frame = p.last_frame;
                    if let Ok(k) = p.dec.decode_float(&[], &mut pcm[..frame * ch], false) {
                        p.buf.extend(&pcm[..k * ch]);
                    }
                }
                let frame = p.last_frame;
                if let Ok(k) = p.dec.decode_float(data, &mut pcm[..frame * ch], true) {
                    p.buf.extend(&pcm[..k * ch]);
                }
            }
        }
        p.last_seq = Some(seq);
        let Ok(k) = p.dec.decode_float(data, &mut pcm, false) else { continue };
        p.last_frame = k;
        let samples = &pcm[..k * ch];
        if kind == U_VOICE && rms_db(samples) > -48.0 {
            sh.speaking.lock().insert(from, Instant::now());
        }
        p.buf.extend(samples.iter().copied());
        // keep latency bounded
        let maxs = jmax * p.ch;
        if p.buf.len() > maxs {
            let drop = p.buf.len() - maxs / 2;
            p.buf.drain(..drop);
        }
    }
}
