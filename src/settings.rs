use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub nickname: String,
    pub bind_ip: String,
    pub host_addr: String,
    pub port: u16,
    pub password: String,

    // ---- voice ----
    pub input_device: String,
    pub output_device: String,
    pub input_gain_db: f32,
    pub input_volume: f32,
    pub output_volume: f32,
    pub noise_suppression: bool,
    /// "vad" | "ptt" | "always"
    pub input_mode: String,
    pub vad_threshold_db: f32,
    pub vad_hold_ms: u32,
    pub ptt_key: u32,
    pub ptt_release_ms: u32,
    pub opus_bitrate: u32,
    pub opus_frame_ms: u32,
    pub opus_fec: bool,
    pub opus_loss_perc: u8,
    pub jitter_target_ms: u32,
    pub jitter_max_ms: u32,
    pub user_volumes: HashMap<String, f32>,
    pub stream_volumes: HashMap<String, f32>,
    pub agc: bool,
    pub agc_target_db: f32,
    pub mute_key: u32,
    pub deafen_key: u32,

    // ---- profile / appearance / notifications ----
    pub color: u32,
    pub status: String,
    pub about: String,
    pub ui_scale: f32,
    pub compact: bool,
    pub clock24: bool,
    pub relative_time: bool,
    pub sfx_volume: f32,
    pub sfx_voice: bool,
    pub sfx_message: bool,
    pub sfx_mention: bool,
    pub sfx_mute: bool,
    pub presence: u8,
    /// "all" | "mentions" | "none"
    pub notify_mode: String,
    pub flash_taskbar: bool,
    pub show_members: bool,
    pub show_dev: bool,
    pub theme: String,
    pub accent: u32,
    pub text_scale: f32,
    pub high_contrast: bool,
    pub reduce_motion: bool,
    pub custom_titlebar: bool,
    pub pip_pos: Option<(f32, f32)>,
    /// background: "solid" | "gradient" | "image"
    pub bg_mode: String,
    /// gradient stops (2-3 colours) and angle in degrees
    pub bg_colors: Vec<u32>,
    pub bg_angle: f32,
    /// background picture (copied into the data folder)
    pub bg_image: String,
    /// darkens the gradient / picture so text stays readable (0..1)
    pub bg_dim: f32,
    /// how opaque panels are over a gradient / picture (0..1)
    pub panel_alpha: f32,
    /// themes the user made in the colour editor
    pub custom_themes: Vec<ThemeTokens>,
    /// emoji used recently, newest first (quick reactions + picker)
    pub emoji_recent: Vec<String>,
    /// one-time migrations already applied (missing in old files = 0, so they run)
    #[serde(default)]
    pub settings_rev: u32,

    // ---- startup / tray ----
    pub close_to_tray: bool,
    pub autostart: bool,
    pub auto_host: bool,
    pub auto_join: bool,

    // ---- screen share ----
    pub encoder: String,
    /// "ddagrab" | "gdigrab"
    pub capture: String,
    /// share just this window (by title); empty = the whole screen
    pub capture_window: String,
    pub monitor: u32,
    /// 0 = native, otherwise output height
    pub out_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// "cbr" | "vbr" | "cq"
    pub rate_control: String,
    pub cq: u32,
    pub preset: String,
    pub gop_seconds: f32,
    pub vbv_ms: u32,
    pub draw_mouse: bool,
    pub share_audio: bool,
    /// fall back to whole-system sound capture (includes the voice chat → echo) when per-app
    /// capture isn't available
    pub full_loopback: bool,
    /// stream sound: "all" (every app except voice apps / routers) or "app:<exe>"
    pub stream_audio_source: String,
    /// apps left out of stream sound (found replaying the streamer's voice, or removed by hand)
    pub stream_audio_exclude: Vec<String>,
    pub stream_audio_kbps: u32,

    // ---- developer ----
    pub ffmpeg_path: String,
    pub ffmpeg_loglevel: String,
    pub extra_encoder_args: String,
    pub custom_encoder_cmd: String,
    /// "auto" | "cuda" | "d3d11va" | "dxva2" | "none"
    pub decoder_hwaccel: String,
    pub extra_decoder_args: String,
    pub video_queue_frames: usize,
    pub tcp_nodelay: bool,
    pub file_port: u16,
    #[serde(rename = "stream_stats")]
    pub show_stats: bool,
    pub high_priority: bool,
    pub firewall_path: String,

    // ---- identity / chat extras ----
    /// stable random id for contacts, DMs and saved roles
    pub uid: String,
    pub dm_port: u16,
    pub klipy_key: String,
    pub link_previews: bool,
    /// stop decoding your own stream preview while diskurt isn't focused
    pub pause_own_preview: bool,
    pub camera: String,
    /// flip the webcam picture horizontally (like a mirror) for everyone
    pub camera_mirror: bool,
    /// camera switched off like a muted mic: nothing can turn it on until it's enabled again
    pub camera_disabled: bool,
    /// start watching screen shares / webcams in my voice channel as soon as they go live
    pub auto_watch_streams: bool,
    pub auto_watch_cams: bool,
    /// people muted just for me (by name, like the volume settings)
    pub local_mutes: Vec<String>,
    /// "auto" | "opengl" | "directx"
    pub renderer: String,
    pub pip_size: f32,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    // more global hotkeys (0 = not set)
    pub stream_key: u32,
    pub camera_key: u32,
    pub disconnect_key: u32,
    pub pip_key: u32,
}

