//! Host: accepts clients, relays control/video over TCP and voice over UDP.
//! Channels, roles, chat history and shared files (up to a disk quota) are saved in the host's
//! data folder, so the server comes back the same the next time it's hosted.

use crate::proto::*;
use crossbeam_channel::{bounded, select, unbounded, Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Messages kept per channel on disk; clients get the most recent `SENT_HISTORY`.
const KEPT_HISTORY: usize = 5000;
const SENT_HISTORY: usize = 300;
pub const DEFAULT_QUOTA: u64 = 2560 * 1024 * 1024;
/// Frames cached since the last keyframe so new viewers start instantly.
const GOP_MAX_FRAMES: usize = 900;
const GOP_MAX_BYTES: usize = 24 * 1024 * 1024;

struct Upload {
    channel: u32,
    name: String,
    size: u64,
    preview: Option<String>,
    folder: bool,
    file: std::fs::File,
    path: PathBuf,
    got: u64,
}

struct Conn {
    info: UserInfo,
    token: u32,
    ip: IpAddr,
    ctrl: Sender<Vec<u8>>,
    video: Sender<Arc<Vec<u8>>>,
    udp: Option<SocketAddr>,
    watching: HashSet<u16>,
    need_key: HashSet<u16>,
    header: Option<Arc<Vec<u8>>>,
    gop: Vec<Arc<Vec<u8>>>,
    gop_bytes: usize,
    cam_header: Option<Arc<Vec<u8>>>,
    cam_gop: Vec<Arc<Vec<u8>>>,
    cam_gop_bytes: usize,
    sock: TcpStream,
    bulk: Sender<Vec<u8>>,
    uploads: HashMap<u32, Upload>,
    fetches: HashMap<u64, Arc<AtomicBool>>,
    /// channel ids this connection can currently see
    seen: HashSet<u32>,
    /// who remotely controls this user's shared screen
    controller: Option<u16>,
    /// who asked to control it (pending consent)
    asked: HashSet<u16>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct SavedMember {
    name: String,
    role: u8,
    roles: Vec<u32>,
}

#[derive(Serialize, Deserialize, Clone)]
struct StoredFile {
    id: u64,
    name: String,
    size: u64,
    /// deleted when the server stops (too big to keep)
    temp: bool,
}

/// What goes to `state.json`.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    info: ServerInfo,
    channels: Vec<Channel>,
    messages: Vec<Message>,
    next_channel: u32,
    next_msg: u64,
    next_file: u64,
    next_role: u32,
    members: HashMap<String, SavedMember>,
    files: Vec<StoredFile>,
}

/// First-time setup chosen in the host wizard.
pub struct Setup {
    pub name: String,
    pub icon: Option<String>,
    pub channels: Vec<(String, bool)>,
    pub quota: u64,
}

struct State {
    conns: HashMap<u16, Conn>,
    next_id: u16,
    password: String,
    queue: usize,
    nodelay: bool,
    info: ServerInfo,
    channels: Vec<Channel>,
    next_channel: u32,
    messages: HashMap<u32, VecDeque<Message>>,
    next_msg: u64,
    next_role: u32,
    host_taken: bool,
    admin_key: Option<String>,
    files: VecDeque<StoredFile>,
    next_file: u64,
    members: HashMap<String, SavedMember>,
    dir: PathBuf,
    dirty: bool,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn default_channels() -> Vec<Channel> {
    let ch = |id, name: &str, voice| Channel { id, name: name.into(), voice, topic: String::new(), overwrites: Vec::new() };
    vec![ch(1, "general", false), ch(2, "clips-and-files", false), ch(3, "Lounge", true), ch(4, "Gaming", true)]
}

fn state_path(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn files_dir(dir: &Path) -> PathBuf {
    dir.join("files")
}

/// True once a server has been set up in `dir` (the wizard only runs the first time).
pub fn has_data(dir: &Path) -> bool {
    state_path(dir).exists()
}

/// Write the initial state chosen in the setup wizard.
pub fn init_data(dir: &Path, setup: Setup) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut channels = Vec::new();
    for (i, (name, voice)) in setup.channels.into_iter().enumerate() {
        let name = if voice { name } else { name.to_lowercase().replace(' ', "-") };
        channels.push(Channel { id: i as u32 + 1, name, voice, topic: String::new(), overwrites: Vec::new() });
    }
    if channels.is_empty() {
        channels = default_channels();
    }
    let saved = Saved {
        info: ServerInfo { name: setup.name, icon: setup.icon, roles: Vec::new(), quota: setup.quota, used: 0 },
        next_channel: channels.len() as u32 + 1,
        channels,
        next_msg: 1,
        next_file: 1,
        next_role: 1,
        ..Default::default()
    };
    std::fs::write(state_path(dir), serde_json::to_vec_pretty(&saved)?)?;
    Ok(())
}

impl State {
    fn load(dir: PathBuf) -> State {
        let saved: Saved = std::fs::read(state_path(&dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let _ = std::fs::create_dir_all(files_dir(&dir));
        let channels = if saved.channels.is_empty() { default_channels() } else { saved.channels };
        let mut messages: HashMap<u32, VecDeque<Message>> = HashMap::new();
        for mut m in saved.messages {
            // session ids from a previous run mean nothing now; authorship lives in `uid`
            m.from = 0;
            m.reactions.iter_mut().for_each(|r| r.1.clear());
            m.reactions.retain(|_| false);
            messages.entry(m.channel).or_default().push_back(m);
        }
        // temp (too big to keep) files and stray partial uploads from last time are gone
        let files: VecDeque<StoredFile> = saved.files.into_iter().filter(|f| !f.temp && files_dir(&dir).join(f.id.to_string()).exists()).collect();
        if let Ok(rd) = std::fs::read_dir(files_dir(&dir)) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if !files.iter().any(|f| f.id.to_string() == n) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        let mut info = saved.info;
        if info.quota == 0 {
            info.quota = DEFAULT_QUOTA;
        }
        let next_channel = saved.next_channel.max(channels.iter().map(|c| c.id + 1).max().unwrap_or(1));
        let next_msg = saved.next_msg.max(messages.values().flat_map(|q| q.iter().map(|m| m.id + 1)).max().unwrap_or(1));
        let next_file = saved.next_file.max(files.iter().map(|f| f.id + 1).max().unwrap_or(1));
        let next_role = saved.next_role.max(info.roles.iter().map(|r| r.id + 1).max().unwrap_or(1));
        let mut st = State {
            conns: HashMap::new(),
            next_id: 1,
            password: String::new(),
            queue: 30,
            nodelay: true,
            info,
            channels,
            next_channel,
            messages,
            next_msg,
            next_role,
            host_taken: false,
            admin_key: None,
            files,
            next_file,
            members: saved.members,
            dir,
            dirty: false,
        };
        st.info.used = st.files.iter().map(|f| f.size).sum();
        st
    }

    fn snapshot(&self) -> Saved {
        let mut messages: Vec<Message> = self.messages.values().flat_map(|q| q.iter().cloned()).collect();
        messages.sort_by_key(|m| m.id);
        Saved {
            info: self.info.clone(),
            channels: self.channels.clone(),
            messages,
            next_channel: self.next_channel,
            next_msg: self.next_msg,
            next_file: self.next_file,
            next_role: self.next_role,
            members: self.members.clone(),
            files: self.files.iter().cloned().collect(),
        }
    }

    fn send_to(&self, id: u16, msg: &S2C) {
        if let Some(c) = self.conns.get(&id) {
            let _ = c.ctrl.send(ctrl(msg));
        }
    }

    fn broadcast(&self, msg: &S2C, except: Option<u16>) {
        let f = ctrl(msg);
        for (id, c) in &self.conns {
            if Some(*id) != except {
                let _ = c.ctrl.send(f.clone());
            }
        }
    }

    /// Only to people who can see `channel`.
    fn broadcast_ch(&self, msg: &S2C, channel: u32, except: Option<u16>) {
        let f = ctrl(msg);
        for (id, c) in &self.conns {
            if Some(*id) != except && c.seen.contains(&channel) {
                let _ = c.ctrl.send(f.clone());
            }
        }
    }

    fn rank(&self, id: u16) -> u8 {
        self.conns.get(&id).map(|c| c.info.rank()).unwrap_or(0)
    }

    fn perms(&self, id: u16, channel: u32) -> u64 {
        match (self.conns.get(&id), self.channels.iter().find(|c| c.id == channel)) {
            (Some(c), Some(ch)) => channel_perms(&c.info, ch),
            _ => 0,
        }
    }

    fn visible(&self, u: &UserInfo) -> Vec<Channel> {
        let admin = u.rank() >= ROLE_ADMIN;
        self.channels
            .iter()
            .filter(|ch| channel_perms(u, ch) & P_VIEW != 0)
            .map(|ch| {
                let mut ch = ch.clone();
                // only managers need to see who's allowed where
                if !admin {
                    ch.overwrites.clear();
                }
                ch
            })
            .collect()
    }

    fn history(&self, chans: &HashSet<u32>) -> Vec<Message> {
        let mut out = Vec::new();
        for (ch, q) in &self.messages {
            if chans.contains(ch) {
                let skip = q.len().saturating_sub(SENT_HISTORY);
                out.extend(q.iter().skip(skip).cloned());
            }
        }
        out
    }

    /// Re-send everyone their visible channels after channels, roles or permissions changed.
    fn refresh_visibility(&mut self) {
        let ids: Vec<u16> = self.conns.keys().copied().collect();
        let mut voice_kicks = Vec::new();
        for id in ids {
            let info = self.conns[&id].info.clone();
            let vis = self.visible(&info);
            let now: HashSet<u32> = vis.iter().map(|c| c.id).collect();
            let fresh: HashSet<u32> = now.difference(&self.conns[&id].seen).copied().collect();
            let hist = if fresh.is_empty() { Vec::new() } else { self.history(&fresh) };
            if let Some(v) = info.voice {
                if self.perms(id, v) & P_CONNECT == 0 {
                    voice_kicks.push(id);
                }
            }
            let c = self.conns.get_mut(&id).unwrap();
            c.seen = now;
            let _ = c.ctrl.send(ctrl(&S2C::Channels(vis)));
            if !hist.is_empty() {
                let _ = c.ctrl.send(ctrl(&S2C::History(hist)));
            }
        }
        for id in voice_kicks {
            if let Some(c) = self.conns.get_mut(&id) {
                c.info.voice = None;
            }
            self.broadcast(&S2C::Voice { id, channel: None }, None);
        }
        self.dirty = true;
    }

    fn find_msg(&mut self, id: u64) -> Option<&mut Message> {
        self.messages.values_mut().flat_map(|q| q.iter_mut()).find(|m| m.id == id)
    }

    fn owns(&self, id: u16, m: &Message) -> bool {
        let uid = self.conns.get(&id).map(|c| c.info.uid.as_str()).unwrap_or("");
        (!uid.is_empty() && m.uid == uid) || (m.from == id && m.from != 0)
    }

    fn post(&mut self, mut m: Message) {
        m.id = self.next_msg;
        self.next_msg += 1;
        m.ts = unix_now();
        if let Some(c) = self.conns.get(&m.from) {
            m.uid = c.info.uid.clone();
            m.color = c.info.color;
        }
        let q = self.messages.entry(m.channel).or_default();
        q.push_back(m.clone());
        if q.len() > KEPT_HISTORY {
            q.pop_front();
        }
        self.dirty = true;
        let ch = m.channel;
        self.broadcast_ch(&S2C::Message(m), ch, None);
    }

    fn remember(&mut self, id: u16) {
        let Some(c) = self.conns.get(&id) else { return };
        if c.info.uid.is_empty() {
            return;
        }
        let m = SavedMember { name: c.info.name.clone(), role: c.info.role, roles: c.info.roles.clone() };
        self.members.insert(c.info.uid.clone(), m);
        self.dirty = true;
    }

    fn server_info(&self) -> ServerInfo {
        self.info.clone()
    }

    /// Drop the oldest shared files until we're under the quota (never `keep`).
    fn enforce_quota(&mut self, keep: u64) {
        let dir = files_dir(&self.dir);
        while self.info.used > self.info.quota {
            let Some(pos) = self.files.iter().position(|f| f.id != keep) else { break };
            let f = self.files.remove(pos).unwrap();
            let _ = std::fs::remove_file(dir.join(f.id.to_string()));
            self.info.used = self.info.used.saturating_sub(f.size);
        }
    }
}

pub struct Server {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    pub addr: SocketAddr,
}

fn save_now(st: &Mutex<State>) {
    let (snap, dir) = {
        let mut s = st.lock();
        s.dirty = false;
        (s.snapshot(), s.dir.clone())
    };
    if let Ok(b) = serde_json::to_vec(&snap) {
        let tmp = dir.join("state.json.tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, state_path(&dir));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        {
            let mut st = self.state.lock();
            for c in st.conns.values() {
                let _ = c.sock.shutdown(Shutdown::Both);
            }
            // files too big to keep only live as long as the session
            let dir = files_dir(&st.dir);
            let temp: Vec<u64> = st.files.iter().filter(|f| f.temp).map(|f| f.id).collect();
            for id in temp {
                let _ = std::fs::remove_file(dir.join(id.to_string()));
            }
            st.files.retain(|f| !f.temp);
            st.info.used = st.files.iter().map(|f| f.size).sum();
        }
        save_now(&self.state);
    }
}

impl Server {
    /// Who's here and what they're doing, for the LAN discovery beacon: (name, activity).
    pub fn activity_fn(&self) -> impl Fn() -> Vec<(String, String)> + Send + 'static {
        let st = self.state.clone();
        move || {
            let st = st.lock();
            st.conns
                .values()
                .map(|c| {
                    let room = c.info.voice.and_then(|v| st.channels.iter().find(|ch| ch.id == v)).map(|ch| ch.name.clone());
                    let what = match (&c.info.stream, room) {
                        (Some(_), Some(r)) => format!("streaming in {r}"),
                        (Some(_), None) => "streaming".to_string(),
                        (None, Some(r)) => format!("in voice · {r}"),
                        _ => String::new(),
                    };
                    (c.info.name.clone(), what)
                })
                .collect()
        }
    }
    pub fn name_fn(&self) -> impl Fn() -> String + Send + 'static {
        let st = self.state.clone();
        move || st.lock().info.name.clone()
    }
}

pub fn start(bind: IpAddr, port: u16, password: String, admin_key: Option<String>, queue: usize, nodelay: bool, dir: PathBuf) -> anyhow::Result<Server> {
    let addr = SocketAddr::new(bind, port);
    let listener = TcpListener::bind(addr)?;
    let udp = UdpSocket::bind(addr)?;
    udp.set_read_timeout(Some(Duration::from_millis(500)))?;
    let stop = Arc::new(AtomicBool::new(false));
    let mut st = State::load(dir);
    st.password = password;
    st.queue = queue.max(2);
    st.nodelay = nodelay;
    st.admin_key = admin_key.filter(|k| !k.is_empty());
    let state = Arc::new(Mutex::new(st));

    {
        let (stop, state) = (stop.clone(), state.clone());
        std::thread::Builder::new().name("srv-accept".into()).spawn(move || {
            for s in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(s) = s {
                    let state = state.clone();
                    std::thread::spawn(move || handle_conn(s, state, port));
                }
            }
        })?;
    }
    {
        let (stop, state) = (stop.clone(), state.clone());
        std::thread::Builder::new().name("srv-udp".into()).spawn(move || udp_loop(udp, state, stop))?;
    }
    {
        let (stop, state) = (stop.clone(), state.clone());
        std::thread::Builder::new().name("srv-save".into()).spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(2));
                if state.lock().dirty {
                    save_now(&state);
                }
            }
        })?;
    }
    Ok(Server { stop, state, addr })
}

