//! Screen capture/encode and decode via a bundled ffmpeg.exe.
//! Encoder: ddagrab (Desktop Duplication, GPU) -> NVENC/AMF/QSV/x264 -> FLV on stdout.
//! FLV gives us exact per-frame tags with keyframe flags, which we relay as-is.
//! Decoder: FLV on stdin -> hw decode -> raw RGBA on stdout -> egui texture.

use crate::proto::StreamInfo;
use crate::settings::{exe_dir, Settings};
use crossbeam_channel::{bounded, Sender, TrySendError};
use parking_lot::Mutex;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Encoder {
    pub id: &'static str,
    pub label: &'static str,
}

pub const ENCODERS: &[Encoder] = &[
    Encoder { id: "hevc_nvenc", label: "HEVC (NVIDIA NVENC) - recommended" },
    Encoder { id: "h264_nvenc", label: "H.264 (NVIDIA NVENC) - max compatibility" },
    Encoder { id: "av1_nvenc", label: "AV1 (NVIDIA NVENC, RTX 40+)" },
    Encoder { id: "hevc_amf", label: "HEVC (AMD AMF)" },
    Encoder { id: "h264_amf", label: "H.264 (AMD AMF)" },
    Encoder { id: "av1_amf", label: "AV1 (AMD AMF, RX 7000+)" },
    Encoder { id: "hevc_qsv", label: "HEVC (Intel QuickSync)" },
    Encoder { id: "h264_qsv", label: "H.264 (Intel QuickSync)" },
    Encoder { id: "av1_qsv", label: "AV1 (Intel QuickSync, Arc)" },
    Encoder { id: "libx264", label: "H.264 (CPU x264)" },
];

pub fn ffmpeg_path(s: &Settings) -> PathBuf {
    if !s.ffmpeg_path.trim().is_empty() {
        return PathBuf::from(s.ffmpeg_path.trim());
    }
    for p in [exe_dir().join("ffmpeg.exe"), exe_dir().join("ffmpeg").join("ffmpeg.exe"), exe_dir().join("ffmpeg").join("bin").join("ffmpeg.exe")] {
        if p.exists() {
            return p;
        }
    }
    PathBuf::from("ffmpeg")
}

