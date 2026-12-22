//! Global shortcuts: polled on their own thread so they work while another app (a game) has
//! focus, while diskurt is minimized and while it's hidden in the tray.
//! Mute / deafen (Ctrl+Shift+M / D) flip the audio engine directly; the other bound keys are
//! queued for the UI, which is woken up to handle them.

use parking_lot::Mutex;
use std::sync::OnceLock;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
pub enum Hotkey {
    Stream,
    Camera,
    Disconnect,
    Pip,
}

struct State {
    /// virtual-key codes for stream, camera, disconnect, pop-out (0 = not set)
    keys: Mutex<[u32; 4]>,
    /// paused while the user is recording a new binding in Settings
    paused: std::sync::atomic::AtomicBool,
    events: Mutex<Vec<Hotkey>>,
    ctx: Mutex<Option<egui::Context>>,
}

fn state() -> &'static State {
    static S: OnceLock<State> = OnceLock::new();
    S.get_or_init(|| {
        std::thread::Builder::new().name("hotkeys".into()).spawn(run).ok();
        State { keys: Mutex::new([0; 4]), paused: std::sync::atomic::AtomicBool::new(false), events: Mutex::new(Vec::new()), ctx: Mutex::new(None) }
    })
}

/// Called every UI frame: the current bindings and whether a binding is being recorded.
pub fn configure(ctx: &egui::Context, keys: [u32; 4], recording: bool) {
    let s = state();
    *s.keys.lock() = keys;
    s.paused.store(recording, std::sync::atomic::Ordering::Relaxed);
    let mut c = s.ctx.lock();
    if c.is_none() {
        *c = Some(ctx.clone());
    }
}

/// Shortcuts pressed since the last call.
pub fn take() -> Vec<Hotkey> {
    std::mem::take(&mut *state().events.lock())
}

fn run() {
    use crate::audio::key_down;
    use std::sync::atomic::Ordering;
    let mut was = [false; 6];
    loop {
        std::thread::sleep(Duration::from_millis(25));
        let s = state();
        if s.paused.load(Ordering::Relaxed) {
            continue;
        }
        let keys = *s.keys.lock();
        let combo = key_down(0x11) && key_down(0x10);
        let now = [
            keys[0] != 0 && key_down(keys[0]),
            keys[1] != 0 && key_down(keys[1]),
            keys[2] != 0 && key_down(keys[2]),
            keys[3] != 0 && key_down(keys[3]),
            combo && key_down(0x4D), // Ctrl+Shift+M
            combo && key_down(0x44), // Ctrl+Shift+D
        ];
        let mut wake = false;
        for i in 0..6 {
            if now[i] && !was[i] {
                match i {
                    0 => s.events.lock().push(Hotkey::Stream),
                    1 => s.events.lock().push(Hotkey::Camera),
                    2 => s.events.lock().push(Hotkey::Disconnect),
                    3 => s.events.lock().push(Hotkey::Pip),
                    4 | 5 => {
                        // straight to the audio engine (same path as the mute / deafen keybinds)
                        if let Some(a) = crate::taskbar::audio() {
                            if i == 4 {
                                let m = !a.muted.load(Ordering::Relaxed);
                                a.muted.store(m, Ordering::Relaxed);
                                if !m {
                                    a.deafened.store(false, Ordering::Relaxed);
                                }
                            } else {
                                let d = !a.deafened.load(Ordering::Relaxed);
                                a.deafened.store(d, Ordering::Relaxed);
                                a.muted.store(d, Ordering::Relaxed);
                            }
                            a.state_dirty.store(true, Ordering::Relaxed);
                        }
                    }
                    _ => {}
                }
                wake = true;
            }
        }
        was = now;
        if wake {
            if let Some(c) = s.ctx.lock().as_ref() {
                c.request_repaint();
            }
        }
    }
}
