//! Stream sound, Discord-style: capture the *apps* that play sound (games, browsers, players),
//! each with its own include-mode process loopback, and mix them. Voice chats and audio routers
//! (Sonar, Voicemeeter, NVIDIA Broadcast…) are never captured, so whatever they replay — the
//! voice chat, your own mic monitoring — can't reach viewers. Include-mode taps an app's own
//! stream before any router, so a game playing into Sonar is still captured cleanly.

use crate::audio::Shared;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::core::Interface;

/// Never captured: voice apps (their sound is people talking) and audio routers (they replay
/// other apps, voice chat included). Matched case-insensitively against the exe name.
const SKIP: &[&str] = &[
    "audiodg", "steelseriessonar", "steelseriesgg", "voicemeeter", "nvidia broadcast", "nvidiabroadcast", "rtx voice", "rtxvoice",
    "razer", "thx", "nahimic", "sonicstudio", "lghub", "dolbyaccess", "obs64", "obs32", "discord", "ts3client", "teamspeak",
    "mumble", "zoom", "teams", "ms-teams", "skype", "slack", "whatsapp", "telegram", "signal", "diskurt", "vb-audio", "equalizerapo", "fxsound",
];

/// An app playing sound right now.
#[derive(Clone, Debug)]
pub struct App {
    pub pid: u32,
    pub exe: String,
}

/// Exe name (without .exe) of a process.
fn exe_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().to_string())
    }
}

/// Every process with an audio session on any active output device (deduplicated).
pub fn sessions() -> anyhow::Result<Vec<App>> {
    let mut out: Vec<App> = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devs = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..devs.GetCount()? {
            let Ok(dev) = devs.Item(i) else { continue };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(list) = mgr.GetSessionEnumerator() else { continue };
            for j in 0..list.GetCount().unwrap_or(0) {
                let Ok(ctl) = list.GetSession(j) else { continue };
                if ctl.GetState().map(|s| s == AudioSessionStateExpired).unwrap_or(true) {
                    continue;
                }
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = ctl2.GetProcessId() else { continue };
                if pid == 0 || out.iter().any(|a| a.pid == pid) {
                    continue;
                }
                if let Some(exe) = exe_name(pid) {
                    out.push(App { pid, exe });
                }
            }
        }
    }
    Ok(out)
}

/// Why an app is or isn't part of the stream sound.
pub fn skip_reason(a: &App, me: u32, excluded: &[String]) -> Option<&'static str> {
    let e = a.exe.to_lowercase();
    if a.pid == me {
        return Some("diskurt");
    }
    if excluded.iter().any(|x| x.eq_ignore_ascii_case(&a.exe)) {
        return Some("excluded (it replayed your voice)");
    }
    if SKIP.iter().any(|s| e.contains(s)) {
        return Some("voice app / audio router");
    }
    None
}

/// What the stream sound is made of.
#[derive(Clone)]
pub enum Source {
    /// every app playing sound, minus voice apps, routers and `excluded`
    All { excluded: Vec<String> },
    /// just this exe
    App(String),
}

struct Track {
    stop: Arc<AtomicBool>,
    buf: Arc<Mutex<VecDeque<f32>>>,
    exe: String,
    /// leak detector: 20 ms blocks loud while I talk / loud while I don't
    with_voice: u32,
    without_voice: u32,
}