pub fn ffmpeg_available(s: &Settings) -> bool {
    Command::new(ffmpeg_path(s))
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Split a command line respecting double quotes.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let mut has = false;
    for c in s.chars() {
        match c {
            '"' => {
                q = !q;
                has = true;
            }
            c if c.is_whitespace() && !q => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

fn family(enc: &str) -> &'static str {
    if enc.ends_with("_nvenc") {
        "nvenc"
    } else if enc.ends_with("_amf") {
        "amf"
    } else if enc.ends_with("_qsv") {
        "qsv"
    } else {
        "sw"
    }
}

pub fn codec_name(enc: &str) -> &'static str {
    if enc.starts_with("hevc") {
        "HEVC"
    } else if enc.starts_with("av1") {
        "AV1"
    } else {
        "H.264"
    }
}

pub fn encoder_args(s: &Settings) -> Vec<String> {
    if !s.custom_encoder_cmd.trim().is_empty() {
        return split_args(&s.custom_encoder_cmd);
    }
    let mut a: Vec<String> = Vec::new();
    let push = |a: &mut Vec<String>, xs: &[&str]| a.extend(xs.iter().map(|x| x.to_string()));
    push(&mut a, &["-hide_banner", "-nostdin", "-loglevel", &s.ffmpeg_loglevel]);
    let fps = s.fps.clamp(1, 240).to_string();
    let dm = if s.draw_mouse { "1" } else { "0" };
    // one window: GDI capture by title (follows the window wherever it is)
    let window = s.capture != "camera" && !s.capture_window.is_empty();
    let hw_in = s.capture == "ddagrab" && !window;
    if window {
        push(&mut a, &["-f", "gdigrab", "-framerate", &fps, "-draw_mouse", dm, "-i", &format!("title={}", s.capture_window)]);
    } else if s.capture == "camera" {
        // let the camera pick its own frame rate; forcing one makes many webcams refuse to open
        push(&mut a, &["-f", "dshow", "-rtbufsize", "64M", "-i", &format!("video={}", s.camera)]);
    } else if hw_in {
        push(&mut a, &["-f", "lavfi", "-i", &format!("ddagrab=output_idx={}:framerate={}:draw_mouse={}", s.monitor, fps, dm)]);
    } else {
        push(&mut a, &["-f", "gdigrab", "-framerate", &fps, "-draw_mouse", dm, "-i", "desktop"]);
    }
    let fam = family(&s.encoder);
    let scale = (s.out_height > 0).then(|| format!("scale=-2:{}:flags=bicubic", s.out_height));
    let mut vf: Vec<String> = Vec::new();
    match (hw_in, fam) {
        // d3d11 frames go straight into the GPU encoder (zero-copy)
        (true, "nvenc") | (true, "amf") if scale.is_none() => {}
        (true, "qsv") if scale.is_none() => vf.push("hwmap=derive_device=qsv,format=qsv".into()),
        _ => {
            if hw_in {
                vf.push("hwdownload,format=bgra".into());
            }
            if let Some(sc) = &scale {
                vf.push(sc.clone());
            }
            match fam {
                "nvenc" => {}
                "sw" => vf.push("format=yuv420p".into()),
                _ => vf.push("format=nv12".into()),
            }
        }
    }
    if s.capture == "camera" {
        // webcams deliver YUY2/MJPEG; every encoder takes yuv420p/nv12
        vf.retain(|f| !f.starts_with("format="));
        if s.camera_mirror {
            vf.insert(0, "hflip".into());
        }
        vf.push(if fam == "sw" || fam == "nvenc" { "format=yuv420p".into() } else { "format=nv12".into() });
    }
    if !vf.is_empty() {
        push(&mut a, &["-vf", &vf.join(",")]);
    }
    let br = format!("{}k", s.bitrate_kbps);
    let buf = format!("{}k", (s.bitrate_kbps as u64 * s.vbv_ms.max(1) as u64 / 1000).max(100));
    let gop = ((s.gop_seconds.max(0.1) * s.fps as f32) as u32).max(1).to_string();
    push(&mut a, &["-c:v", &s.encoder]);
    match fam {
        "nvenc" => {
            // ll + spatial AQ + quarter-res multipass: much sharper text and edges at the same bitrate
            push(&mut a, &["-preset", &s.preset, "-tune", "ll", "-zerolatency", "1", "-delay", "0", "-rc-lookahead", "0", "-forced-idr", "1", "-spatial-aq", "1", "-aq-strength", "8", "-multipass", "qres"]);
            match s.rate_control.as_str() {
                "cq" => push(&mut a, &["-rc", "vbr", "-cq", &s.cq.to_string(), "-b:v", "0", "-maxrate", &br, "-bufsize", &buf]),
                "vbr" => push(&mut a, &["-rc", "vbr", "-b:v", &br, "-maxrate", &br, "-bufsize", &buf]),
                _ => push(&mut a, &["-rc", "cbr", "-b:v", &br, "-maxrate", &br, "-bufsize", &buf]),
            }
            if s.encoder != "av1_nvenc" {
                push(&mut a, &["-bf", "0"]);
            }
        }
        "amf" => {
            let q = match s.preset.as_str() {
                "p1" | "p2" => "speed",
                "p6" | "p7" => "quality",
                _ => "balanced",
            };
            let rc = match s.rate_control.as_str() {
                "vbr" => "vbr_peak",
                "cq" => "cqp",
                _ => "cbr",
            };
            push(&mut a, &["-usage", "ultralowlatency", "-quality", q, "-rc", rc, "-b:v", &br, "-maxrate", &br, "-bufsize", &buf]);
            if rc == "cqp" {
                let cq = s.cq.to_string();
                push(&mut a, &["-qp_i", &cq, "-qp_p", &cq]);
            }
        }
        "qsv" => {
            push(&mut a, &["-preset", "veryfast", "-look_ahead", "0", "-async_depth", "1", "-b:v", &br, "-maxrate", &br, "-bufsize", &buf, "-bf", "0"]);
        }
        _ => {
            push(&mut a, &["-preset", "superfast", "-tune", "zerolatency", "-b:v", &br, "-maxrate", &br, "-bufsize", &buf, "-bf", "0"]);
        }
    }
    push(&mut a, &["-g", &gop, "-an"]);
    a.extend(split_args(&s.extra_encoder_args));
    push(&mut a, &["-f", "flv", "-flvflags", "no_duration_filesize", "-flush_packets", "1", "pipe:1"]);
    a
}

pub fn decoder_args(s: &Settings, w: u32, h: u32) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", &s.ffmpeg_loglevel, "-fflags", "nobuffer", "-flags", "low_delay", "-probesize", "32", "-analyzeduration", "0"]
        .iter()
        .map(|x| x.to_string())
        .collect();
    if s.decoder_hwaccel != "none" && !s.decoder_hwaccel.is_empty() {
        a.push("-hwaccel".into());
        a.push(s.decoder_hwaccel.clone());
    }
    a.extend(["-f", "flv", "-i", "pipe:0", "-an", "-fps_mode", "passthrough"].iter().map(|x| x.to_string()));
    a.extend(split_args(&s.extra_decoder_args));
    a.extend(["-vf".to_string(), format!("scale={w}:{h}:flags=fast_bilinear"), "-pix_fmt".into(), "rgba".into(), "-f".into(), "rawvideo".into(), "pipe:1".into()]);
    a
}

