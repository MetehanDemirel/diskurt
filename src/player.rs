//! In-app video player: ffmpeg decodes frames (RGBA) and audio (f32) into pipes; we pace video
//! against a pausable clock and play audio through the default output device.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

const NO_WINDOW: u32 = 0x0800_0000;

pub struct Info {
    pub duration: f64,
    pub w: u32,
    pub h: u32,
    pub fps: f64,
    pub audio: bool,
}

/// Read duration, size, fps and whether there's audio from `ffmpeg -i`.
pub fn probe(ffmpeg: &std::path::Path, path: &std::path::Path) -> Option<Info> {
    let out = Command::new(ffmpeg).args(["-hide_banner", "-i"]).arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(NO_WINDOW).output().ok()?;
    let text = String::from_utf8_lossy(&out.stderr);
    let mut info = Info { duration: 0.0, w: 0, h: 0, fps: 30.0, audio: false };
    for line in text.lines() {
        let l = line.trim();
        if let Some(d) = l.strip_prefix("Duration: ") {
            let t = d.split(',').next().unwrap_or("");
            let p: Vec<f64> = t.split(':').filter_map(|x| x.trim().parse().ok()).collect();
            if p.len() == 3 {
                info.duration = p[0] * 3600.0 + p[1] * 60.0 + p[2];
            }
        }
        if l.starts_with("Stream #") && l.contains("Video:") && info.w == 0 {
            for part in l.split([',', ' ']) {
                if let Some((a, b)) = part.split_once('x') {
                    if let (Ok(w), Ok(h)) = (a.parse::<u32>(), b.parse::<u32>()) {
                        if w > 16 && h > 16 {
                            info.w = w;
                            info.h = h;
                        }
                    }
                }
            }
            for seg in l.split(',') {
                let seg = seg.trim();
                if let Some(f) = seg.strip_suffix(" fps") {
                    if let Ok(f) = f.trim().parse::<f64>() {
                        info.fps = f.clamp(1.0, 240.0);
                    }
                }
            }
        }
        if l.starts_with("Stream #") && l.contains("Audio:") {
            info.audio = true;
        }
    }
    (info.w > 0).then_some(info)
}

/// Pausable playback clock in seconds.
struct Clock {
    base: f64,
    since: Option<Instant>,
}

impl Clock {
    fn now(&self) -> f64 {
        self.base + self.since.map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0)
    }
}

pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub seq: u64,
}

