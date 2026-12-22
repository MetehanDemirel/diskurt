#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod appaudio;
mod audio;
mod campreview;
mod client;
mod clipboard;
mod discovery;
mod files;
mod firewall;
mod folder;
mod gifs;
mod hotkeys;
mod icon;
mod loopback;
mod net;
mod peer;
mod player;
mod preview;
mod proto;
mod remote;
mod server;
mod settings;
mod startup;
mod taskbar;
mod ui;
mod video;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Returns false if another instance is already running (and brings it to the front).
fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};
    unsafe {
        let name = wide("Local\\diskurt-single-instance");
        CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let title = wide("diskurt");
            let h = FindWindowW(std::ptr::null(), title.as_ptr());
            if !h.is_null() {
                ShowWindow(h, SW_SHOW);
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
            return false;
        }
    }
    true
}

fn main() -> eframe::Result<()> {
    // diagnostics: diskurt --selftest-loopback <out.txt> checks system-audio capture without diskurt
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "--selftest-loopback").unwrap_or(false) {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let st = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(1500));
            st.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        // play a quiet tone from this process: if exclusion works, the capture stays (near) silent
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let tone = cpal::default_host().default_output_device().and_then(|dev| {
            let cfg: cpal::StreamConfig = dev.default_output_config().ok()?.into();
            let (rate, ch) = (cfg.sample_rate.0 as f32, cfg.channels as usize);
            let mut t = 0f32;
            let s = dev
                .build_output_stream(
                    &cfg,
                    move |out: &mut [f32], _| {
                        for f in out.chunks_mut(ch) {
                            let v = (t * 440.0 * std::f32::consts::TAU / rate).sin() * 0.05;
                            t += 1.0;
                            f.iter_mut().for_each(|x| *x = v);
                        }
                    },
                    |_| {},
                    None,
                )
                .ok()?;
            s.play().ok()?;
            Some(s)
        });
        let (mut n, mut peak) = (0usize, 0f32);
        let r = loopback::capture_excluding_self(stop, || {}, |d| {
            n += d.len() / 2;
            peak = d.iter().fold(peak, |p, x| p.max(x.abs()));
        });
        drop(tone);
        let _ = std::fs::write(args.get(2).cloned().unwrap_or_else(|| "selftest.txt".into()), format!("{r:?} frames={n} peak={peak:.4} (own tone 0.05; ~0 means diskurt is excluded)"));
        return Ok(());
    }
    // diagnostics: diskurt --selftest-apps <out.txt> lists the apps playing sound and whether they'd
    // be part of stream sound
    if args.get(1).map(|a| a == "--selftest-apps").unwrap_or(false) {
        let me = std::process::id();
        let text = match appaudio::sessions() {
            Ok(apps) => apps.iter().map(|a| format!("{} (pid {}): {}", a.exe, a.pid, appaudio::skip_reason(a, me, &[]).unwrap_or("captured"))).collect::<Vec<_>>().join("
"),
            Err(e) => format!("couldn't list audio sessions: {e}"),
        };
        let _ = std::fs::write(args.get(2).cloned().unwrap_or_else(|| "apps.txt".into()), text);
        return Ok(());
    }
    // diagnostics: diskurt --selftest-mix <out.txt> runs the stream-sound mixer for 4 s while
    // diskurt itself plays 440 Hz; reports how much 440 Hz and 1000 Hz (play that from another app)
    // ended up in the mix. Expect: 1000 Hz present, 440 Hz absent.
    if args.get(1).map(|a| a == "--selftest-mix").unwrap_or(false) {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        let tone = cpal::default_host().default_output_device().and_then(|dev| {
            let cfg: cpal::StreamConfig = dev.default_output_config().ok()?.into();
            let (rate, ch) = (cfg.sample_rate.0 as f32, cfg.channels as usize);
            let mut t = 0f32;
            let s = dev.build_output_stream(&cfg, move |out: &mut [f32], _| {
                for f in out.chunks_mut(ch) {
                    let v = (t * 440.0 * std::f32::consts::TAU / rate).sin() * 0.05;
                    t += 1.0;
                    f.iter_mut().for_each(|x| *x = v);
                }
            }, |_| {}, None).ok()?;
            s.play().ok()?;
            Some(s)
        });
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = crossbeam_channel::bounded::<Vec<f32>>(1024);
        let st = stop.clone();
        let th = std::thread::spawn(move || appaudio::run(appaudio::Source::All { excluded: Vec::new() }, None, st, tx));
        std::thread::sleep(std::time::Duration::from_millis(4500));
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = th.join();
        drop(tone);
        // Goertzel power at a frequency over the left channel
        let mono: Vec<f32> = rx.try_iter().flatten().collect::<Vec<f32>>().chunks(2).map(|c| c[0]).collect();
        let power = |f: f32| {
            let k = 2.0 * (std::f32::consts::TAU * f / 48_000.0).cos();
            let (mut s1, mut s2) = (0f32, 0f32);
            for x in &mono {
                let s0 = x + k * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            ((s1 * s1 + s2 * s2 - k * s1 * s2) / mono.len().max(1) as f32).sqrt()
        };
        let peak = mono.iter().fold(0f32, |p, x| p.max(x.abs()));
        let _ = std::fs::write(args.get(2).cloned().unwrap_or_else(|| "mix.txt".into()), format!("samples={} peak={peak:.4} 440Hz={:.5} 1000Hz={:.5}", mono.len(), power(440.0), power(1000.0)));
        return Ok(());
    }
    // diagnostics: diskurt --render-voice-icons <dir> writes the taskbar voice icon frames as PNGs
    if args.get(1).map(|a| a == "--render-voice-icons").unwrap_or(false) {
        let dir = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| ".".into()));
        let _ = image::save_buffer(dir.join("app-256.png"), &icon::icon_rgba(256), 256, 256, image::ColorType::Rgba8);
        for (state, steps) in [(1u8, 6u32), (2, 0), (3, 0)] {
            for step in 0..=steps {
                for size in [32u32, 48, 256] {
                    let px = icon::tray_voice_rgba(size, step as f32 / 6.0, state);
                    let _ = image::save_buffer(dir.join(format!("voice-{state}-{step}-{size}.png")), &px, size, size, image::ColorType::Rgba8);
                }
            }
        }
        return Ok(());
    }
    // installed copies always start through the launcher, which checks for updates first
    let install = settings::install_dir();
    let launcher = install.join("launcher.exe");
    let in_install = std::env::current_exe().map(|p| p.starts_with(install.join("app"))).unwrap_or(false);
    if in_install && !args.iter().any(|a| a == "--launched") && launcher.exists() {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new(&launcher).args(&args[1..]).creation_flags(0x0800_0000).spawn();
        return Ok(());
    }
    // a launcher update ships inside the app package; swap it in now that the launcher has exited
    let staged = install.join("launcher.exe.new");
    if staged.exists() {
        std::thread::sleep(std::time::Duration::from_millis(300));
        if std::fs::rename(&staged, &launcher).is_err() {
            let _ = std::fs::copy(&staged, &launcher).map(|_| std::fs::remove_file(&staged));
        }
    }
    // a copy restarting itself (other renderer): let the old one release the single-instance lock
    if args.iter().any(|a| a == "--restarted") {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    if std::env::var_os("DISKURT_DATA_DIR").is_none() && !single_instance() {
        return Ok(());
    }
    let s = settings::Settings::load();
    let start_hidden = std::env::args().any(|a| a == "--tray");
    startup::install_crash_handler();
    let renderer = startup::pick_renderer(&s, args.iter().any(|a| a == "--safe"));
    unsafe {
        windows_sys::Win32::Media::timeBeginPeriod(1);
        if s.high_priority {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, HIGH_PRIORITY_CLASS};
            SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
        }
    }
    let icon = egui::IconData { rgba: icon::icon_rgba(256), width: 256, height: 256 };
    let mut opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("diskurt")
            .with_app_id("diskurt")
            .with_icon(std::sync::Arc::new(icon))
            .with_inner_size([1360.0, 820.0])
            .with_min_inner_size([900.0, 540.0])
            .with_visible(!start_hidden)
            .with_decorations(!s.custom_titlebar)
            .with_resizable(true)
            .with_maximized(true),
        vsync: true,
        hardware_acceleration: eframe::HardwareAcceleration::Required,
        ..Default::default()
    };
    startup::apply_renderer(&mut opts, renderer);
    startup::watchdog(renderer);
    let r = eframe::run_native("diskurt", opts, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, s, start_hidden)))));
    if let Err(e) = &r {
        startup::failed(renderer, &e.to_string());
    }
    r
}
