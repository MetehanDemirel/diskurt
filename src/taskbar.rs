//! Voice-activity tray icon: while you're in a voice channel the notification-area icon becomes a
//! speech bubble with a mic — white while you're quiet, green while your voice goes out, red
//! when muted / deafened. Runs on its own thread because a hidden or minimized window doesn't run
//! the UI loop, and the tray should keep reacting while you're in a game.
//!
//! tray-icon keeps its window and icon id private, so the icon is swapped with
//! `Shell_NotifyIconW(NIM_MODIFY)` on its (hidden, "tray_icon_app" class) window of this process.

use crate::audio::Shared;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIM_MODIFY, NOTIFYICONDATAW};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, EnumWindows, GetClassNameW, GetSystemMetrics, GetWindowThreadProcessId, HICON, ICONINFO, SM_CXSMICON};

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
    audio: Mutex<Option<Arc<Shared>>>,
}

fn state() -> &'static State {
    static S: OnceLock<State> = OnceLock::new();
    S.get_or_init(|| {
        std::thread::Builder::new().name("tray-voice".into()).spawn(run).ok();
        State { voice: AtomicU8::new(0), audio: Mutex::new(None) }
    })
}

/// Called every UI frame (cheap): voice state and the audio engine to read levels from.
pub fn update(voice: Voice, audio: Option<Arc<Shared>>) {
    let s = state();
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

/// The current audio engine (for the global mute / deafen shortcuts).
pub fn audio() -> Option<Arc<Shared>> {
    state().audio.lock().clone()
}

/// Number of fill steps between silent and loud.
const STEPS: u8 = 4;

fn run() {
    let mut icons: HashMap<(u8, u8), HICON> = HashMap::new();
    let mut shown: Option<Option<(u8, u8)>> = None;
    let mut level = 0f32;
    let mut target: Option<(HWND, u32)> = None;
    let mut refreshed = Instant::now();
    loop {
        let s = state();
        let voice = s.voice.load(Ordering::Relaxed);
        let want = if voice == Voice::Off as u8 {
            level = 0.0;
            None
        } else {
            // envelope: jump up with the voice, fall back over ~300 ms
            let (talking, db) = s.audio.lock().as_ref().map(|a| (a.transmitting.load(Ordering::Relaxed), a.mic_db())).unwrap_or((false, -100.0));
            let t = if talking && voice == Voice::On as u8 { ((db + 52.0) / 32.0).clamp(0.3, 1.0) } else { 0.0 };
            level = if t > level { t } else { level * 0.75 };
            Some((voice, if level < 0.08 { 0 } else { 1 + (level * (STEPS - 1) as f32).round() as u8 }))
        };
        // re-send now and then: Explorer restarts reset the tray to the original icon
        let stale = refreshed.elapsed() > Duration::from_secs(3) && want.is_some();
        if shown != Some(want) || stale {
            if target.is_none() {
                target = find_tray();
            }
            if let Some((hwnd, uid)) = target {
                let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
                let key = want.unwrap_or((255, 0));
                let h = *icons.entry(key).or_insert_with(|| {
                    let rgba = match want {
                        Some((v, step)) => crate::icon::tray_voice_rgba(size, step as f32 / STEPS as f32, v),
                        None => crate::icon::icon_rgba(size),
                    };
                    make_icon(&rgba, size)
                });
                if !h.is_null() && set_icon(hwnd, uid, h) {
                    shown = Some(want);
                    refreshed = Instant::now();
                } else {
                    target = None;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(if voice == Voice::Off as u8 { 300 } else { 45 }));
    }
}

fn set_icon(hwnd: HWND, uid: u32, icon: HICON) -> bool {
    unsafe {
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = uid;
        nid.uFlags = NIF_ICON;
        nid.hIcon = icon;
        Shell_NotifyIconW(NIM_MODIFY, &nid) != 0
    }
}

/// tray-icon's hidden window in this process, and the icon id that answers on it.
fn find_tray() -> Option<(HWND, u32)> {
    unsafe extern "system" fn each(hwnd: HWND, out: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == GetCurrentProcessId() {
            let mut buf = [0u16; 64];
            let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())]) == "tray_icon_app" {
                *(out as *mut HWND) = hwnd;
                return 0;
            }
        }
        1
    }
    let mut hwnd: HWND = std::ptr::null_mut();
    unsafe { EnumWindows(Some(each), &mut hwnd as *mut HWND as LPARAM) };
    if hwnd.is_null() {
        return None;
    }
    // ids come from tray-icon's counter (small numbers); the one NIM_MODIFY accepts is ours
    let probe = make_icon(&crate::icon::icon_rgba(16), 16);
    let found = (1..=16).find(|uid| set_icon(hwnd, *uid, probe));
    found.map(|uid| (hwnd, uid))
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