/// Runs the per-app captures and mixes them into 10 ms stereo blocks sent to `tx`, until `stop`.
/// Blocks the calling thread.
/// `sh` is the voice engine (for the leak detector and logs); None in self-tests.
pub fn run(source: Source, sh: Option<Arc<Shared>>, stop: Arc<AtomicBool>, tx: crossbeam_channel::Sender<Vec<f32>>) {
    let log = |m: String| {
        if let Some(sh) = &sh {
            sh.log(m);
        }
    };
    let me = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessId() };
    let mut tracks: HashMap<u32, Track> = HashMap::new();
    let mut last_scan = Instant::now() - Duration::from_secs(10);
    let mut excluded: Vec<String> = match &source {
        Source::All { excluded } => excluded.clone(),
        Source::App(_) => Vec::new(),
    };
    let mut next = Instant::now();
    let mut block = vec![0f32; 960];
    while !stop.load(Ordering::SeqCst) {
        // (re)scan: start captures for new apps, stop the ones that went away
        if last_scan.elapsed() > Duration::from_secs(2) {
            last_scan = Instant::now();
            if let Ok(apps) = sessions() {
                let wanted: Vec<App> = apps
                    .into_iter()
                    .filter(|a| match &source {
                        Source::All { .. } => skip_reason(a, me, &excluded).is_none(),
                        Source::App(exe) => a.exe.eq_ignore_ascii_case(exe) && a.pid != me,
                    })
                    .collect();
                tracks.retain(|pid, t| {
                    let keep = wanted.iter().any(|a| a.pid == *pid) && !excluded.iter().any(|x| x.eq_ignore_ascii_case(&t.exe));
                    if !keep {
                        t.stop.store(true, Ordering::SeqCst);
                    }
                    keep
                });
                for a in wanted {
                    if tracks.contains_key(&a.pid) {
                        continue;
                    }
                    let st = Arc::new(AtomicBool::new(false));
                    let buf: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
                    let (st2, buf2, pid) = (st.clone(), buf.clone(), a.pid);
                    let shl = sh.clone();
                    let exe = a.exe.clone();
                    std::thread::Builder::new()
                        .name(format!("app-audio-{pid}"))
                        .spawn(move || {
                            let r = crate::loopback::capture_process(pid, true, st2, || {}, |d| {
                                let mut b = buf2.lock();
                                b.extend(d.iter().copied());
                                // keep at most ~250 ms queued (a stalled mixer mustn't grow forever)
                                let max = 48_000 / 4 * 2;
                                if b.len() > max {
                                    let drop = b.len() - max;
                                    b.drain(..drop);
                                }
                            });
                            if let (Err(e), Some(shl)) = (r, shl) {
                                shl.log(format!("stream audio: couldn't capture {exe}: {e}"));
                            }
                        })
                        .ok();
                    log(format!("stream audio: capturing {} (pid {})", a.exe, a.pid));
                    tracks.insert(a.pid, Track { stop: st, buf, exe: a.exe, with_voice: 0, without_voice: 0 });
                }
            }
        }
        // pace the mixer in real time: one 10 ms block per tick
        next += Duration::from_millis(10);
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else if now - next > Duration::from_millis(200) {
            next = now; // fell far behind (sleep / suspend): resync instead of bursting
        }
        block.iter_mut().for_each(|x| *x = 0.0);
        // am I talking right now? (only my transmitted voice counts — muted never triggers)
        let talking = sh.as_ref().map(|s| s.transmitting.load(Ordering::Relaxed)).unwrap_or(false);
        let talk_db = if talking { sh.as_ref().map(|s| s.mic_db()).unwrap_or(-100.0) } else { -100.0 };
        let mut leaked: Vec<u32> = Vec::new();
        for (pid, t) in tracks.iter_mut() {
            let mut b = t.buf.lock();
            let n = b.len().min(960);
            let mut e = 0f32;
            for (i, s) in b.drain(..n).enumerate() {
                block[i] += s;
                e += s * s;
            }
            drop(b);
            // leak detector (Everything mode): an app that's only loud while I talk is replaying my voice
            if matches!(source, Source::All { .. }) {
                let db = 10.0 * (e / n.max(1) as f32 + 1e-12).log10();
                if db > -50.0 {
                    if talking && talk_db > -60.0 {
                        t.with_voice += 1;
                    } else {
                        t.without_voice += 1;
                    }
                }
                // ~3 s of sound that (almost) only happens while I talk
                if t.with_voice > 300 && t.without_voice * 8 < t.with_voice {
                    leaked.push(*pid);
                }
                // forget old history slowly so a long session can still catch it later
                if t.with_voice + t.without_voice > 6000 {
                    t.with_voice /= 2;
                    t.without_voice /= 2;
                }
            }
        }
        for pid in leaked {
            if let Some(t) = tracks.remove(&pid) {
                t.stop.store(true, Ordering::SeqCst);
                excluded.push(t.exe.clone());
                if let Some(sh) = &sh {
                    sh.leaks.lock().push(t.exe.clone());
                }
                log(format!("stream audio: {} was replaying your voice — left out", t.exe));
            }
        }
        // soft knee so several loud apps together don't clip
        for s in block.iter_mut() {
            let a = s.abs();
            if a > 0.7 {
                *s = s.signum() * (0.7 + 0.3 * ((a - 0.7) / 0.3).tanh());
            }
        }
        let _ = tx.try_send(block.clone());
    }
    for t in tracks.values() {
        t.stop.store(true, Ordering::SeqCst);
    }
}
