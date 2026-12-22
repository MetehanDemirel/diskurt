//! Making a failed start visible and recoverable (instead of a blank window nobody can explain):
//! - crashes are written to `data/crash.log` and shown in a message box;
//! - `data/startup.log` records each start (version, renderer, outcome);
//! - two renderers: OpenGL (glow) and DirectX/Vulkan (wgpu). A start that never drew a frame
//!   (marker file left behind) or that failed makes the next start use the other one, and a
//!   window that hasn't drawn after 20 s offers to restart with it right away;
//! - `--safe` forces the compatibility renderer (the launcher offers it after a failed start).

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Renderer {
    Glow,
    Wgpu,
}

impl Renderer {
    fn name(self) -> &'static str {
        match self {
            Renderer::Glow => "opengl",
            Renderer::Wgpu => "directx",
        }
    }
    fn other(self) -> Renderer {
        match self {
            Renderer::Glow => Renderer::Wgpu,
            Renderer::Wgpu => Renderer::Glow,
        }
    }
}

static DREW: AtomicBool = AtomicBool::new(false);

fn marker() -> PathBuf {
    crate::settings::data_dir().join("starting")
}

pub fn log(line: &str) {
    let p = crate::settings::data_dir().join("startup.log");
    // keep it small: start over past 64 KB
    if std::fs::metadata(&p).map(|m| m.len() > 64 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(&p);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "[{t}] {} {line}", env!("CARGO_PKG_VERSION"));
    }
}

pub fn message(text: &str, yes_no: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONERROR, MB_OK, MB_TOPMOST, MB_YESNO};
    let t: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let c: Vec<u16> = "diskurt".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), MB_ICONERROR | MB_TOPMOST | if yes_no { MB_YESNO } else { MB_OK }) == IDYES }
}

/// Panics go to crash.log; one on the main thread (the app is going down) also gets a message box.
pub fn install_crash_handler() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let msg = format!("{info}\nthread: {thread}\nversion: {}\n{}", env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        let p = crate::settings::data_dir().join("crash.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            let _ = writeln!(f, "---- {}\n{msg}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
        }
        log(&format!("crash on thread {thread}: {}", info.to_string().lines().next().unwrap_or("")));
        if thread == "main" {
            message(&format!("diskurt crashed:\n\n{}\n\nDetails were saved to\n{}", info.to_string().lines().take(6).collect::<Vec<_>>().join("\n"), p.display()), false);
        }
        default(info);
    }));
}

/// Which renderer to start with: --safe or the settings' choice, else OpenGL, unless the last
/// start never drew a frame — then the other one.
pub fn pick_renderer(s: &crate::settings::Settings, safe: bool) -> Renderer {
    let last_failed = std::fs::read_to_string(marker()).ok();
    let mut r = match s.renderer.as_str() {
        "directx" => Renderer::Wgpu,
        "opengl" => Renderer::Glow,
        _ => Renderer::Glow,
    };
    if safe {
        r = Renderer::Wgpu;
        log("safe mode: compatibility renderer");
    } else if let Some(prev) = last_failed {
        let prev = if prev.trim() == "directx" { Renderer::Wgpu } else { Renderer::Glow };
        r = prev.other();
        log(&format!("last start ({}) never drew a window — trying {}", prev.name(), r.name()));
    }
    let _ = std::fs::write(marker(), r.name());
    log(&format!("starting with {}", r.name()));
    r
}

pub fn apply_renderer(opts: &mut eframe::NativeOptions, r: Renderer) {
    opts.renderer = match r {
        Renderer::Glow => eframe::Renderer::Glow,
        Renderer::Wgpu => eframe::Renderer::Wgpu,
    };
    if r == Renderer::Wgpu {
        // DirectX 12 (or Vulkan) — not wgpu's OpenGL path, which is what we're avoiding
        if std::env::var_os("WGPU_BACKEND").is_none() {
            std::env::set_var("WGPU_BACKEND", "dx12,vulkan");
        }
        // any GPU (or Windows' software adapter) beats no window at all
        opts.hardware_acceleration = eframe::HardwareAcceleration::Preferred;
    }
}

/// The window drew its first frame: this renderer works here.
pub fn first_frame() {
    if !DREW.swap(true, Ordering::SeqCst) {
        let _ = std::fs::remove_file(marker());
        log("window drawn");
    }
}

/// 20 s without a frame: say so and offer the other renderer now.
pub fn watchdog(r: Renderer) {
    // hidden starts (tray) never draw until opened
    if std::env::args().any(|a| a == "--tray") {
        let _ = std::fs::remove_file(marker());
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(20));
        if DREW.load(Ordering::SeqCst) {
            return;
        }
        log(&format!("no frame after 20 s with {}", r.name()));
        let text = format!(
            "diskurt's window hasn't started drawing ({} graphics).\n\nThis is usually the graphics driver. Restart with {} graphics now?\n\n(Updating your graphics driver from NVIDIA / AMD / Intel also fixes it.)",
            r.name(),
            r.other().name()
        );
        if message(&text, true) {
            restart_with(r.other());
        }
    });
}

/// The renderer couldn't start at all: try the other one in a fresh process.
pub fn failed(r: Renderer, err: &str) {
    log(&format!("{} failed: {err}", r.name()));
    let p = crate::settings::data_dir().join("crash.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "---- renderer {} failed: {err}", r.name());
    }
    if r == Renderer::Glow {
        restart_with(Renderer::Wgpu);
    } else {
        let _ = std::fs::remove_file(marker());
        message(&format!("diskurt couldn't open its window:\n\n{err}\n\nPlease update your graphics driver (NVIDIA / AMD / Intel website), then start diskurt again."), false);
    }
}

fn restart_with(r: Renderer) {
    use std::os::windows::process::CommandExt;
    let _ = std::fs::write(marker(), r.other().name());
    if let Ok(exe) = std::env::current_exe() {
        let mut c = std::process::Command::new(exe);
        c.args(["--launched", "--restarted"]);
        if r == Renderer::Wgpu {
            c.arg("--safe");
        }
        let _ = c.creation_flags(0x0800_0000).spawn();
    }
    std::process::exit(3);
}