fn spawn(s: &Settings, args: &[String], stdin: bool) -> std::io::Result<Child> {
    Command::new(ffmpeg_path(s))
        .args(args)
        .stdin(if stdin { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

fn pipe_stderr(child: &mut Child, log: Arc<Mutex<Vec<String>>>, tag: &'static str) {
    if let Some(err) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let mut l = log.lock();
                l.push(format!("[{tag}] {line}"));
                if l.len() > 300 {
                    l.remove(0);
                }
            }
        });
    }
}

#[derive(PartialEq)]
enum TagKind {
    Seq,
    Frame(bool),
    Skip,
}

fn classify(data: &[u8]) -> TagKind {
    if data.is_empty() {
        return TagKind::Skip;
    }
    let b0 = data[0];
    if b0 & 0x80 != 0 {
        // enhanced FLV (HEVC/AV1)
        let ft = (b0 >> 4) & 7;
        match b0 & 0x0f {
            0 => TagKind::Seq,
            1 | 3 => TagKind::Frame(ft == 1),
            _ => TagKind::Skip,
        }
    } else {
        let ft = b0 >> 4;
        if ft == 5 {
            return TagKind::Skip;
        }
        match (b0 & 0x0f, data.get(1)) {
            (7 | 12, Some(0)) => TagKind::Seq,
            (7 | 12, Some(1)) => TagKind::Frame(ft == 1),
            (7 | 12, _) => TagKind::Skip,
            _ => TagKind::Frame(ft == 1),
        }
    }
}

fn amf_number(data: &[u8], key: &[u8]) -> Option<f64> {
    let pos = data.windows(key.len() + 1).position(|w| &w[..key.len()] == key && w[key.len()] == 0)?;
    let at = pos + key.len() + 1;
    let b: [u8; 8] = data.get(at..at + 8)?.try_into().ok()?;
    Some(f64::from_be_bytes(b))
}

