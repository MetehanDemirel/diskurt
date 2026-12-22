//! Voice-activity taskbar icon: while you're in a voice channel the window icon becomes a speech
//! bubble with a mic that fills green and pops with your voice level (red and slashed when
//! muted / deafened). Runs on its own thread because a minimized or hidden window doesn't run
//! the UI loop, and the taskbar should keep reacting while you're in a game.

use crate::audio::Shared;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, GetSystemMetrics, SendMessageW, HICON, ICONINFO, ICON_BIG, ICON_SMALL, SM_CXICON, SM_CXSMICON, WM_SETICON};

/// What the UI says about voice right now.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Voice {
    Off = 0,
    On = 1,
    Muted = 2,
    Deafened = 3,
}

struct State {
    voice: AtomicU8,
    hwnd: AtomicIsize,
    audio: Mutex<Option<Arc<Shared>>>,
}

fn state() -> &'static State {
    static S: OnceLock<State> = OnceLock::new();
    S.get_or_init(|| {
        std::thread::Builder::new().name("taskbar-icon".into()).spawn(run).ok();
        State { voice: AtomicU8::new(0), hwnd: AtomicIsize::new(0), audio: Mutex::new(None) }
    })
}

/// Called every UI frame (cheap): the main window, voice state and the audio engine to read
/// levels from.
pub fn update(hwnd: isize, voice: Voice, audio: Option<Arc<Shared>>) {
    let s = state();
    if hwnd != 0 {
        s.hwnd.store(hwnd, Ordering::Relaxed);
    }
    s.voice.store(voice as u8, Ordering::Relaxed);
    let mut a = s.audio.lock();
    let same = match (&*a, &audio) {
        (Some(x), Some(y)) => Arc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    if !same {
        *a = audio;
    }
}

/// Number of fill steps between silent and loud.
const STEPS: u8 = 6;

fn run() {
    let mut icons: HashMap<(u8, u8, u32), HICON> = HashMap::new();
    let mut shown: Option<(u8, u8)> = None;
    let mut level = 0f32;
    loop {
        let s = state();
        let hwnd = s.hwnd.load(Ordering::Relaxed);
        let voice = s.voice.load(Ordering::Relaxed);
        if hwnd == 0 {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        let want = if voice == Voice::Off as u8 {
            level = 0.0;
            None
        } else {
            // envelope: jump up with the voice, fall back over ~300 ms
            let (talking, db) = s.audio.lock().as_ref().map(|a| (a.transmitting.load(Ordering::Relaxed), a.mic_db())).unwrap_or((false, -100.0));
            let target = if talking && voice == Voice::On as u8 { ((db + 52.0) / 32.0).clamp(0.25, 1.0) } else { 0.0 };
            level = if target > level { target } else { level * 0.78 };
            let step = (level * STEPS as f32).round() as u8;
            Some((voice, step))
        };
        if want != shown {
            unsafe {
                match want {
                    Some((v, step)) => {
                        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
                            let size = GetSystemMetrics(metric).clamp(16, 256) as u32;
                            let h = *icons.entry((v, step, size)).or_insert_with(|| make_icon(&crate::icon::voice_icon_rgba(size, step as f32 / STEPS as f32, v), size));
                            if !h.is_null() {
                                SendMessageW(hwnd as _, WM_SETICON, which as usize, h as isize);
                            }
                        }
                    }
                    None => {
                        // back to the app icon
                        for (which, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
                            let size = GetSystemMetrics(metric).clamp(16, 256) as u32;
                            let h = *icons.entry((255, 0, size)).or_insert_with(|| make_icon(&crate::icon::icon_rgba(size), size));
                            if !h.is_null() {
                                SendMessageW(hwnd as _, WM_SETICON, which as usize, h as isize);
                            }
                        }
                    }
                }
            }
            shown = want;
        }
        std::thread::sleep(Duration::from_millis(if voice == Voice::Off as u8 { 250 } else { 45 }));
    }
}

/// RGBA (straight alpha, top-down) → HICON.
fn make_icon(rgba: &[u8], size: u32) -> HICON {
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size as i32,
            biHeight: -(size as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(std::ptr::null_mut(), &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        if color.is_null() || bits.is_null() {
            return std::ptr::null_mut();
        }
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, (size * size * 4) as usize);
        for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = s[3];
        }
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, std::ptr::null());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}
