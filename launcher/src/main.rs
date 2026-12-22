//! diskurt setup & launcher (one small exe).
//!
//! Run from anywhere (the downloaded `diskurt-setup.exe`): installs itself to
//! `%LOCALAPPDATA%\diskurt\launcher.exe`, adds Start menu / desktop shortcuts and an
//! "Apps & features" entry, then continues as the launcher.
//! As the launcher (every start): checks GitHub for a newer release and installs it before
//! diskurt opens — an outdated diskurt never starts while an update is available. Offline, the
//! installed version just starts. Also fetches ffmpeg (screen share) the first time.
//! `launcher.exe --uninstall` removes everything.

#![windows_subsystem = "windows"]

use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const REPO: &str = "MetehanDemirel/diskurt";
const NO_WINDOW: u32 = 0x0800_0000;

struct Status {
    text: String,
    /// 0..1, or negative while we don't know the size
    progress: f32,
    show: bool,
}

static STATUS: Mutex<Status> = Mutex::new(Status { text: String::new(), progress: -1.0, show: false });
static DONE: AtomicBool = AtomicBool::new(false);
static HWND_MAIN: Mutex<usize> = Mutex::new(0);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn set(text: &str, progress: f32, show: bool) {
    let mut st = STATUS.lock().unwrap();
    st.text = text.to_string();
    st.progress = progress;
    st.show |= show;
}

fn install_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("diskurt")
}

fn agent() -> ureq::Agent {
    let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(5)).timeout_read(Duration::from_secs(30)).user_agent(concat!("diskurt-launcher/", env!("CARGO_PKG_VERSION")));
    if let Ok(tls) = native_tls::TlsConnector::new() {
        b = b.tls_connector(std::sync::Arc::new(tls));
    }
    b.build()
}

fn release_url(file: &str) -> String {
    format!("https://github.com/{REPO}/releases/latest/download/{file}")
}

fn fetch_text(a: &ureq::Agent, url: &str) -> Result<String, String> {
    let r = a.get(url).call().map_err(|e| e.to_string())?;
    let mut s = String::new();
    r.into_reader().take(4096).read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s.trim().to_string())
}

fn download(a: &ureq::Agent, url: &str, to: &Path, label: &str) -> Result<(), String> {
    let r = a.get(url).call().map_err(|e| e.to_string())?;
    let total: u64 = r.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut rd = r.into_reader();
    let mut f = std::io::BufWriter::new(std::fs::File::create(to).map_err(|e| e.to_string())?);
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        let mb = |b: u64| b as f32 / 1_048_576.0;
        if total > 0 {
            set(&format!("{label} — {:.1} / {:.1} MB", mb(done), mb(total)), done as f32 / total as f32, true);
        } else {
            set(&format!("{label} — {:.1} MB", mb(done)), -1.0, true);
        }
    }
    f.flush().map_err(|e| e.to_string())?;
    if total > 0 && done != total {
        return Err("download was cut off".into());
    }
    Ok(())
}