fn writer(mut sock: TcpStream, ctrl_rx: Receiver<Vec<u8>>, video_rx: Receiver<Arc<Vec<u8>>>, bulk_rx: Receiver<Vec<u8>>) {
    loop {
        // priority: control > live video > file transfers
        if let Ok(m) = ctrl_rx.try_recv() {
            if write_raw(&mut sock, &m).is_err() {
                break;
            }
            continue;
        }
        if let Ok(m) = video_rx.try_recv() {
            if write_raw(&mut sock, &m).is_err() {
                break;
            }
            continue;
        }
        let res = select! {
            recv(ctrl_rx) -> m => m.map(|m| write_raw(&mut sock, &m)),
            recv(video_rx) -> m => m.map(|m| write_raw(&mut sock, &m)),
            recv(bulk_rx) -> m => m.map(|m| write_raw(&mut sock, &m)),
        };
        match res {
            Ok(Ok(())) => {}
            _ => break,
        }
    }
    let _ = sock.shutdown(Shutdown::Both);
}

fn handle_conn(mut sock: TcpStream, state: Arc<Mutex<State>>, udp_port: u16) {
    let nodelay = state.lock().nodelay;
    let _ = sock.set_nodelay(nodelay);
    let ip = match sock.peer_addr() {
        Ok(a) => a.ip(),
        Err(_) => return,
    };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(10)));
    let hello = match read_frame(&mut sock) {
        Ok((K_CTRL, p)) => serde_json::from_slice::<C2S>(&p).ok(),
        _ => None,
    };
    let Some(C2S::Hello { name, password, version, uid, dm_port }) = hello else { return };
    let _ = sock.set_read_timeout(None);

    let reject = {
        let st = state.lock();
        if version != VERSION {
            Some(format!("version mismatch (host v{VERSION}, you v{version}) — restart diskurt to update"))
        } else if !st.password.is_empty() && st.password != password && st.admin_key.as_deref() != Some(password.as_str()) {
            Some("wrong password".to_string())
        } else if !uid.is_empty() && st.conns.values().any(|c| c.info.uid == uid) {
            Some("you're already connected to this server from another window".to_string())
        } else {
            None
        }
    };
    if let Some(r) = reject {
        let _ = write_raw(&mut sock, &ctrl(&S2C::Reject(r)));
        return;
    }

    let (ctrl_tx, ctrl_rx) = unbounded();
    let (video_tx, video_rx) = bounded(state.lock().queue);
    let (bulk_tx, bulk_rx) = bounded::<Vec<u8>>(32);
    let id;
    {
        let mut st = state.lock();
        id = st.next_id;
        st.next_id = st.next_id.wrapping_add(1).max(1);
        let token: u32 = rand::random();
        let name = name.chars().take(32).collect::<String>();
        // owner: whoever presents the admin key (relay), otherwise the first connection (the hosting app)
        let host = match &st.admin_key {
            Some(k) => *k == password,
            None => !st.host_taken,
        };
        st.host_taken = true;
        let saved = st.members.get(&uid).cloned().unwrap_or_default();
        let roles: Vec<u32> = saved.roles.into_iter().filter(|r| st.info.roles.iter().any(|x| x.id == *r)).collect();
        let info = UserInfo { id, name, host, joined: unix_now(), role: saved.role, uid, ip: ip.to_string(), dm_port, roles, ..Default::default() };
        let vis = st.visible(&info);
        let seen: HashSet<u32> = vis.iter().map(|c| c.id).collect();
        let mut users: Vec<UserInfo> = st.conns.values().map(|c| c.info.clone()).collect();
        users.push(info.clone());
        let history = st.history(&seen);
        let _ = ctrl_tx.send(ctrl(&S2C::Welcome { id, token, udp_port, users, channels: vis, history, server: st.server_info() }));
        st.broadcast(&S2C::Joined(info.clone()), None);
        let Ok(wsock) = sock.try_clone() else { return };
        let Ok(ssock) = sock.try_clone() else { return };
        st.conns.insert(
            id,
            Conn {
                info,
                token,
                ip,
                ctrl: ctrl_tx,
                video: video_tx,
                udp: None,
                watching: HashSet::new(),
                need_key: HashSet::new(),
                header: None,
                gop: Vec::new(),
                gop_bytes: 0,
                cam_header: None,
                cam_gop: Vec::new(),
                cam_gop_bytes: 0,
                sock: ssock,
                bulk: bulk_tx,
                uploads: HashMap::new(),
                fetches: HashMap::new(),
                seen,
                controller: None,
                asked: HashSet::new(),
            },
        );
        st.remember(id);
        std::thread::spawn(move || writer(wsock, ctrl_rx, video_rx, bulk_rx));
    }

    let mut probe: Option<(std::time::Instant, u64)> = None;
    while let Ok((kind, payload)) = read_frame(&mut sock) {
        if kind == K_PROBE {
            let p = probe.get_or_insert((std::time::Instant::now(), 0));
            p.1 += payload.len() as u64 + 5;
            continue;
        }
        let mut st = state.lock();
        if !st.conns.contains_key(&id) {
            break; // kicked
        }
        match kind {
            K_CTRL => {
                let Ok(msg) = serde_json::from_slice::<C2S>(&payload) else { continue };
                if let C2S::ProbeEnd = msg {
                    let kbps = probe.take().map(|(t, b)| (b as f64 * 8.0 / t.elapsed().as_secs_f64().max(0.05) / 1000.0) as u32).unwrap_or(0);
                    st.send_to(id, &S2C::ProbeResult { kbps });
                    continue;
                }
                handle_ctrl(&mut st, id, msg);
            }
            K_HEADER | K_CAM_HEADER => {
                let cam = kind == K_CAM_HEADER;
                let vid = if cam { id | CAM_BIT } else { id };
                let h = Arc::new(payload);
                if let Some(c) = st.conns.get_mut(&id) {
                    if cam {
                        c.cam_header = Some(h.clone());
                        c.cam_gop.clear();
                        c.cam_gop_bytes = 0;
                    } else {
                        c.header = Some(h.clone());
                        c.gop.clear();
                        c.gop_bytes = 0;
                    }
                }
                let mut hdr = vid.to_le_bytes().to_vec();
                hdr.extend_from_slice(&h);
                let f = frame(K_HEADER, &hdr);
                for c in st.conns.values_mut() {
                    if c.watching.contains(&vid) {
                        c.need_key.insert(vid);
                        let _ = c.ctrl.send(f.clone());
                    }
                }
            }
            K_UPLOAD if payload.len() > 4 => {
                let up = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                if let Some(u) = st.conns.get_mut(&id).and_then(|c| c.uploads.get_mut(&up)) {
                    let n = (payload.len() - 4) as u64;
                    if u.got + n <= u.size && u.file.write_all(&payload[4..]).is_ok() {
                        u.got += n;
                    }
                }
            }
            K_VIDEO if !payload.is_empty() => {
                let key = payload[0] & FLAG_KEY != 0;
                let cam = payload[0] & FLAG_CAM != 0;
                let vid = if cam { id | CAM_BIT } else { id };
                let mut v = Vec::with_capacity(payload.len() + 2);
                v.extend_from_slice(&vid.to_le_bytes());
                v.extend_from_slice(&payload);
                let f = Arc::new(frame(K_VIDEO, &v));
                if let Some(me) = st.conns.get_mut(&id) {
                    let (gop, bytes) = if cam { (&mut me.cam_gop, &mut me.cam_gop_bytes) } else { (&mut me.gop, &mut me.gop_bytes) };
                    if key {
                        gop.clear();
                        *bytes = 0;
                    }
                    if !gop.is_empty() || key {
                        *bytes += f.len();
                        gop.push(f.clone());
                        if gop.len() > GOP_MAX_FRAMES || *bytes > GOP_MAX_BYTES {
                            gop.clear();
                            *bytes = 0;
                        }
                    }
                }
                for c in st.conns.values_mut() {
                    if !c.watching.contains(&vid) {
                        continue;
                    }
                    if c.need_key.contains(&vid) {
                        if !key {
                            continue;
                        }
                        c.need_key.remove(&vid);
                    }
                    if let Err(TrySendError::Full(_)) = c.video.try_send(f.clone()) {
                        c.need_key.insert(vid);
                    }
                }
            }
            _ => {}
        }
    }

    remove_conn(&mut state.lock(), id);
}