/// A full set of theme colours (0xRRGGBB), saved from the colour editor.
#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ThemeTokens {
    pub id: String,
    pub name: String,
    pub bg: u32,
    pub panel: u32,
    pub card: u32,
    pub hover: u32,
    pub active: u32,
    pub border: u32,
    pub text: u32,
    pub strong: u32,
    pub muted: u32,
    pub faint: u32,
    pub accent: u32,
    pub dock: u32,
    pub dark: bool,
}

/// Bumped when a migration in `Settings::load` should run once on existing installs.
pub const SETTINGS_REV: u32 = 3;

impl Default for Settings {
    fn default() -> Self {
        Self {
            nickname: std::env::var("USERNAME").unwrap_or_else(|_| "user".into()),
            bind_ip: String::new(),
            host_addr: String::new(),
            port: 47800,
            password: String::new(),

            input_device: String::new(),
            output_device: String::new(),
            input_gain_db: 0.0,
            input_volume: 1.0,
            output_volume: 1.0,
            noise_suppression: true,
            input_mode: "vad".into(),
            vad_threshold_db: -50.0,
            vad_hold_ms: 350,
            ptt_key: 0x56, // V
            ptt_release_ms: 200,
            opus_bitrate: 64_000,
            opus_frame_ms: 10,
            opus_fec: true,
            opus_loss_perc: 5,
            jitter_target_ms: 40,
            jitter_max_ms: 160,
            user_volumes: HashMap::new(),
            stream_volumes: HashMap::new(),
            agc: false,
            agc_target_db: -20.0,
            mute_key: 0,
            deafen_key: 0,

            color: 0,
            status: String::new(),
            about: String::new(),
            ui_scale: 1.0,
            compact: false,
            clock24: true,
            relative_time: false,
            sfx_volume: 0.5,
            sfx_voice: true,
            sfx_message: false,
            sfx_mention: true,
            sfx_mute: true,
            presence: 0,
            notify_mode: "all".into(),
            flash_taskbar: true,
            show_members: true,
            show_dev: false,
            theme: "discord".into(),
            accent: 0,
            text_scale: 1.0,
            high_contrast: false,
            reduce_motion: false,
            custom_titlebar: true,
            pip_pos: None,
            bg_mode: "solid".into(),
            bg_colors: vec![0x5865f2, 0xeb459e],
            bg_angle: 135.0,
            bg_image: String::new(),
            bg_dim: 0.35,
            panel_alpha: 0.82,
            custom_themes: Vec::new(),
            emoji_recent: Vec::new(),
            settings_rev: SETTINGS_REV,

            close_to_tray: true,
            autostart: false,
            auto_host: false,
            auto_join: false,

            encoder: "hevc_nvenc".into(),
            capture: "ddagrab".into(),
            capture_window: String::new(),
            monitor: 0,
            out_height: 1080,
            fps: 60,
            bitrate_kbps: 2_800,
            rate_control: "cbr".into(),
            cq: 23,
            preset: "p5".into(),
            gop_seconds: 2.0,
            vbv_ms: 150,
            draw_mouse: true,
            share_audio: false,
            full_loopback: false,
            stream_audio_source: "all".into(),
            stream_audio_exclude: Vec::new(),
            stream_audio_kbps: 128,

            ffmpeg_path: String::new(),
            ffmpeg_loglevel: "error".into(),
            extra_encoder_args: String::new(),
            custom_encoder_cmd: String::new(),
            decoder_hwaccel: "auto".into(),
            extra_decoder_args: String::new(),
            video_queue_frames: 30,
            tcp_nodelay: true,
            file_port: 47801,
            show_stats: false,
            high_priority: true,
            firewall_path: String::new(),

            uid: String::new(),
            dm_port: 47810,
            klipy_key: String::new(),
            link_previews: true,
            pause_own_preview: true,
            camera: String::new(),
            camera_mirror: false,
            camera_disabled: false,
            auto_watch_streams: true,
            auto_watch_cams: true,
            local_mutes: Vec::new(),
            renderer: "auto".into(),
            pip_size: 400.0,
            avatar: None,
            banner: None,
            stream_key: 0,
            camera_key: 0,
            disconnect_key: 0,
            pip_key: 0,
        }
    }
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `%LOCALAPPDATA%\diskurt`, where the launcher installs everything.
pub fn install_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("diskurt")
}

/// Settings, contacts, DMs, the hosted server and the GIF library.
pub fn data_dir() -> PathBuf {
    // DISKURT_DATA_DIR lets a second (test) copy run with its own settings and server
    let d = std::env::var_os("DISKURT_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| install_dir().join("data"));
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn sub_dir(name: &str) -> PathBuf {
    let d = data_dir().join(name);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The user's Downloads folder.
pub fn downloads_dir() -> PathBuf {
    std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads")).filter(|p| p.exists()).unwrap_or_else(|| data_dir().join("downloads"))
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        // older portable builds kept settings next to the exe
        let legacy = exe_dir().join("diskurt-settings.json");
        let mut s: Settings = std::fs::read(path())
            .or_else(|_| std::fs::read(&legacy))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if s.settings_rev < 1 {
            // 2.3: Classic Dark became everyone's theme, Discord-style timestamps
            s.theme = "discord".into();
            s.relative_time = false;
        }
        // 2.3.3: stream sound is always "every app" (the per-app picker is gone)
        s.stream_audio_source = "all".into();
        if s.settings_rev < 2 && s.capture == "camera" {
            // 2.3.1: the camera left the Go Live picker; screen share is always a screen again
            s.capture = "ddagrab".into();
        }
        s.settings_rev = SETTINGS_REV;
        if s.uid.is_empty() {
            s.uid = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
        }
        s
    }

    pub fn save(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path(), b);
        }
    }
}