/// Unpack the app package. `launcher.exe` is staged as `launcher.exe.new` (we're running);
/// diskurt swaps it in when it starts. `version.txt` goes last so a broken update retries.
fn extract(zip_path: &Path, install: &Path) -> Result<(), String> {
    let app = install.join("app");
    std::fs::create_dir_all(&app).map_err(|e| e.to_string())?;
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut version = None;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        if e.is_dir() {
            continue;
        }
        let Some(name) = e.enclosed_name().map(|p| p.to_path_buf()) else { continue };
        let mut bytes = Vec::with_capacity(e.size() as usize);
        e.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let fname = name.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dest = match fname.as_str() {
            "launcher.exe" => install.join("launcher.exe.new"),
            "version.txt" => {
                version = Some(bytes);
                continue;
            }
            _ => app.join(&name),
        };
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        std::fs::write(&dest, bytes).map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    if let Some(v) = version {
        std::fs::write(app.join("version.txt"), v).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn powershell(script: &str) {
    let _ = std::process::Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", script]).creation_flags(NO_WINDOW).output();
}

fn reg(args: &[&str]) {
    let _ = std::process::Command::new("reg").args(args).creation_flags(NO_WINDOW).output();
}

const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\diskurt";

fn install_self(install: &Path) -> Result<(), String> {
    set("Installing diskurt…", -1.0, true);
    std::fs::create_dir_all(install).map_err(|e| e.to_string())?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let target = install.join("launcher.exe");
    if std::fs::copy(&me, &target).is_err() {
        // an older launcher is running right now: stage it
        std::fs::copy(&me, install.join("launcher.exe.new")).map_err(|e| e.to_string())?;
    }
    let t = target.to_string_lossy().replace('\'', "''");
    let dir = install.to_string_lossy().replace('\'', "''");
    powershell(&format!(
        "$w=New-Object -ComObject WScript.Shell; foreach($d in @([Environment]::GetFolderPath('Programs'),[Environment]::GetFolderPath('Desktop'))){{ $s=$w.CreateShortcut((Join-Path $d 'diskurt.lnk')); $s.TargetPath='{t}'; $s.WorkingDirectory='{dir}'; $s.IconLocation='{t},0'; $s.Description='diskurt — voice, screen share and chat'; $s.Save() }}"
    ));
    let un = format!("\"{}\" --uninstall", target.display());
    let icon = format!("{},0", target.display());
    for (name, kind, value) in [
        ("DisplayName", "REG_SZ", "diskurt"),
        ("Publisher", "REG_SZ", "diskurt"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("DisplayIcon", "REG_SZ", icon.as_str()),
        ("UninstallString", "REG_SZ", un.as_str()),
        ("InstallLocation", "REG_SZ", &install.to_string_lossy()),
        ("URLInfoAbout", "REG_SZ", "https://github.com/MetehanDemirel/diskurt"),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ] {
        reg(&["add", UNINSTALL_KEY, "/v", name, "/t", kind, "/d", value, "/f"]);
    }
    Ok(())
}

fn app_running() -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq diskurt.exe", "/NH"])
        .creation_flags(NO_WINDOW)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_lowercase().contains("diskurt.exe"))
        .unwrap_or(false)
}

fn stop_app() {
    let _ = std::process::Command::new("taskkill").args(["/IM", "diskurt.exe", "/F"]).creation_flags(NO_WINDOW).output();
    for _ in 0..30 {
        if !app_running() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Install if needed, update if needed; returns the app to start.
fn work(setup: bool) -> Result<PathBuf, String> {
    let install = install_dir();
    if setup {
        install_self(&install)?;
    }
    let app = install.join("app");
    let exe = app.join("diskurt.exe");
    let installed = std::fs::read_to_string(app.join("version.txt")).map(|s| s.trim().to_string()).unwrap_or_default();
    let have_app = exe.exists() && !installed.is_empty();
    set("Checking for updates…", -1.0, setup);
    let a = agent();
    match fetch_text(&a, &release_url("version.txt")) {
        Ok(latest) if latest.len() < 40 && (latest != installed || !exe.exists()) => {
            let label = if have_app { format!("Updating diskurt to {latest}") } else { format!("Downloading diskurt {latest}") };
            set(&label, 0.0, true);
            let tmp = std::env::temp_dir().join(format!("diskurt-app-{latest}.zip"));
            download(&a, &release_url("diskurt-app.zip"), &tmp, &label)?;
            if app_running() {
                set("Closing the old version…", -1.0, true);
                stop_app();
            }
            set("Installing…", -1.0, true);
            extract(&tmp, &install)?;
            let _ = std::fs::remove_file(&tmp);
        }
        Ok(_) => {}
        Err(e) if !have_app => return Err(format!("Couldn't download diskurt — check your internet connection.\n\n{e}")),
        Err(_) => {} // offline: start what we have
    }
    if !app.join("ffmpeg.exe").exists() {
        let label = "Downloading the screen-share component (ffmpeg, one time)";
        set(label, 0.0, true);
        let tmp = std::env::temp_dir().join("diskurt-ffmpeg.zip");
        let ok = download(&a, &format!("https://github.com/{REPO}/releases/download/ffmpeg/ffmpeg.zip"), &tmp, label).is_ok() && extract_ffmpeg(&tmp, &app).is_ok();
        let _ = std::fs::remove_file(&tmp);
        if !ok {
            // diskurt still works; screen share stays off until the next start retries
            set("Couldn't get ffmpeg — screen share will be unavailable for now", -1.0, false);
        }
    }
    Ok(exe)
}

fn extract_ffmpeg(zip_path: &Path, app: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        if e.name().to_lowercase().ends_with("ffmpeg.exe") {
            let tmp = app.join("ffmpeg.exe.part");
            let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
            std::io::copy(&mut e, &mut out).map_err(|e| e.to_string())?;
            drop(out);
            std::fs::rename(&tmp, app.join("ffmpeg.exe")).map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    Err("ffmpeg.exe not in archive".into())
}

fn message(text: &str, flags: MESSAGEBOX_STYLE) -> i32 {
    let (t, c) = (wide(text), wide("diskurt"));
    unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), flags) }
}

fn uninstall() {
    if message("Uninstall diskurt from this PC?", MB_YESNO | MB_ICONQUESTION) != IDYES {
        return;
    }
    let wipe = message("Also delete your settings, contacts, direct messages and your saved server (chat history and shared files)?\n\nChoose No to keep them for a later reinstall.", MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES;
    stop_app();
    let install = install_dir();
    powershell("foreach($d in @([Environment]::GetFolderPath('Programs'),[Environment]::GetFolderPath('Desktop'))){ Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $d 'diskurt.lnk') }");
    reg(&["delete", UNINSTALL_KEY, "/f"]);
    reg(&["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "diskurt", "/f"]);
    let _ = std::process::Command::new("netsh").args(["advfirewall", "firewall", "delete", "rule", "name=diskurt"]).creation_flags(NO_WINDOW).output();
    let _ = std::fs::remove_dir_all(install.join("app"));
    let _ = std::fs::remove_file(install.join("launcher.exe.new"));
    if wipe {
        let _ = std::fs::remove_dir_all(install.join("data"));
    }
    // we can't delete our own exe while running: let cmd do it a moment later
    let script = format!("ping -n 3 127.0.0.1 >nul & del /f /q \"{}\" & rmdir \"{}\"", install.join("launcher.exe").display(), install.display());
    let _ = std::process::Command::new("cmd").args(["/c", &script]).creation_flags(NO_WINDOW).spawn();
    message("diskurt was removed.", MB_OK | MB_ICONINFORMATION);
}

// ---------------- window ----------------

fn dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let dc = GetDC(hwnd);
        let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32);
        ReleaseDC(hwnd, dc);
        (dpi as f32 / 96.0).max(1.0)
    }
}

unsafe fn font(px: i32, bold: bool) -> HFONT {
    let face = wide("Segoe UI");
    CreateFontW(-px, 0, 0, 0, if bold { 600 } else { 400 }, 0, 0, 0, DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32, CLEARTYPE_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32, face.as_ptr())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let k = dpi_scale(hwnd);
            let px = |v: f32| (v * k) as i32;
            let bg = CreateSolidBrush(0x001b1818);
            FillRect(dc, &rc, bg);
            DeleteObject(bg as _);
            SetBkMode(dc, TRANSPARENT as i32);
            let (text, progress) = {
                let st = STATUS.lock().unwrap();
                (st.text.clone(), st.progress)
            };
            let f1 = font(px(22.0), true);
            let old = SelectObject(dc, f1 as _);
            SetTextColor(dc, 0x00fcfaf8);
            let mut r = RECT { left: px(24.0), top: px(20.0), right: rc.right - px(24.0), bottom: px(52.0) };
            let title = wide("diskurt");
            DrawTextW(dc, title.as_ptr(), -1, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER);
            let f2 = font(px(15.0), false);
            SelectObject(dc, f2 as _);
            SetTextColor(dc, 0x00d4d4d4);
            let mut r = RECT { left: px(24.0), top: px(58.0), right: rc.right - px(24.0), bottom: px(84.0) };
            let t = wide(&text);
            DrawTextW(dc, t.as_ptr(), -1, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            SelectObject(dc, old);
            DeleteObject(f1 as _);
            DeleteObject(f2 as _);
            // progress bar (indeterminate: a sliding block)
            let bar = RECT { left: px(24.0), top: px(96.0), right: rc.right - px(24.0), bottom: px(104.0) };
            let track = CreateSolidBrush(0x002a2727);
            FillRect(dc, &bar, track);
            DeleteObject(track as _);
            let w = bar.right - bar.left;
            let fill = if progress >= 0.0 {
                RECT { left: bar.left, top: bar.top, right: bar.left + (w as f32 * progress.min(1.0)) as i32, bottom: bar.bottom }
            } else {
                let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 1600) as f32 / 1600.0;
                let x = bar.left + ((w as f32 * 1.3) * t) as i32 - w / 4;
                RECT { left: x.max(bar.left), top: bar.top, right: (x + w / 4).min(bar.right), bottom: bar.bottom }
            };
            let accent = CreateSolidBrush(0x00f8bd38);
            FillRect(dc, &fill, accent);
            DeleteObject(accent as _);
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            if DONE.load(Ordering::SeqCst) {
                DestroyWindow(hwnd);
                return 0;
            }
            if STATUS.lock().unwrap().show && IsWindowVisible(hwnd) == 0 {
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_CLOSE => {
            // closing mid-download cancels everything
            std::process::exit(1);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn run_window() {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("diskurtLauncher");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: LoadIconW(hinst, 1 as _),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let title = wide("diskurt");
        let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 0, 0, 100, 100, std::ptr::null_mut(), std::ptr::null_mut(), hinst, std::ptr::null());
        *HWND_MAIN.lock().unwrap() = hwnd as usize;
        let k = dpi_scale(hwnd);
        let (w, h) = ((480.0 * k) as i32, (170.0 * k) as i32);
        let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        SetWindowPos(hwnd, std::ptr::null_mut(), (sw - w) / 2, (sh - h) / 2, w, h, SWP_NOZORDER);
        SetTimer(hwnd, 1, 60, None);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--uninstall") {
        uninstall();
        return;
    }
    let install = install_dir();
    let me = std::env::current_exe().ok();
    let installed = install.join("launcher.exe");
    let setup = me.as_ref().map(|m| !same_file(m, &installed)).unwrap_or(true);
    let result: std::sync::Arc<Mutex<Option<Result<PathBuf, String>>>> = Default::default();
    {
        let result = result.clone();
        std::thread::spawn(move || {
            let r = work(setup);
            *result.lock().unwrap() = Some(r);
            DONE.store(true, Ordering::SeqCst);
        });
    }
    // the window only appears if something takes a while (install, update, first download)
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(800));
        STATUS.lock().unwrap().show = true;
    });
    run_window();
    let r = result.lock().unwrap().take();
    match r {
        Some(Ok(exe)) => {
            let mut cmd = std::process::Command::new(&exe);
            cmd.arg("--launched").args(&args);
            if let Some(dir) = exe.parent() {
                cmd.current_dir(dir);
            }
            match cmd.spawn() {
                Err(e) => {
                    message(&format!("Couldn't start diskurt: {e}"), MB_OK | MB_ICONERROR);
                }
                Ok(child) => watch_start(child, &exe, &args),
            }
        }
        Some(Err(e)) => {
            message(&e, MB_OK | MB_ICONERROR);
        }
        None => {}
    }
}

