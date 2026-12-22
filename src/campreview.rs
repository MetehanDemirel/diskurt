//! Local webcam preview for the Camera settings page: ffmpeg reads the camera and pipes
//! 640×360 RGBA frames (letterboxed, mirrored if asked) to us. Nothing is sent anywhere.

use parking_lot::Mutex;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;

pub const W: usize = 640;
pub const H: usize = 360;

pub struct CamPreview {
    child: Child,
    /// (frame number, RGBA)
    pub frame: Arc<Mutex<Option<(u64, Vec<u8>)>>>,
    pub error: Arc<Mutex<Option<String>>>,
    /// what this preview shows: (camera, mirrored)
    pub key: (String, bool),
}

impl CamPreview {
    pub fn start(s: &crate::settings::Settings, camera: &str, mirror: bool) -> Option<CamPreview> {
        let mut vf = format!("scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2");
        if mirror {
            vf = format!("hflip,{vf}");
        }
        let mut child = Command::new(crate::video::ffmpeg_path(s))
            .args(["-hide_banner", "-loglevel", "error", "-f", "dshow", "-rtbufsize", "32M", "-i"])
            .arg(format!("video={camera}"))
            .args(["-vf", &vf, "-r", "30", "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(0x0800_0000)
            .spawn()
            .ok()?;
        let frame: Arc<Mutex<Option<(u64, Vec<u8>)>>> = Arc::new(Mutex::new(None));
        let error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let mut out = child.stdout.take()?;
        let mut err = child.stderr.take()?;
        {
            let frame = frame.clone();
            let error = error.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; W * H * 4];
                let mut n = 0u64;
                while out.read_exact(&mut buf).is_ok() {
                    n += 1;
                    *frame.lock() = Some((n, buf.clone()));
                }
                if n == 0 && error.lock().is_none() {
                    *error.lock() = Some("The camera didn't start — it may be in use by another app.".into());
                }
            });
        }
        {
            let error = error.clone();
            std::thread::spawn(move || {
                let mut s = String::new();
                let _ = err.read_to_string(&mut s);
                if let Some(line) = s.lines().rev().find(|l| !l.trim().is_empty()) {
                    *error.lock() = Some(line.chars().take(160).collect());
                }
            });
        }
        Some(CamPreview { child, frame, error, key: (camera.to_string(), mirror) })
    }
}

impl Drop for CamPreview {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}