/// On hybrid (Intel + NVIDIA) laptops the screen hangs off the iGPU and Desktop Duplication fails
/// ("Selected output not supported") when ffmpeg runs on the dGPU. Pin our ffmpeg to the
/// power-saving GPU; NVENC still encodes on NVIDIA through CUDA. Harmless on desktops.
fn pin_ffmpeg_to_display_gpu(s: &Settings) {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    let path = ffmpeg_path(s);
    let Ok(abs) = std::fs::canonicalize(&path) else { return };
    let abs = abs.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    ONCE.call_once(|| {
        let _ = Command::new("reg")
            .args(["add", r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences", "/v", &abs, "/t", "REG_SZ", "/d", "GpuPreference=1;", "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    });
}

pub struct Streamer {
    child: Arc<Mutex<Option<Child>>>,
    stopped: Arc<std::sync::atomic::AtomicBool>,
    // encoder diagnostics, kept for the developer stats
    #[allow(dead_code)]
    pub log: Arc<Mutex<Vec<String>>>,
    #[allow(dead_code)]
    pub started: Instant,
    #[allow(dead_code)]
    pub bytes: Arc<AtomicU64>,
    #[allow(dead_code)]
    pub frames: Arc<AtomicU64>,
}

impl Drop for Streamer {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Read FLV from the encoder. Returns how many video frames were delivered.
fn pump_flv(out: &mut impl Read, on_header: &mut dyn FnMut(Vec<u8>, u32, u32), on_frame: &mut dyn FnMut(bool, Vec<u8>), bytes: &AtomicU64, frames: &AtomicU64) -> u64 {
    let mut n = 0u64;
    let _ = (|| -> std::io::Result<()> {
        let mut hdr = [0u8; 13];
        out.read_exact(&mut hdr)?;
        let mut header = hdr.to_vec();
        let mut header_open = true;
        let (mut w, mut h) = (0u32, 0u32);
        loop {
            let mut th = [0u8; 11];
            out.read_exact(&mut th)?;
            let size = u32::from_be_bytes([0, th[1], th[2], th[3]]) as usize;
            let mut tag = vec![0u8; 11 + size + 4];
            tag[..11].copy_from_slice(&th);
            out.read_exact(&mut tag[11..])?;
            let data = &tag[11..11 + size];
            match th[0] & 0x1f {
                18 => {
                    w = amf_number(data, b"width").unwrap_or(0.0) as u32;
                    h = amf_number(data, b"height").unwrap_or(0.0) as u32;
                    if header_open {
                        header.extend_from_slice(&tag);
                    }
                }
                9 => match classify(data) {
                    TagKind::Seq => {
                        if header_open {
                            header.extend_from_slice(&tag);
                        }
                    }
                    TagKind::Frame(key) => {
                        if header_open {
                            header_open = false;
                            on_header(header.clone(), w, h);
                        }
                        bytes.fetch_add(tag.len() as u64, Ordering::Relaxed);
                        frames.fetch_add(1, Ordering::Relaxed);
                        n += 1;
                        on_frame(key, tag);
                    }
                    TagKind::Skip => {}
                },
                _ => {}
            }
        }
    })();
    n
}

impl Streamer {
    /// `on_header(header, w, h)` is called once, then `on_frame(key, tag)` per frame.
    /// If the capture/encoder can't start, it automatically retries with safer settings
    /// (GDI capture, then CPU x264). `on_exit(error)` reports a final failure.
    pub fn start(
        s: &Settings,
        log: Arc<Mutex<Vec<String>>>,
        mut on_header: impl FnMut(Vec<u8>, u32, u32) + Send + 'static,
        mut on_frame: impl FnMut(bool, Vec<u8>) + Send + 'static,
        on_exit: impl FnOnce(Option<String>) + Send + 'static,
    ) -> anyhow::Result<Streamer> {
        pin_ffmpeg_to_display_gpu(s);
        let mut attempts: Vec<(String, Settings)> = vec![("your settings".into(), s.clone())];
        if s.capture == "camera" {
            if s.encoder != "libx264" {
                let mut x = s.clone();
                x.encoder = "libx264".into();
                attempts.push(("CPU encoder (x264)".into(), x));
            }
        } else if s.custom_encoder_cmd.trim().is_empty() {
            if s.capture == "ddagrab" {
                let mut g = s.clone();
                g.capture = "gdigrab".into();
                attempts.push(("GDI capture".into(), g));
            }
            if s.encoder != "libx264" {
                let mut x = s.clone();
                x.capture = "gdigrab".into();
                x.encoder = "libx264".into();
                attempts.push(("CPU encoder (x264)".into(), x));
            }
        }
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let bytes = Arc::new(AtomicU64::new(0));
        let frames = Arc::new(AtomicU64::new(0));
        // fail fast if ffmpeg can't even be spawned
        let first = encoder_args(&attempts[0].1);
        log.lock().push(format!("[enc] ffmpeg {}", first.join(" ")));
        let mut c0 = spawn(s, &first, false)?;
        pipe_stderr(&mut c0, log.clone(), "enc");
        let out0 = c0.stdout.take().unwrap();
        *child.lock() = Some(c0);
        let (ch, st, b2, f2, lg) = (child.clone(), stopped.clone(), bytes.clone(), frames.clone(), log.clone());
        std::thread::Builder::new().name("enc-read".into()).spawn(move || {
            let mut out = Some(out0);
            let mut error = None;
            // the attempt that streamed; when capture is lost (UAC prompt / secure desktop, display
            // change) we restart it instead of ending the stream
            let mut good: Option<usize> = None;
            let mut lost_for = 0u32;
            'outer: loop {
            for (i, (label, cfg)) in attempts.iter().enumerate() {
                if good.is_some_and(|g| g != i) {
                    continue;
                }
                if out.is_none() {
                    let args = encoder_args(cfg);
                    lg.lock().push(format!("[enc] retrying with {label}: ffmpeg {}", args.join(" ")));
                    match spawn(cfg, &args, false) {
                        Ok(mut c) => {
                            pipe_stderr(&mut c, lg.clone(), "enc");
                            out = c.stdout.take();
                            *ch.lock() = Some(c);
                        }
                        Err(e) => {
                            error = Some(e.to_string());
                            continue;
                        }
                    }
                }
                let Some(mut o) = out.take() else { continue };
                let n = pump_flv(&mut o, &mut on_header, &mut on_frame, &b2, &f2);
                if let Some(mut c) = ch.lock().take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                if st.load(Ordering::SeqCst) {
                    error = None;
                    break 'outer;
                }
                if n > 0 {
                    // it was streaming and capture dropped: start it again
                    good = Some(i);
                    lost_for = 0;
                    error = None;
                    lg.lock().push("[enc] capture lost (UAC prompt or display change?) — restarting".into());
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    continue 'outer;
                }
                std::thread::sleep(std::time::Duration::from_millis(150)); // let stderr drain
                let why = lg.lock().iter().rev().filter(|l| l.starts_with("[enc]") && !l.contains("ffmpeg ")).take(2).cloned().collect::<Vec<_>>();
                error = Some(if why.is_empty() { format!("{label} failed") } else { why.into_iter().rev().collect::<Vec<_>>().join(" · ") });
            }
            // recovering: keep trying for up to two minutes while the secure desktop is up
            if good.is_some() && lost_for < 120 && !st.load(Ordering::SeqCst) {
                lost_for += 1;
                std::thread::sleep(std::time::Duration::from_secs(1));
                continue 'outer;
            }
            break;
            }
            on_exit(error);
        })?;
        Ok(Streamer { child, stopped, log, started: Instant::now(), bytes, frames })
    }
}
pub struct Frame {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub seq: u64,
}

pub struct Viewer {
    child: Child,
    tx: Sender<Vec<u8>>,
    need_key: bool,
    pub frame: Arc<Mutex<Frame>>,
    pub info: StreamInfo,
    pub bytes: AtomicU64,
    pub frames_in: AtomicU64,
    pub decoded: Arc<AtomicU64>,
    pub dropped: AtomicU64,
    pub started: Instant,
    alive: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Viewer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Viewer {
    pub fn start(s: &Settings, info: StreamInfo, header: Vec<u8>, log: Arc<Mutex<Vec<String>>>, ctx: egui::Context) -> anyhow::Result<Viewer> {
        let (w, h) = if info.width > 0 && info.height > 0 { (info.width, info.height) } else { (1920, 1080) };
        let args = decoder_args(s, w, h);
        log.lock().push(format!("[dec] ffmpeg {}", args.join(" ")));
        let mut child = spawn(s, &args, true)?;
        pipe_stderr(&mut child, log, "dec");
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, rx) = bounded::<Vec<u8>>(s.video_queue_frames.max(2));
        std::thread::Builder::new().name("dec-write".into()).spawn(move || {
            if stdin.write_all(&header).is_err() {
                return;
            }
            while let Ok(tag) = rx.recv() {
                if stdin.write_all(&tag).is_err() {
                    break;
                }
            }
        })?;
        let frame = Arc::new(Mutex::new(Frame { w, h, rgba: Vec::new(), seq: 0 }));
        let decoded = Arc::new(AtomicU64::new(0));
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        {
            let (frame, decoded, alive) = (frame.clone(), decoded.clone(), alive.clone());
            std::thread::Builder::new().name("dec-read".into()).spawn(move || {
                let mut buf = vec![0u8; (w * h * 4) as usize];
                while stdout.read_exact(&mut buf).is_ok() {
                    {
                        let mut f = frame.lock();
                        std::mem::swap(&mut f.rgba, &mut buf);
                        f.seq += 1;
                        if buf.len() != (w * h * 4) as usize {
                            buf = vec![0u8; (w * h * 4) as usize];
                        }
                    }
                    decoded.fetch_add(1, Ordering::Relaxed);
                    ctx.request_repaint();
                }
                alive.store(false, Ordering::SeqCst);
                ctx.request_repaint();
            })?;
        }
        Ok(Viewer {
            child,
            tx,
            need_key: true,
            frame,
            info,
            bytes: AtomicU64::new(0),
            frames_in: AtomicU64::new(0),
            decoded,
            dropped: AtomicU64::new(0),
            started: Instant::now(),
            alive,
        })
    }

    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub fn feed(&mut self, key: bool, tag: Vec<u8>) {
        if self.need_key && !key {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        self.need_key = false;
        self.bytes.fetch_add(tag.len() as u64, Ordering::Relaxed);
        self.frames_in.fetch_add(1, Ordering::Relaxed);
        if let Err(TrySendError::Full(_)) = self.tx.try_send(tag) {
            self.need_key = true;
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Monitors ffmpeg's Desktop Duplication can see (outputs of the display GPU), as (index, label).
pub fn list_monitors() -> Vec<(u32, String)> {
    use windows::Win32::Graphics::Dxgi::*;
    let label = |i: u32, l: i32, t: i32, r: i32, b: i32| format!("Screen {} · {}×{}{}", i + 1, r - l, b - t, if l == 0 && t == 0 { " · main" } else { "" });
    let mut v = Vec::new();
    unsafe {
        // ddagrab captures outputs of the default adapter; laptops can have their screens on
        // another one, so take the first adapter that has any
        if let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut ai = 0u32;
            while let Ok(a) = f.EnumAdapters1(ai) {
                let mut i = 0u32;
                while let Ok(o) = a.EnumOutputs(i) {
                    if let Ok(d) = o.GetDesc() {
                        let r = d.DesktopCoordinates;
                        v.push((i, label(i, r.left, r.top, r.right, r.bottom)));
                    }
                    i += 1;
                }
                if !v.is_empty() {
                    return v;
                }
                ai += 1;
            }
        }
    }
    // last resort: whatever monitors Windows knows about
    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, out: LPARAM) -> BOOL {
        let list = &mut *(out as *mut Vec<RECT>);
        list.push(*r);
        1
    }
    let mut rects: Vec<RECT> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut rects as *mut Vec<RECT> as LPARAM) };
    rects.iter().enumerate().map(|(i, r)| (i as u32, label(i as u32, r.left, r.top, r.right, r.bottom))).collect()
}

/// Titles of the windows you could share (visible, titled, not tool windows, not diskurt).
pub fn list_windows() -> Vec<String> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowLongW, InternalGetWindowText, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TOOLWINDOW};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let list = &mut *(out as *mut Vec<String>);
        if IsWindowVisible(h) == 0 || IsIconic(h) != 0 || (GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW) != 0 {
            return 1;
        }
        let mut buf = [0u16; 256];
        // (never blocks on a hung window, unlike GetWindowText)
        let n = InternalGetWindowText(h, buf.as_mut_ptr(), buf.len() as i32);
        let t = String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())]);
        if !t.trim().is_empty() && t != "diskurt" && t != "Program Manager" && !list.contains(&t) {
            list.push(t);
        }
        1
    }
    let mut v: Vec<String> = Vec::new();
    unsafe { EnumWindows(Some(each), &mut v as *mut Vec<String> as LPARAM) };
    v
}