/// Stay around for the first seconds of the app's life: if it dies with an error, say what
/// happened (from its crash log) and offer safe mode, instead of leaving a blank nothing.
fn watch_start(mut child: std::process::Child, exe: &Path, args: &[String]) {
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(25) {
        match child.try_wait() {
            Ok(Some(status)) => {
                let code = status.code().unwrap_or(0);
                // 0 = closed normally / handed over to a running copy, 3 = restarting itself
                if code == 0 || code == 3 {
                    return;
                }
                let data = install_dir().join("data");
                let tail = |name: &str, n: usize| -> String {
                    std::fs::read_to_string(data.join(name)).map(|t| t.lines().rev().take(n).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("
")).unwrap_or_default()
                };
                let mut why = tail("crash.log", 8);
                if why.trim().is_empty() {
                    why = tail("startup.log", 5);
                }
                if why.trim().is_empty() {
                    why = format!("exit code {code:#x}");
                }
                let text = format!("diskurt stopped while starting.

{why}

Start it in safe mode (compatibility graphics)?

If this keeps happening, update your graphics driver and send this message to whoever runs your server.");
                if message(&text, MB_YESNO | MB_ICONERROR) == IDYES {
                    let mut cmd = std::process::Command::new(exe);
                    cmd.arg("--launched").arg("--safe").args(args);
                    if let Some(dir) = exe.parent() {
                        cmd.current_dir(dir);
                    }
                    let _ = cmd.spawn();
                }
                return;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(250)),
            Err(_) => return,
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}