fn remove_conn(st: &mut State, id: u16) {
    let Some(c) = st.conns.remove(&id) else { return };
    for u in c.uploads.into_values() {
        drop(u.file);
        let _ = std::fs::remove_file(u.path);
    }
    for f in c.fetches.values() {
        f.store(true, Ordering::SeqCst);
    }
    let mut ended = Vec::new();
    for (sid, c) in st.conns.iter_mut() {
        c.watching.remove(&id);
        c.need_key.remove(&id);
        c.watching.remove(&(id | CAM_BIT));
        c.need_key.remove(&(id | CAM_BIT));
        c.asked.remove(&id);
        if c.controller == Some(id) {
            c.controller = None;
            ended.push(*sid);
        }
    }
    for sid in ended {
        st.broadcast(&S2C::Control { streamer: sid, controller: None }, None);
    }
    st.broadcast(&S2C::Left(id), None);
}

fn handle_ctrl(st: &mut State, id: u16, msg: C2S) {
    let name = st.conns.get(&id).map(|c| c.info.name.clone()).unwrap_or_default();
    match msg {
        C2S::Hello { .. } | C2S::ProbeEnd => {}
        C2S::Send { channel, text, reply_to } => {
            if st.perms(id, channel) & P_SEND == 0 {
                st.send_to(id, &S2C::Notice("You don't have permission to send messages there.".into()));
                return;
            }
            let text: String = text.chars().take(4000).collect();
            st.post(Message { id: 0, channel, from: id, name, text, ts: 0, reply_to, edited: false, reactions: Vec::new(), file: None, pinned: false, uid: String::new(), color: 0 });
        }
        C2S::Edit { id: mid, text } => {
            let Some(m) = st.find_msg(mid).cloned() else { return };
            if !st.owns(id, &m) {
                return;
            }
            let m = st.find_msg(mid).unwrap();
            m.text = text.chars().take(4000).collect();
            m.edited = true;
            let m = m.clone();
            st.dirty = true;
            st.broadcast_ch(&S2C::MessageUpdate(m.clone()), m.channel, None);
        }
        C2S::Delete { id: mid } => {
            let Some(m) = st.find_msg(mid).cloned() else { return };
            if !(st.owns(id, &m) || st.rank(id) >= ROLE_MOD) {
                return;
            }
            if let Some(q) = st.messages.get_mut(&m.channel) {
                q.retain(|x| x.id != mid);
            }
            st.dirty = true;
            st.broadcast_ch(&S2C::MessageDeleted { id: mid, channel: m.channel }, m.channel, None);
        }
        C2S::Pin { id: mid, on } => {
            let Some(m) = st.find_msg(mid).cloned() else { return };
            if !(st.owns(id, &m) || st.rank(id) >= ROLE_MOD) || st.perms(id, m.channel) & P_VIEW == 0 {
                return;
            }
            let m = st.find_msg(mid).unwrap();
            m.pinned = on;
            let m = m.clone();
            st.dirty = true;
            st.broadcast_ch(&S2C::MessageUpdate(m.clone()), m.channel, None);
        }
        C2S::React { id: mid, emoji } => {
            let Some(ch) = st.find_msg(mid).map(|m| m.channel) else { return };
            if st.perms(id, ch) & P_VIEW == 0 {
                return;
            }
            let m = st.find_msg(mid).unwrap();
            let emoji: String = emoji.chars().take(16).collect();
            match m.reactions.iter_mut().position(|r| r.0 == emoji) {
                Some(i) => {
                    let users = &mut m.reactions[i].1;
                    if let Some(p) = users.iter().position(|u| *u == id) {
                        users.remove(p);
                        if users.is_empty() {
                            m.reactions.remove(i);
                        }
                    } else {
                        users.push(id);
                    }
                }
                None => m.reactions.push((emoji, vec![id])),
            }
            let m = m.clone();
            st.dirty = true;
            st.broadcast_ch(&S2C::MessageUpdate(m.clone()), m.channel, None);
        }
        C2S::Typing { channel } => st.broadcast_ch(&S2C::Typing { channel, user: id }, channel, Some(id)),
        C2S::SetRole { user, role } => {
            let (me, them) = (st.rank(id), st.rank(user));
            let role = role.min(ROLE_ADMIN);
            // you can only manage people below you, and only grant roles below your own
            if me < ROLE_ADMIN || them >= me || role >= me {
                return;
            }
            let Some(c) = st.conns.get_mut(&user) else { return };
            c.info.role = role;
            let info = c.info.clone();
            st.broadcast(&S2C::UserUpdate(info), None);
            st.remember(user);
            st.refresh_visibility();
        }
        C2S::GiveRole { user, role, on } => {
            if st.rank(id) < ROLE_ADMIN || !st.info.roles.iter().any(|r| r.id == role) {
                return;
            }
            let Some(c) = st.conns.get_mut(&user) else { return };
            c.info.roles.retain(|r| *r != role);
            if on {
                c.info.roles.push(role);
            }
            let info = c.info.clone();
            st.broadcast(&S2C::UserUpdate(info), None);
            st.remember(user);
            st.refresh_visibility();
        }
        C2S::SaveRole(mut r) => {
            if st.rank(id) < ROLE_ADMIN {
                return;
            }
            r.name = r.name.trim().chars().take(32).collect();
            if r.name.is_empty() {
                return;
            }
            if r.id == 0 {
                r.id = st.next_role;
                st.next_role += 1;
                st.info.roles.push(r);
            } else if let Some(x) = st.info.roles.iter_mut().find(|x| x.id == r.id) {
                *x = r;
            }
            st.dirty = true;
            let info = st.server_info();
            st.broadcast(&S2C::Server(info), None);
        }
        C2S::DeleteRole(rid) => {
            if st.rank(id) < ROLE_ADMIN {
                return;
            }
            st.info.roles.retain(|r| r.id != rid);
            for ch in st.channels.iter_mut() {
                ch.overwrites.retain(|o| o.target != Target::Role(rid));
            }
            for m in st.members.values_mut() {
                m.roles.retain(|r| *r != rid);
            }
            let changed: Vec<UserInfo> = st
                .conns
                .values_mut()
                .filter(|c| c.info.roles.contains(&rid))
                .map(|c| {
                    c.info.roles.retain(|r| *r != rid);
                    c.info.clone()
                })
                .collect();
            for u in changed {
                st.broadcast(&S2C::UserUpdate(u), None);
            }
            let info = st.server_info();
            st.broadcast(&S2C::Server(info), None);
            st.refresh_visibility();
        }
        C2S::EditServer { name, icon, quota } => {
            if st.rank(id) < ROLE_ADMIN {
                return;
            }
            st.info.name = name.trim().chars().take(48).collect();
            st.info.icon = icon.filter(|i| i.len() < 96 * 1024);
            if st.rank(id) >= 3 && quota > 0 {
                st.info.quota = quota.clamp(256 * 1024 * 1024, 200 * 1024 * 1024 * 1024);
                st.enforce_quota(0);
            }
            st.dirty = true;
            let info = st.server_info();
            st.broadcast(&S2C::Server(info), None);
        }
        C2S::Profile { name, color, status, about, presence, avatar, banner } => {
            let name: String = name.trim().chars().filter(|c| !c.is_control()).take(32).collect();
            let Some(c) = st.conns.get_mut(&id) else { return };
            if !name.is_empty() {
                c.info.name = name;
            }
            c.info.color = color;
            c.info.status = status.chars().take(80).collect();
            c.info.about = about.chars().take(400).collect();
            c.info.presence = presence.min(2);
            c.info.avatar = avatar.filter(|a| a.len() < 256 * 1024);
            c.info.banner = banner.filter(|b| b.len() < 200 * 1024);
            let info = c.info.clone();
            st.broadcast(&S2C::UserUpdate(info), None);
            st.remember(id);
        }
        C2S::State { muted, deafened } => {
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.muted = muted;
                c.info.deafened = deafened;
            }
            st.broadcast(&S2C::State { id, muted, deafened }, None);
        }
        C2S::JoinVoice(ch) => {
            let ch = ch.filter(|v| st.channels.iter().any(|c| c.id == *v && c.voice));
            if let Some(v) = ch {
                if st.perms(id, v) & P_CONNECT == 0 {
                    st.send_to(id, &S2C::Notice("You don't have permission to join that voice channel.".into()));
                    return;
                }
            }
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.voice = ch;
            }
            st.broadcast(&S2C::Voice { id, channel: ch }, None);
        }
        C2S::CreateChannel { name, voice } => {
            if st.rank(id) < ROLE_ADMIN {
                return;
            }
            let mut name: String = name.trim().chars().take(40).collect();
            if !voice {
                name = name.to_lowercase().replace(' ', "-");
            }
            if name.is_empty() {
                return;
            }
            let cid = st.next_channel;
            st.next_channel += 1;
            st.channels.push(Channel { id: cid, name, voice, topic: String::new(), overwrites: Vec::new() });
            st.refresh_visibility();
        }
        C2S::EditChannel { id: cid, name, topic, overwrites } => {
            if st.rank(id) < ROLE_ADMIN {
                return;
            }
            let Some(ch) = st.channels.iter_mut().find(|c| c.id == cid) else { return };
            let mut name: String = name.trim().chars().take(40).collect();
            if !ch.voice {
                name = name.to_lowercase().replace(' ', "-");
            }
            if !name.is_empty() {
                ch.name = name;
            }
            ch.topic = topic.chars().take(200).collect();
            ch.overwrites = overwrites.into_iter().take(64).collect();
            st.refresh_visibility();
        }
        C2S::MoveChannel { id: cid, up } => {
            if st.rank(id) < ROLE_ADMIN {
                return;
            }
            let Some(pos) = st.channels.iter().position(|c| c.id == cid) else { return };
            let voice = st.channels[pos].voice;
            // swap with the previous/next channel of the same kind
            let other = if up {
                st.channels[..pos].iter().rposition(|c| c.voice == voice)
            } else {
                st.channels[pos + 1..].iter().position(|c| c.voice == voice).map(|i| i + pos + 1)
            };
            if let Some(o) = other {
                st.channels.swap(pos, o);
                st.refresh_visibility();
            }
        }
        C2S::PlaceChannel { id: cid, after } => {
            if st.rank(id) < ROLE_ADMIN || after == Some(cid) {
                return;
            }
            let Some(pos) = st.channels.iter().position(|c| c.id == cid) else { return };
            let ch = st.channels.remove(pos);
            let at = match after {
                Some(a) => st.channels.iter().position(|c| c.id == a).map(|i| i + 1).unwrap_or(st.channels.len()),
                None => st.channels.iter().position(|c| c.voice == ch.voice).unwrap_or(st.channels.len()),
            };
            st.channels.insert(at, ch);
            st.refresh_visibility();
        }
        C2S::MoveUser { user, channel } => {
            if st.rank(id) < ROLE_MOD || (user != id && st.rank(user) > st.rank(id)) || !st.channels.iter().any(|c| c.id == channel && c.voice) {
                return;
            }
            let Some(c) = st.conns.get_mut(&user) else { return };
            if c.info.voice.is_none() {
                return;
            }
            c.info.voice = Some(channel);
            st.broadcast(&S2C::Voice { id: user, channel: Some(channel) }, None);
        }
        C2S::DeleteChannel(cid) => {
            if st.rank(id) < ROLE_ADMIN || st.channels.len() <= 1 {
                return;
            }
            st.channels.retain(|c| c.id != cid);
            st.messages.remove(&cid);
            let moved: Vec<u16> = st
                .conns
                .values_mut()
                .filter(|c| c.info.voice == Some(cid))
                .map(|c| {
                    c.info.voice = None;
                    c.info.id
                })
                .collect();
            for u in moved {
                st.broadcast(&S2C::Voice { id: u, channel: None }, None);
            }
            st.refresh_visibility();
        }
        C2S::ServerMute { user, mute, deafen } => {
            if st.rank(id) < ROLE_MOD || user == id || st.rank(user) >= st.rank(id) {
                return;
            }
            let Some(c) = st.conns.get_mut(&user) else { return };
            c.info.server_muted = mute;
            c.info.server_deafened = deafen;
            let info = c.info.clone();
            st.broadcast(&S2C::UserUpdate(info), None);
        }
        C2S::Kick(target) => {
            if st.rank(id) < ROLE_MOD || target == id || st.rank(target) >= st.rank(id) {
                return;
            }
            if let Some(c) = st.conns.get(&target) {
                let _ = c.ctrl.send(ctrl(&S2C::Kicked));
                // Windows doesn't wake a blocked recv on shutdown, so drop them from the session now;
                // the writer still flushes "Kicked" before the socket goes away.
                let sock = c.sock.try_clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    if let Ok(s) = sock {
                        let _ = s.shutdown(Shutdown::Both);
                    }
                });
                remove_conn(st, target);
            }
        }
        C2S::StreamStart(info) => {
            if let Some(v) = st.conns.get(&id).and_then(|c| c.info.voice) {
                if st.perms(id, v) & P_STREAM == 0 {
                    st.send_to(id, &S2C::Notice("You don't have permission to share your screen in this channel.".into()));
                    return;
                }
            }
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.stream = Some(info.clone());
            }
            st.broadcast(&S2C::StreamStarted { id, info }, None);
        }
        C2S::CamStart(info) => {
            if let Some(v) = st.conns.get(&id).and_then(|c| c.info.voice) {
                if st.perms(id, v) & P_STREAM == 0 {
                    st.send_to(id, &S2C::Notice("You don't have permission to share video in this channel.".into()));
                    return;
                }
            }
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.camera = Some(info.clone());
            }
            st.broadcast(&S2C::CamStarted { id, info }, None);
        }
        C2S::CamStop => {
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.camera = None;
                c.cam_header = None;
                c.cam_gop.clear();
                c.cam_gop_bytes = 0;
            }
            st.broadcast(&S2C::CamStopped(id), None);
        }
        C2S::ControlRequest { streamer } => {
            let ok = st.conns.get(&streamer).map(|c| c.info.stream.is_some() && c.controller.is_none()).unwrap_or(false);
            let watching = st.conns.get(&id).map(|c| c.watching.contains(&streamer)).unwrap_or(false);
            if !ok || !watching || streamer == id {
                st.send_to(id, &S2C::Notice("Someone else is already controlling that screen.".into()));
                return;
            }
            if let Some(c) = st.conns.get_mut(&streamer) {
                c.asked.insert(id);
            }
            st.send_to(streamer, &S2C::ControlRequest { from: id });
        }
        C2S::ControlAnswer { to, ok } => {
            let Some(c) = st.conns.get_mut(&id) else { return };
            if !c.asked.remove(&to) {
                return;
            }
            if ok && c.controller.is_none() && c.info.stream.is_some() {
                c.controller = Some(to);
                st.broadcast(&S2C::Control { streamer: id, controller: Some(to) }, None);
            } else {
                st.send_to(to, &S2C::Notice(format!("{name} declined remote control.")));
            }
        }
        C2S::ControlStop { streamer } => {
            let Some(c) = st.conns.get_mut(&streamer) else { return };
            if c.controller.is_some() && (streamer == id || c.controller == Some(id)) {
                c.controller = None;
                st.broadcast(&S2C::Control { streamer, controller: None }, None);
            }
        }
        C2S::Input { streamer, ev } => {
            if st.conns.get(&streamer).and_then(|c| c.controller) == Some(id) {
                st.send_to(streamer, &S2C::Input { ev });
            }
        }
        C2S::StreamStop => {
            let had = st.conns.get_mut(&id).and_then(|c| c.controller.take()).is_some();
            if had {
                st.broadcast(&S2C::Control { streamer: id, controller: None }, None);
            }
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.stream = None;
                c.header = None;
                c.gop.clear();
                c.gop_bytes = 0;
            }
            st.broadcast(&S2C::StreamStopped(id), None);
        }
        C2S::Watch { user, on } => {
            let base = user & !CAM_BIT;
            let (header, gop) = st.conns.get(&base).map(|c| if user & CAM_BIT != 0 { (c.cam_header.clone(), c.cam_gop.clone()) } else { (c.header.clone(), c.gop.clone()) }).unwrap_or_default();
            if base != id {
                let was = st.conns.get(&id).map(|c| c.watching.contains(&user)).unwrap_or(false);
                if was != on && user & CAM_BIT == 0 {
                    st.send_to(base, &S2C::Viewer { user: id, on });
                }
            }
            if let Some(c) = st.conns.get_mut(&id) {
                if on {
                    c.watching.insert(user);
                    c.need_key.insert(user);
                    if let Some(h) = header {
                        let mut v = user.to_le_bytes().to_vec();
                        v.extend_from_slice(&h);
                        let _ = c.ctrl.send(frame(K_HEADER, &v));
                        // replay everything since the last keyframe so the picture appears at once
                        if !gop.is_empty() {
                            for f in gop {
                                let _ = c.ctrl.send(f.as_ref().clone());
                            }
                            c.need_key.remove(&user);
                        }
                    }
                } else {
                    c.watching.remove(&user);
                    c.need_key.remove(&user);
                }
            }
        }
        C2S::FileOffer { channel, id: fid, name: fname, size, port, folder } => {
            if st.perms(id, channel) & P_ATTACH == 0 {
                st.send_to(id, &S2C::Notice("You don't have permission to attach files there.".into()));
                return;
            }
            let Some(ip) = st.conns.get(&id).map(|c| c.ip) else { return };
            let addr = SocketAddr::new(ip, port).to_string();
            let file = Some(FileMeta { id: fid, name: fname, size, addr, hosted: false, preview: None, folder });
            st.post(Message { id: 0, channel, from: id, name, text: String::new(), ts: 0, reply_to: None, edited: false, reactions: Vec::new(), file, pinned: false, uid: String::new(), color: 0 });
        }
        C2S::UploadStart { up, channel, name, size, preview, folder } => {
            if size > MAX_HOSTED || st.perms(id, channel) & P_ATTACH == 0 {
                st.send_to(id, &S2C::Notice("You don't have permission to attach files there.".into()));
                return;
            }
            let name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
            let preview = preview.filter(|p| p.len() < 512 * 1024);
            let path = files_dir(&st.dir).join(format!("up-{id}-{up}.part"));
            let Ok(file) = std::fs::File::create(&path) else { return };
            if let Some(c) = st.conns.get_mut(&id) {
                c.uploads.insert(up, Upload { channel, name, size, preview, folder, file, path, got: 0 });
            }
        }
        C2S::UploadCancel { up } => {
            if let Some(u) = st.conns.get_mut(&id).and_then(|c| c.uploads.remove(&up)) {
                drop(u.file);
                let _ = std::fs::remove_file(u.path);
            }
        }
        C2S::UploadEnd { up } => {
            let Some(u) = st.conns.get_mut(&id).and_then(|c| c.uploads.remove(&up)) else { return };
            drop(u.file);
            if u.got != u.size {
                let _ = std::fs::remove_file(&u.path);
                return;
            }
            let fid = st.next_file;
            st.next_file += 1;
            if std::fs::rename(&u.path, files_dir(&st.dir).join(fid.to_string())).is_err() {
                let _ = std::fs::remove_file(&u.path);
                return;
            }
            st.files.push_back(StoredFile { id: fid, name: u.name.clone(), size: u.size, temp: u.size > MAX_KEPT });
            st.info.used += u.size;
            st.enforce_quota(fid);
            let file = Some(FileMeta { id: fid, name: u.name, size: u.size, addr: String::new(), hosted: true, preview: u.preview, folder: u.folder });
            st.post(Message { id: 0, channel: u.channel, from: id, name, text: String::new(), ts: 0, reply_to: None, edited: false, reactions: Vec::new(), file, pinned: false, uid: String::new(), color: 0 });
            let info = st.server_info();
            st.broadcast(&S2C::Server(info), None);
        }
        C2S::Fetch { id: fid } => {
            let path = st.files.iter().find(|f| f.id == fid).map(|f| files_dir(&st.dir).join(f.id.to_string()));
            let Some(c) = st.conns.get_mut(&id) else { return };
            let bulk = c.bulk.clone();
            let Some(path) = path else {
                let _ = c.ctrl.send(ctrl(&S2C::FetchDone { id: fid, ok: false }));
                return;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            c.fetches.insert(fid, cancel.clone());
            std::thread::spawn(move || {
                let ok = (|| -> std::io::Result<()> {
                    let mut f = std::fs::File::open(&path)?;
                    let mut buf = vec![0u8; FILE_CHUNK];
                    let mut off = 0u64;
                    loop {
                        if cancel.load(Ordering::SeqCst) {
                            return Err(std::io::Error::other("cancelled"));
                        }
                        let n = f.read(&mut buf)?;
                        if n == 0 {
                            return Ok(());
                        }
                        let mut p = Vec::with_capacity(n + 16);
                        p.extend_from_slice(&fid.to_le_bytes());
                        p.extend_from_slice(&off.to_le_bytes());
                        p.extend_from_slice(&buf[..n]);
                        bulk.send(frame(K_FILEDATA, &p)).map_err(|_| std::io::Error::other("gone"))?;
                        off += n as u64;
                    }
                })()
                .is_ok();
                let _ = bulk.send(ctrl(&S2C::FetchDone { id: fid, ok }));
            });
        }
        C2S::FetchCancel { id: fid } => {
            if let Some(f) = st.conns.get_mut(&id).and_then(|c| c.fetches.remove(&fid)) {
                f.store(true, Ordering::SeqCst);
            }
        }
        C2S::Ping(t) => st.send_to(id, &S2C::Pong(t)),
    }
}