struct Run {
    procs: Vec<Child>,
    stop: Arc<AtomicBool>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for c in &mut self.procs {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

pub struct Player {
    ffmpeg: PathBuf,
    pub path: PathBuf,
    pub info: Info,
    out_w: u32,
    out_h: u32,
    clock: Arc<Mutex<Clock>>,
    pub frame: Arc<Mutex<Frame>>,
    ring: Arc<Mutex<VecDeque<f32>>>,
    pub volume: Arc<AtomicU32>,
    paused: Arc<AtomicBool>,
    pub ended: Arc<AtomicBool>,
    run: Option<Run>,
    _audio: Option<cpal::Stream>,
    rate: u32,
    channels: u16,
    ctx: egui::Context,
}

impl Player {
    pub fn open(ffmpeg: PathBuf, path: PathBuf, ctx: egui::Context) -> anyhow::Result<Player> {
        let info = probe(&ffmpeg, &path).ok_or_else(|| anyhow::anyhow!("couldn't read this video"))?;
        // decode at most 1600 px wide; the texture is scaled on screen anyway
        let k = (1600.0 / info.w as f32).min(900.0 / info.h as f32).min(1.0);
        let out_w = ((info.w as f32 * k) as u32 / 2 * 2).max(2);
        let out_h = ((info.h as f32 * k) as u32 / 2 * 2).max(2);
        let ring: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let volume = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let paused = Arc::new(AtomicBool::new(false));
        let (stream, rate, channels) = match open_audio(ring.clone(), volume.clone(), paused.clone()) {
            Some((s, r, c)) if info.audio => (Some(s), r, c),
            _ => (None, 48_000, 2),
        };
        let mut p = Player {
            ffmpeg,
            path,
            info,
            out_w,
            out_h,
            clock: Arc::new(Mutex::new(Clock { base: 0.0, since: None })),
            frame: Arc::new(Mutex::new(Frame { w: out_w, h: out_h, rgba: Vec::new(), seq: 0 })),
            ring,
            volume,
            paused,
            ended: Arc::new(AtomicBool::new(false)),
            run: None,
            _audio: stream,
            rate,
            channels,
            ctx,
        };
        p.seek(0.0);
        Ok(p)
    }

    pub fn position(&self) -> f64 {
        self.clock.lock().now().min(self.info.duration.max(0.0))
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    pub fn set_paused(&mut self, on: bool) {
        if self.ended.load(Ordering::SeqCst) && !on {
            self.seek(0.0);
            return;
        }
        let mut c = self.clock.lock();
        if on && c.since.is_some() {
            c.base = c.now();
            c.since = None;
        } else if !on && c.since.is_none() {
            c.since = Some(Instant::now());
        }
        self.paused.store(on, Ordering::SeqCst);
    }

    pub fn seek(&mut self, t: f64) {
        let t = t.clamp(0.0, (self.info.duration - 0.2).max(0.0));
        self.run = None;
        self.ring.lock().clear();
        self.ended.store(false, Ordering::SeqCst);
        {
            let mut c = self.clock.lock();
            c.base = t;
            c.since = if self.paused.load(Ordering::SeqCst) { None } else { Some(Instant::now()) };
        }
        let stop = Arc::new(AtomicBool::new(false));
        let mut procs = Vec::new();
        let ss = format!("{t:.3}");
        let vid = Command::new(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-ss", &ss, "-i"])
            .arg(&self.path)
            .args(["-an", "-vf", &format!("scale={}:{}:flags=bilinear", self.out_w, self.out_h), "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(NO_WINDOW)
            .spawn();
        if let Ok(mut c) = vid {
            let mut out = c.stdout.take().unwrap();
            procs.push(c);
            let (frame, clock, stop, ended, ctx, fps) = (self.frame.clone(), self.clock.clone(), stop.clone(), self.ended.clone(), self.ctx.clone(), self.info.fps);
            let (w, h) = (self.out_w, self.out_h);
            std::thread::spawn(move || {
                let mut buf = vec![0u8; (w * h * 4) as usize];
                let mut i = 0u64;
                while !stop.load(Ordering::SeqCst) && out.read_exact(&mut buf).is_ok() {
                    let due = t + i as f64 / fps;
                    i += 1;
                    // wait for the clock (also while paused); drop frames when we're behind
                    loop {
                        if stop.load(Ordering::SeqCst) {
                            return;
                        }
                        let now = clock.lock().now();
                        if now >= due {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_secs_f64((due - now).clamp(0.001, 0.02)));
                    }
                    if clock.lock().now() - due > 0.25 {
                        continue;
                    }
                    {
                        let mut f = frame.lock();
                        std::mem::swap(&mut f.rgba, &mut buf);
                        f.seq += 1;
                        if buf.len() != (w * h * 4) as usize {
                            buf = vec![0u8; (w * h * 4) as usize];
                        }
                    }
                    ctx.request_repaint();
                }
                if !stop.load(Ordering::SeqCst) {
                    ended.store(true, Ordering::SeqCst);
                    ctx.request_repaint();
                }
            });
        }
        if self._audio.is_some() {
            let aud = Command::new(&self.ffmpeg)
                .args(["-hide_banner", "-loglevel", "error", "-ss", &ss, "-i"])
                .arg(&self.path)
                .args(["-vn", "-ac", &self.channels.to_string(), "-ar", &self.rate.to_string(), "-f", "f32le", "pipe:1"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .creation_flags(NO_WINDOW)
                .spawn();
            if let Ok(mut c) = aud {
                let mut out = c.stdout.take().unwrap();
                procs.push(c);
                let (ring, stop) = (self.ring.clone(), stop.clone());
                let cap = (self.rate as usize * self.channels as usize) / 2;
                std::thread::spawn(move || {
                    let mut buf = vec![0u8; 16 * 1024];
                    while !stop.load(Ordering::SeqCst) {
                        let Ok(n) = out.read(&mut buf) else { break };
                        if n == 0 {
                            break;
                        }
                        let n = n / 4 * 4;
                        while ring.lock().len() > cap && !stop.load(Ordering::SeqCst) {
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                        let mut r = ring.lock();
                        for c in buf[..n].chunks_exact(4) {
                            r.push_back(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
                        }
                    }
                });
            }
        }
        self.run = Some(Run { procs, stop });
    }
}

fn open_audio(ring: Arc<Mutex<VecDeque<f32>>>, volume: Arc<AtomicU32>, paused: Arc<AtomicBool>) -> Option<(cpal::Stream, u32, u16)> {
    let dev = cpal::default_host().default_output_device()?;
    let cfg = dev.default_output_config().ok()?;
    if cfg.sample_format() != cpal::SampleFormat::F32 {
        return None;
    }
    let sc: cpal::StreamConfig = cfg.into();
    let (rate, ch) = (sc.sample_rate.0, sc.channels);
    let stream = dev
        .build_output_stream(
            &sc,
            move |data: &mut [f32], _| {
                let vol = f32::from_bits(volume.load(Ordering::Relaxed));
                if paused.load(Ordering::Relaxed) {
                    data.fill(0.0);
                    return;
                }
                let mut r = ring.lock();
                for s in data.iter_mut() {
                    *s = r.pop_front().unwrap_or(0.0) * vol;
                }
            },
            |_| {},
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some((stream, rate, ch))
}

/// Video links are downloaded to the cache first, then played.
pub struct Download {
    pub done: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
    pub result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
}

pub fn fetch(url: &str, ctx: egui::Context) -> Download {
    let d = Download { done: Arc::new(AtomicU64::new(0)), total: Arc::new(AtomicU64::new(0)), result: Arc::new(Mutex::new(None)) };
    let (done, total, result, url) = (d.done.clone(), d.total.clone(), d.result.clone(), url.to_string());
    std::thread::spawn(move || {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        url.hash(&mut h);
        let path = crate::files::cache_dir().join(format!("video-{:016x}.mp4", h.finish()));
        let r = if path.exists() {
            Ok(path)
        } else {
            crate::net::download(&url, &path, 1024 * 1024 * 1024, |d, t| {
                done.store(d, Ordering::Relaxed);
                total.store(t, Ordering::Relaxed);
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                true
            })
            .map(|_| path)
            .map_err(|e| e.to_string())
        };
        *result.lock() = Some(r);
        ctx.request_repaint();
    });
    d
}
