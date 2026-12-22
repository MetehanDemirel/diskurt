//! Remote control of a shared screen (TeamViewer-style, consent first). The streamer's app injects
//! the controller's mouse and keyboard with SendInput, mapped onto the monitor being shared.
//! Ctrl+Alt+Q on the streamer's PC always ends it.

use crate::proto::InputEv;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};

/// Desktop rectangle (left, top, width, height) of output `idx` on the display GPU.
pub fn monitor_rect(idx: u32) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Graphics::Dxgi::*;
    unsafe {
        let f = CreateDXGIFactory1::<IDXGIFactory6>().ok()?;
        let a = f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER).ok()?;
        let o = a.EnumOutputs(idx).ok()?;
        let r = o.GetDesc().ok()?.DesktopCoordinates;
        Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
    }
}

fn send(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
    }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: u32) -> INPUT {
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_MOUSE;
    i.Anonymous.mi = MOUSEINPUT { dx, dy, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    i
}

fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    let mut i: INPUT = unsafe { std::mem::zeroed() };
    i.r#type = INPUT_KEYBOARD;
    i.Anonymous.ki = KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    i
}

pub struct Injector {
    rect: (i32, i32, i32, i32),
    held: Vec<u16>,
    buttons: [bool; 3],
}

impl Injector {
    pub fn new(monitor: u32) -> Injector {
        let rect = monitor_rect(monitor).unwrap_or_else(|| unsafe { (0, 0, GetSystemMetrics(0), GetSystemMetrics(1)) });
        Injector { rect, held: Vec::new(), buttons: [false; 3] }
    }

    pub fn apply(&mut self, ev: &InputEv) {
        match ev {
            InputEv::Move { x, y } => {
                let (vx, vy, vw, vh) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) };
                let px = self.rect.0 as f32 + x.clamp(0.0, 1.0) * (self.rect.2 - 1) as f32;
                let py = self.rect.1 as f32 + y.clamp(0.0, 1.0) * (self.rect.3 - 1) as f32;
                let nx = ((px - vx as f32) * 65535.0 / (vw - 1).max(1) as f32) as i32;
                let ny = ((py - vy as f32) * 65535.0 / (vh - 1).max(1) as f32) as i32;
                send(&[mouse(nx, ny, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
            }
            InputEv::Button { b, down } => {
                let i = (*b).min(2) as usize;
                self.buttons[i] = *down;
                let f = match (i, down) {
                    (0, true) => MOUSEEVENTF_LEFTDOWN,
                    (0, false) => MOUSEEVENTF_LEFTUP,
                    (1, true) => MOUSEEVENTF_RIGHTDOWN,
                    (1, false) => MOUSEEVENTF_RIGHTUP,
                    (_, true) => MOUSEEVENTF_MIDDLEDOWN,
                    (_, false) => MOUSEEVENTF_MIDDLEUP,
                };
                send(&[mouse(0, 0, 0, f)]);
            }
            InputEv::Wheel { dx, dy } => {
                if dy.abs() > 0.0 {
                    send(&[mouse(0, 0, (dy * 120.0) as i32, MOUSEEVENTF_WHEEL)]);
                }
                if dx.abs() > 0.0 {
                    send(&[mouse(0, 0, (dx * 120.0) as i32, MOUSEEVENTF_HWHEEL)]);
                }
            }
            InputEv::Key { vk, down } => {
                // never let a remote user press the Windows key combos that lock or log off
                if *vk == 0 || *vk == 0x5B || *vk == 0x5C {
                    return;
                }
                let scan = unsafe { MapVirtualKeyW(*vk as u32, MAPVK_VK_TO_VSC) } as u16;
                let ext = matches!(*vk, 0x21..=0x28 | 0x2D | 0x2E | 0xA3 | 0xA5 | 0x6F | 0x90);
                let mut f = KEYEVENTF_SCANCODE | if ext { KEYEVENTF_EXTENDEDKEY } else { 0 };
                if !down {
                    f |= KEYEVENTF_KEYUP;
                    self.held.retain(|k| k != vk);
                } else if !self.held.contains(vk) {
                    self.held.push(*vk);
                }
                send(&[key(*vk, scan, f)]);
            }
            InputEv::Text(t) => {
                let mut v = Vec::new();
                for u in t.encode_utf16().take(256) {
                    v.push(key(0, u, KEYEVENTF_UNICODE));
                    v.push(key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
                send(&v);
            }
        }
    }

    /// Let go of anything the controller was still holding.
    pub fn release_all(&mut self) {
        for vk in std::mem::take(&mut self.held) {
            send(&[key(vk, 0, KEYEVENTF_KEYUP)]);
        }
        for (i, f) in [MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_MIDDLEUP].into_iter().enumerate() {
            if self.buttons[i] {
                send(&[mouse(0, 0, 0, f)]);
                self.buttons[i] = false;
            }
        }
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// Watches Ctrl+Alt+Q on the streamer's PC (works while diskurt is hidden or a game has focus).
pub fn guard(stop: Arc<AtomicBool>, active: Arc<AtomicBool>, ctx: egui::Context) {
    std::thread::spawn(move || {
        while active.load(Ordering::SeqCst) {
            let down = |vk: i32| unsafe { GetAsyncKeyState(vk) as u16 & 0x8000 != 0 };
            if down(0x11) && down(0x12) && down(0x51) {
                stop.store(true, Ordering::SeqCst);
                ctx.request_repaint();
                while down(0x51) {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    });
}

/// egui key → Windows virtual-key code.
pub fn vk_of(k: egui::Key) -> u16 {
    use egui::Key::*;
    match k {
        ArrowDown => 0x28,
        ArrowLeft => 0x25,
        ArrowRight => 0x27,
        ArrowUp => 0x26,
        Escape => 0x1B,
        Tab => 0x09,
        Backspace => 0x08,
        Enter => 0x0D,
        Space => 0x20,
        Insert => 0x2D,
        Delete => 0x2E,
        Home => 0x24,
        End => 0x23,
        PageUp => 0x21,
        PageDown => 0x22,
        Minus => 0xBD,
        Plus | Equals => 0xBB,
        Comma => 0xBC,
        Period => 0xBE,
        Semicolon => 0xBA,
        Slash => 0xBF,
        Backslash => 0xDC,
        OpenBracket => 0xDB,
        CloseBracket => 0xDD,
        Backtick => 0xC0,
        Quote => 0xDE,
        Num0 => 0x30,
        Num1 => 0x31,
        Num2 => 0x32,
        Num3 => 0x33,
        Num4 => 0x34,
        Num5 => 0x35,
        Num6 => 0x36,
        Num7 => 0x37,
        Num8 => 0x38,
        Num9 => 0x39,
        F1 => 0x70,
        F2 => 0x71,
        F3 => 0x72,
        F4 => 0x73,
        F5 => 0x74,
        F6 => 0x75,
        F7 => 0x76,
        F8 => 0x77,
        F9 => 0x78,
        F10 => 0x79,
        F11 => 0x7A,
        F12 => 0x7B,
        _ => {
            let n = k.name();
            if n.len() == 1 && n.as_bytes()[0].is_ascii_alphabetic() {
                n.as_bytes()[0].to_ascii_uppercase() as u16
            } else {
                0
            }
        }
    }
}