fn udp_loop(udp: UdpSocket, state: Arc<Mutex<State>>, stop: Arc<AtomicBool>) {
    let mut buf = [0u8; 2048];
    let mut out = Vec::with_capacity(2048);
    while !stop.load(Ordering::SeqCst) {
        let (n, src) = match udp.recv_from(&mut buf) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if n < 7 {
            continue;
        }
        let p = &buf[..n];
        let id = u16::from_le_bytes([p[1], p[2]]);
        let token = u32::from_le_bytes([p[3], p[4], p[5], p[6]]);
        let mut st = state.lock();
        let Some(c) = st.conns.get_mut(&id) else { continue };
        if c.token != token {
            continue;
        }
        match p[0] {
            U_REGISTER => c.udp = Some(src),
            U_VOICE | U_STREAM_AUDIO if n > 11 => {
                if c.udp != Some(src) {
                    c.udp = Some(src);
                }
                let room = c.info.voice;
                let voice = p[0] == U_VOICE;
                if voice && (room.is_none() || c.info.server_muted) {
                    continue;
                }
                // strip token: [type][id][seq][data]
                out.clear();
                out.extend_from_slice(&p[..3]);
                out.extend_from_slice(&p[7..]);
                for (oid, o) in st.conns.iter() {
                    if *oid == id || o.info.deafened {
                        continue;
                    }
                    if voice && (o.info.voice != room || o.info.server_deafened) {
                        continue;
                    }
                    if !voice && !o.watching.contains(&id) {
                        continue;
                    }
                    if let Some(a) = o.udp {
                        let _ = udp.send_to(&out, a);
                    }
                }
            }
            _ => {}
        }
    }
}
