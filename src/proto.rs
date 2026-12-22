//! Wire protocol. TCP frames are `[u32 len LE][u8 kind][payload]`.
//! UDP packets carry Opus audio and are relayed by the host.

use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};

pub const VERSION: u32 = 7;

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
/// Hosted files up to this size are kept on the host's disk across restarts.
pub const MAX_KEPT: u64 = 50 * 1024 * 1024;
pub const FILE_CHUNK: usize = 256 * 1024;

pub const FLAG_KEY: u8 = 1;
/// c2s video flag: this frame belongs to the sender's webcam stream
pub const FLAG_CAM: u8 = 2;
/// Webcam stream header, c2s: `[header]` (relayed as a K_HEADER for the camera id).
pub const K_CAM_HEADER: u8 = 6;
/// A webcam is its own stream with id `user | CAM_BIT`, watched and relayed like a screen.
pub const CAM_BIT: u16 = 0x8000;

/// Hosting tries this many consecutive ports; joining by bare IP scans the same range.
pub const PORT_RANGE: u16 = 10;

/// UDP packet types.
pub const U_REGISTER: u8 = 0; // [0][id u16][token u32]
pub const U_VOICE: u8 = 1; // c2s [1][id][token][seq u32][opus], s2c [1][id][seq][opus]
pub const U_STREAM_AUDIO: u8 = 2; // same layout as voice, stereo, only to watchers

const MAX_FRAME: usize = 16 * 1024 * 1024;

// ---- channel permissions (bit values follow Fluxer/Discord) ----
pub const P_STREAM: u64 = 1 << 9;
pub const P_VIEW: u64 = 1 << 10;
pub const P_SEND: u64 = 1 << 11;
pub const P_ATTACH: u64 = 1 << 15;
pub const P_CONNECT: u64 = 1 << 20;
pub const P_ALL: u64 = P_STREAM | P_VIEW | P_SEND | P_ATTACH | P_CONNECT;
/// (bit, label, description, applies to voice channels) for the permission editor.
pub const PERMS: &[(u64, &str, &str, Option<bool>)] = &[
    (P_VIEW, "View channel", "See the channel at all. Deny it to hide the channel.", None),
    (P_SEND, "Send messages", "Write in this channel.", Some(false)),
    (P_ATTACH, "Attach files", "Upload files, images and folders.", Some(false)),
    (P_CONNECT, "Connect", "Join this voice channel.", Some(true)),
    (P_STREAM, "Share screen", "Go live in this voice channel.", Some(true)),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StreamInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub has_audio: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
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
    /// stable per-install id (contacts, DMs, saved roles)
    #[serde(default)]
    pub uid: String,
    /// address as the host sees it, for direct messages
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub dm_port: u16,
    /// custom role ids
    #[serde(default)]
    pub roles: Vec<u32>,
    /// profile picture (square PNG/JPEG, base64)
    #[serde(default)]
    pub camera: Option<StreamInfo>,
    #[serde(default)]
    pub avatar: Option<String>,
    /// profile banner (3:1 JPEG, base64)
    #[serde(default)]
    pub banner: Option<String>,
    /// a moderator muted / deafened them for everyone
    #[serde(default)]
    pub server_muted: bool,
    #[serde(default)]
    pub server_deafened: bool,
}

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
}