/// A sensible bitrate for a resolution and frame rate (HEVC/AV1-class encoders), kept under
/// what Radmin's relay carries when you're on Radmin.
pub fn auto_bitrate(height: u32, fps: u32, radmin: bool) -> u32 {
    let base = match height {
        0 => 5_000,
        h if h <= 480 => 1_200,
        h if h <= 720 => 2_000,
        h if h <= 960 => 2_600,
        h if h <= 1080 => 3_500,
        _ => 6_500,
    } as f32;
    let k = (fps.max(10) as f32 / 30.0).powf(0.6);
    let kbps = (base * k).round() as u32;
    if radmin { kbps.min(crate::ui::RADMIN_SAFE_KBPS) } else { kbps }
}

/// Webcams ffmpeg can open (DirectShow video devices).
pub fn list_cameras(s: &Settings) -> Vec<String> {
    let Ok(out) = Command::new(ffmpeg_path(s)).args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW).output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter(|l| l.contains("(video)"))
        .filter_map(|l| l.split('"').nth(1).map(|n| n.to_string()))
        .collect()
}

/// Small JPEG thumbnail of a video (1 s in), base64-encoded, for chat previews.
pub fn thumbnail(ffmpeg: &std::path::Path, video: &std::path::Path) -> Option<String> {
    use base64::Engine;
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-ss", "1", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "5", "-f", "image2pipe", "-c:v", "mjpeg", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    (out.status.success() && !out.stdout.is_empty() && out.stdout.len() < 300_000).then(|| base64::engine::general_purpose::STANDARD.encode(&out.stdout))
}
