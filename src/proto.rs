//! Wire protocol. TCP frames are `[u32 len LE][u8 kind][payload]`.
//! UDP packets carry Opus audio and are relayed by the host.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const VERSION: u32 = 4;

/// JSON control message.
pub const K_CTRL: u8 = 0;
/// Video tag. c2s: `[flags][flv tag]`, s2c: `[user u16][flags][flv tag]`.
pub const K_VIDEO: u8 = 1;
/// Stream header (flv header + metadata + codec config). c2s: `[header]`, s2c: `[user u16][header]`.
pub const K_HEADER: u8 = 2;

/// Speed-test filler, c2s only. Counted by the host and discarded.
pub const K_PROBE: u8 = 3;
/// Upload chunk, c2s: `[up u32][data]`.
pub const K_UPLOAD: u8 = 4;
/// Hosted file chunk, s2c: `[id u64][offset u64][data]`.
pub const K_FILEDATA: u8 = 5;

/// Files up to this size are uploaded to the host and shown to everyone automatically.
pub const MAX_HOSTED: u64 = 100 * 1024 * 1024;
pub const FILE_CHUNK: usize = 256 * 1024;

pub const FLAG_KEY: u8 = 1;

/// Hosting tries this many consecutive ports; joining by bare IP scans the same range.
pub const PORT_RANGE: u16 = 10;

/// UDP packet types.
pub const U_REGISTER: u8 = 0; // [0][id u16][token u32]
pub const U_VOICE: u8 = 1; // c2s [1][id][token][seq u32][opus], s2c [1][id][seq][opus]
pub const U_STREAM_AUDIO: u8 = 2; // same layout as voice, stereo, only to watchers

const MAX_FRAME: usize = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StreamInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub has_audio: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UserInfo {
    pub id: u16,
    pub name: String,
    pub muted: bool,
    pub deafened: bool,
    pub stream: Option<StreamInfo>,
    pub voice: Option<u32>,
    pub host: bool,
    #[serde(default)]
    pub color: u32,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub joined: u64,
    /// 0 member, 1 moderator, 2 admin (the host is host)
    #[serde(default)]
    pub role: u8,
    /// 0 online, 1 idle, 2 do not disturb
    #[serde(default)]
    pub presence: u8,
}

pub const ROLE_MEMBER: u8 = 0;
pub const ROLE_MOD: u8 = 1;
pub const ROLE_ADMIN: u8 = 2;

impl UserInfo {
    /// 3 = host/owner, 2 admin, 1 moderator, 0 member
    pub fn rank(&self) -> u8 {
        if self.host { 3 } else { self.role.min(2) }
    }
    pub fn can_manage_channels(&self) -> bool {
        self.rank() >= ROLE_ADMIN
    }
    pub fn can_moderate(&self) -> bool {
        self.rank() >= ROLE_MOD
    }
    pub fn role_name(&self) -> &'static str {
        match self.rank() {
            3 => "Host",
            2 => "Admin",
            1 => "Moderator",
            _ => "Member",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub voice: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct FileMeta {
    pub id: u64,
    pub name: String,
    pub size: u64,
    pub addr: String,
    /// stored on the host (auto-delivered) instead of peer-to-peer
    #[serde(default)]
    pub hosted: bool,
    /// small JPEG/PNG thumbnail, base64 (videos)
    #[serde(default)]
    pub preview: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Message {
    pub id: u64,
    pub channel: u32,
    pub from: u16,
    pub name: String,
    pub text: String,
    /// unix seconds (host clock)
    pub ts: u64,
    pub reply_to: Option<u64>,
    pub edited: bool,
    pub reactions: Vec<(String, Vec<u16>)>,
    pub file: Option<FileMeta>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum C2S {
    Hello { name: String, password: String, version: u32 },
    Send { channel: u32, text: String, reply_to: Option<u64> },
    Edit { id: u64, text: String },
    Delete { id: u64 },
    React { id: u64, emoji: String },
    Typing { channel: u32 },
    Profile { name: String, color: u32, status: String, about: String, #[serde(default)] presence: u8 },
    SetRole { user: u16, role: u8 },
    State { muted: bool, deafened: bool },
    JoinVoice(Option<u32>),
    CreateChannel { name: String, voice: bool },
    DeleteChannel(u32),
    Kick(u16),
    StreamStart(StreamInfo),
    StreamStop,
    Watch { user: u16, on: bool },
    FileOffer { channel: u32, id: u64, name: String, size: u64, port: u16 },
    Ping(u64),
    ProbeEnd,
    UploadStart { up: u32, channel: u32, name: String, size: u64, preview: Option<String> },
    UploadEnd { up: u32 },
    UploadCancel { up: u32 },
    Fetch { id: u64 },
    FetchCancel { id: u64 },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum S2C {
    Welcome { id: u16, token: u32, udp_port: u16, users: Vec<UserInfo>, channels: Vec<Channel>, history: Vec<Message> },
    Reject(String),
    Joined(UserInfo),
    UserUpdate(UserInfo),
    Left(u16),
    State { id: u16, muted: bool, deafened: bool },
    Voice { id: u16, channel: Option<u32> },
    Channels(Vec<Channel>),
    Message(Message),
    MessageUpdate(Message),
    MessageDeleted { id: u64, channel: u32 },
    Typing { channel: u32, user: u16 },
    Kicked,
    StreamStarted { id: u16, info: StreamInfo },
    StreamStopped(u16),
    Pong(u64),
    ProbeResult { kbps: u32 },
    FetchDone { id: u64, ok: bool },
}

pub fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(payload.len() + 5);
    v.extend_from_slice(&((payload.len() + 1) as u32).to_le_bytes());
    v.push(kind);
    v.extend_from_slice(payload);
    v
}

pub fn ctrl<T: Serialize>(msg: &T) -> Vec<u8> {
    frame(K_CTRL, &serde_json::to_vec(msg).expect("serialize"))
}

pub fn read_frame(r: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "bad frame length"));
    }
    let mut kind = [0u8; 1];
    r.read_exact(&mut kind)?;
    let mut buf = vec![0u8; len - 1];
    r.read_exact(&mut buf)?;
    Ok((kind[0], buf))
}

pub fn write_raw(w: &mut impl Write, framed: &[u8]) -> io::Result<()> {
    w.write_all(framed)
}