/// Who a channel permission overwrite applies to.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Everyone,
    /// built-in tier: 1 moderators (and above)
    Tier(u8),
    Role(u32),
    /// one person, by uid
    User(String),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Overwrite {
    pub target: Target,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Role {
    pub id: u32,
    pub name: String,
    pub color: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Channel {
    pub id: u32,
    pub name: String,
    pub voice: bool,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub overwrites: Vec<Overwrite>,
}

/// Effective channel permissions, ported from Fluxer's `resolveChannelPermissions`:
/// the @everyone overwrite, then the union of role overwrites (deny, then allow), then the member's own.
/// Admins and the host bypass overwrites.
pub fn channel_perms(u: &UserInfo, ch: &Channel) -> u64 {
    if u.rank() >= ROLE_ADMIN {
        return P_ALL;
    }
    let mut p = P_ALL;
    if let Some(o) = ch.overwrites.iter().find(|o| o.target == Target::Everyone) {
        p &= !o.deny;
        p |= o.allow;
    }
    let (mut allow, mut deny) = (0u64, 0u64);
    for o in &ch.overwrites {
        let hit = match &o.target {
            Target::Tier(t) => u.rank() >= *t,
            Target::Role(r) => u.roles.contains(r),
            _ => false,
        };
        if hit {
            allow |= o.allow;
            deny |= o.deny;
        }
    }
    p &= !deny;
    p |= allow;
    if let Some(o) = ch.overwrites.iter().find(|o| matches!(&o.target, Target::User(x) if !u.uid.is_empty() && *x == u.uid)) {
        p &= !o.deny;
        p |= o.allow;
    }
    if p & P_VIEW == 0 {
        return 0;
    }
    p
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ServerInfo {
    pub name: String,
    /// small PNG, base64
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub roles: Vec<Role>,
    /// bytes of disk the host keeps for shared files
    #[serde(default)]
    pub quota: u64,
    #[serde(default)]
    pub used: u64,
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
    /// a packed folder (.7z) that receivers save as a .zip
    #[serde(default)]
    pub folder: bool,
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
    #[serde(default)]
    pub pinned: bool,
    /// author's uid, so saved history stays attributed after they leave
    #[serde(default)]
    pub uid: String,
    #[serde(default)]
    pub color: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum C2S {
    Hello { name: String, password: String, version: u32, #[serde(default)] uid: String, #[serde(default)] dm_port: u16 },
    Send { channel: u32, text: String, reply_to: Option<u64> },
    Edit { id: u64, text: String },
    Delete { id: u64 },
    React { id: u64, emoji: String },
    Pin { id: u64, on: bool },
    Typing { channel: u32 },
    Profile { name: String, color: u32, status: String, about: String, #[serde(default)] presence: u8, #[serde(default)] avatar: Option<String>, #[serde(default)] banner: Option<String> },
    SetRole { user: u16, role: u8 },
    State { muted: bool, deafened: bool },
    JoinVoice(Option<u32>),
    CreateChannel { name: String, voice: bool },
    DeleteChannel(u32),
    EditChannel { id: u32, name: String, topic: String, overwrites: Vec<Overwrite> },
    MoveChannel { id: u32, up: bool },
    /// drag & drop: put `id` right after `after` (None = first of its kind)
    PlaceChannel { id: u32, after: Option<u32> },
    /// moderators drag people between voice channels
    MoveUser { user: u16, channel: u32 },
    EditServer { name: String, icon: Option<String>, quota: u64 },
    SaveRole(Role),
    DeleteRole(u32),
    GiveRole { user: u16, role: u32, on: bool },
    Kick(u16),
    /// moderators: mute / deafen someone for the whole server
    ServerMute { user: u16, mute: bool, deafen: bool },
    StreamStart(StreamInfo),
    StreamStop,
    CamStart(StreamInfo),
    CamStop,
    Watch { user: u16, on: bool },
    FileOffer { channel: u32, id: u64, name: String, size: u64, port: u16, #[serde(default)] folder: bool },
    Ping(u64),
    ProbeEnd,
    UploadStart { up: u32, channel: u32, name: String, size: u64, preview: Option<String>, #[serde(default)] folder: bool },
    UploadEnd { up: u32 },
    UploadCancel { up: u32 },
    Fetch { id: u64 },
    FetchCancel { id: u64 },
    /// viewer → streamer: may I control your screen?
    ControlRequest { streamer: u16 },
    /// streamer's answer to `from`
    ControlAnswer { to: u16, ok: bool },
    /// either side ends remote control of `streamer`'s screen
    ControlStop { streamer: u16 },
    /// controller's input, relayed only while they hold control
    Input { streamer: u16, ev: InputEv },
}

/// Remote-control input. Positions are 0..1 across the shared screen.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum InputEv {
    Move { x: f32, y: f32 },
    /// 0 left, 1 right, 2 middle
    Button { b: u8, down: bool },
    Wheel { dx: f32, dy: f32 },
    /// Windows virtual-key code
    Key { vk: u16, down: bool },
    Text(String),
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub enum S2C {
    Welcome { id: u16, token: u32, udp_port: u16, users: Vec<UserInfo>, channels: Vec<Channel>, history: Vec<Message>, #[serde(default)] server: ServerInfo },
    Reject(String),
    Joined(UserInfo),
    UserUpdate(UserInfo),
    Left(u16),
    State { id: u16, muted: bool, deafened: bool },
    Voice { id: u16, channel: Option<u32> },
    /// the channels this user can see
    Channels(Vec<Channel>),
    /// history of channels that just became visible
    History(Vec<Message>),
    Server(ServerInfo),
    Message(Message),
    MessageUpdate(Message),
    MessageDeleted { id: u64, channel: u32 },
    Typing { channel: u32, user: u16 },
    Kicked,
    StreamStarted { id: u16, info: StreamInfo },
    StreamStopped(u16),
    CamStarted { id: u16, info: StreamInfo },
    CamStopped(u16),
    Pong(u64),
    ProbeResult { kbps: u32 },
    FetchDone { id: u64, ok: bool },
    Notice(String),
    /// someone started/stopped watching my stream
    Viewer { user: u16, on: bool },
    /// someone asks to control your screen
    ControlRequest { from: u16 },
    /// who controls `streamer`'s screen now (None = nobody)
    Control { streamer: u16, controller: Option<u16> },
    Input { ev: InputEv },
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
    read_frame_max(r, MAX_FRAME)
}

pub fn read_frame_max(r: &mut impl Read, max: usize) -> io::Result<(u8, Vec<u8>)> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > max {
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
