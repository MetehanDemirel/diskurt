//! Host: accepts clients, relays control/video over TCP and voice over UDP.
//! Channels and recent messages live in memory only and vanish when the host leaves.

use crate::proto::*;
use crossbeam_channel::{bounded, select, unbounded, Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const HISTORY: usize = 300;
/// Total bytes of hosted files kept in RAM; oldest are dropped beyond this.
const FILES_BUDGET: usize = 2 * 1024 * 1024 * 1024;

struct Upload {
    channel: u32,
    name: String,
    size: u64,
    preview: Option<String>,
    buf: Vec<u8>,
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
    sock: TcpStream,
    bulk: Sender<Vec<u8>>,
    uploads: HashMap<u32, Upload>,
    fetches: HashMap<u64, Arc<AtomicBool>>,
}

struct State {
    conns: HashMap<u16, Conn>,
    next_id: u16,
    password: String,
    queue: usize,
    nodelay: bool,
    channels: Vec<Channel>,
    next_channel: u32,
    messages: HashMap<u32, VecDeque<Message>>,
    next_msg: u64,
    host_taken: bool,
    admin_key: Option<String>,
    files: VecDeque<(u64, String, Arc<Vec<u8>>)>,
    files_bytes: usize,
    next_file: u64,
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl State {
    fn broadcast(&self, msg: &S2C, except: Option<u16>) {
        let f = ctrl(msg);
        for (id, c) in &self.conns {
            if Some(*id) != except {
                let _ = c.ctrl.send(f.clone());
            }
        }
    }

    fn rank(&self, id: u16) -> u8 {
        self.conns.get(&id).map(|c| c.info.rank()).unwrap_or(0)
    }

    fn find_msg(&mut self, id: u64) -> Option<&mut Message> {
        self.messages.values_mut().flat_map(|q| q.iter_mut()).find(|m| m.id == id)
    }

    fn post(&mut self, mut m: Message) {
        m.id = self.next_msg;
        self.next_msg += 1;
        m.ts = unix_now();
        let q = self.messages.entry(m.channel).or_default();
        q.push_back(m.clone());
        if q.len() > HISTORY {
            q.pop_front();
        }
        self.broadcast(&S2C::Message(m), None);
    }
}

pub struct Server {
    stop: Arc<AtomicBool>,
    state: Arc<Mutex<State>>,
    pub addr: SocketAddr,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
        for c in self.state.lock().conns.values() {
            let _ = c.sock.shutdown(Shutdown::Both);
        }
    }
}

impl Server {
    /// Live list of connected names, for the LAN discovery beacon.
    pub fn names_fn(&self) -> impl Fn() -> Vec<String> + Send + 'static {
        let st = self.state.clone();
        move || st.lock().conns.values().map(|c| c.info.name.clone()).collect()
    }
}

pub fn start(bind: IpAddr, port: u16, password: String, admin_key: Option<String>, queue: usize, nodelay: bool) -> anyhow::Result<Server> {
    let addr = SocketAddr::new(bind, port);
    let listener = TcpListener::bind(addr)?;
    let udp = UdpSocket::bind(addr)?;
    udp.set_read_timeout(Some(Duration::from_millis(500)))?;
    let stop = Arc::new(AtomicBool::new(false));
    let channels = vec![
        Channel { id: 1, name: "general".into(), voice: false },
        Channel { id: 2, name: "clips-and-files".into(), voice: false },
        Channel { id: 3, name: "Lounge".into(), voice: true },
        Channel { id: 4, name: "Gaming".into(), voice: true },
    ];
    let state = Arc::new(Mutex::new(State {
        conns: HashMap::new(),
        next_id: 1,
        password,
        queue: queue.max(2),
        nodelay,
        channels,
        next_channel: 5,
        messages: HashMap::new(),
        next_msg: 1,
        host_taken: false,
        admin_key: admin_key.filter(|k| !k.is_empty()),
        files: VecDeque::new(),
        files_bytes: 0,
        next_file: 1,
    }));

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
    let Some(C2S::Hello { name, password, version }) = hello else { return };
    let _ = sock.set_read_timeout(None);

    let reject = {
        let st = state.lock();
        if version != VERSION {
            Some(format!("version mismatch (host v{VERSION}, you v{version})"))
        } else if !st.password.is_empty() && st.password != password && st.admin_key.as_deref() != Some(password.as_str()) {
            Some("wrong password".to_string())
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
        let info = UserInfo { id, name, muted: false, deafened: false, stream: None, voice: None, host, color: 0, status: String::new(), about: String::new(), joined: unix_now(), role: 0, presence: 0 };
        let mut users: Vec<UserInfo> = st.conns.values().map(|c| c.info.clone()).collect();
        users.push(info.clone());
        let history = st.messages.values().flat_map(|q| q.iter().cloned()).collect();
        let _ = ctrl_tx.send(ctrl(&S2C::Welcome { id, token, udp_port, users, channels: st.channels.clone(), history }));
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
                sock: ssock,
                bulk: bulk_tx,
                uploads: HashMap::new(),
                fetches: HashMap::new(),
            },
        );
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
                    if let Some(c) = st.conns.get(&id) {
                        let _ = c.ctrl.send(ctrl(&S2C::ProbeResult { kbps }));
                    }
                    continue;
                }
                handle_ctrl(&mut st, id, msg);
            }
            K_HEADER => {
                let h = Arc::new(payload);
                if let Some(c) = st.conns.get_mut(&id) {
                    c.header = Some(h.clone());
                }
                let mut hdr = id.to_le_bytes().to_vec();
                hdr.extend_from_slice(&h);
                let f = frame(K_HEADER, &hdr);
                for c in st.conns.values_mut() {
                    if c.watching.contains(&id) {
                        c.need_key.insert(id);
                        let _ = c.ctrl.send(f.clone());
                    }
                }
            }
            K_UPLOAD if payload.len() > 4 => {
                let up = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                if let Some(u) = st.conns.get_mut(&id).and_then(|c| c.uploads.get_mut(&up)) {
                    if (u.buf.len() + payload.len() - 4) as u64 <= u.size {
                        u.buf.extend_from_slice(&payload[4..]);
                    }
                }
            }
            K_VIDEO if !payload.is_empty() => {
                let key = payload[0] & FLAG_KEY != 0;
                let mut v = Vec::with_capacity(payload.len() + 2);
                v.extend_from_slice(&id.to_le_bytes());
                v.extend_from_slice(&payload);
                let f = Arc::new(frame(K_VIDEO, &v));
                for c in st.conns.values_mut() {
                    if !c.watching.contains(&id) {
                        continue;
                    }
                    if c.need_key.contains(&id) {
                        if !key {
                            continue;
                        }
                        c.need_key.remove(&id);
                    }
                    if let Err(TrySendError::Full(_)) = c.video.try_send(f.clone()) {
                        c.need_key.insert(id);
                    }
                }
            }
            _ => {}
        }
    }

    remove_conn(&mut state.lock(), id);
}

fn remove_conn(st: &mut State, id: u16) {
    if st.conns.remove(&id).is_none() {
        return;
    }
    for c in st.conns.values_mut() {
        c.watching.remove(&id);
        c.need_key.remove(&id);
    }
    st.broadcast(&S2C::Left(id), None);
}

fn handle_ctrl(st: &mut State, id: u16, msg: C2S) {
    let name = st.conns.get(&id).map(|c| c.info.name.clone()).unwrap_or_default();
    match msg {
        C2S::Hello { .. } | C2S::ProbeEnd => {}
        C2S::Send { channel, text, reply_to } => {
            if !st.channels.iter().any(|c| c.id == channel) {
                return;
            }
            let text: String = text.chars().take(4000).collect();
            st.post(Message { id: 0, channel, from: id, name, text, ts: 0, reply_to, edited: false, reactions: Vec::new(), file: None });
        }
        C2S::Edit { id: mid, text } => {
            let Some(m) = st.find_msg(mid) else { return };
            if m.from != id {
                return;
            }
            m.text = text.chars().take(4000).collect();
            m.edited = true;
            let m = m.clone();
            st.broadcast(&S2C::MessageUpdate(m), None);
        }
        C2S::Delete { id: mid } => {
            let host = st.rank(id) >= ROLE_MOD;
            let mut found = None;
            for (ch, q) in st.messages.iter_mut() {
                if let Some(pos) = q.iter().position(|m| m.id == mid && (m.from == id || host)) {
                    q.remove(pos);
                    found = Some(*ch);
                }
            }
            if let Some(channel) = found {
                st.broadcast(&S2C::MessageDeleted { id: mid, channel }, None);
            }
        }
        C2S::React { id: mid, emoji } => {
            let Some(m) = st.find_msg(mid) else { return };
            let emoji: String = emoji.chars().take(8).collect();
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
            st.broadcast(&S2C::MessageUpdate(m), None);
        }
        C2S::Typing { channel } => st.broadcast(&S2C::Typing { channel, user: id }, Some(id)),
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
        }
        C2S::Profile { name, color, status, about, presence } => {
            let name: String = name.trim().chars().filter(|c| !c.is_control()).take(32).collect();
            let Some(c) = st.conns.get_mut(&id) else { return };
            if !name.is_empty() {
                c.info.name = name;
            }
            c.info.color = color;
            c.info.status = status.chars().take(80).collect();
            c.info.about = about.chars().take(400).collect();
            c.info.presence = presence.min(2);
            let info = c.info.clone();
            st.broadcast(&S2C::UserUpdate(info), None);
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
            st.channels.push(Channel { id: cid, name, voice });
            let chans = st.channels.clone();
            st.broadcast(&S2C::Channels(chans), None);
        }
        C2S::DeleteChannel(cid) => {
            if st.rank(id) < ROLE_ADMIN || st.channels.len() <= 1 {
                return;
            }
            st.channels.retain(|c| c.id != cid);
            st.messages.remove(&cid);
            let moved: Vec<u16> = st.conns.values_mut().filter(|c| c.info.voice == Some(cid)).map(|c| {
                c.info.voice = None;
                c.info.id
            }).collect();
            for u in moved {
                st.broadcast(&S2C::Voice { id: u, channel: None }, None);
            }
            let chans = st.channels.clone();
            st.broadcast(&S2C::Channels(chans), None);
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
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.stream = Some(info.clone());
            }
            st.broadcast(&S2C::StreamStarted { id, info }, None);
        }
        C2S::StreamStop => {
            if let Some(c) = st.conns.get_mut(&id) {
                c.info.stream = None;
                c.header = None;
            }
            st.broadcast(&S2C::StreamStopped(id), None);
        }
        C2S::Watch { user, on } => {
            let header = st.conns.get(&user).and_then(|c| c.header.clone());
            if let Some(c) = st.conns.get_mut(&id) {
                if on {
                    c.watching.insert(user);
                    c.need_key.insert(user);
                    if let Some(h) = header {
                        let mut v = user.to_le_bytes().to_vec();
                        v.extend_from_slice(&h);
                        let _ = c.ctrl.send(frame(K_HEADER, &v));
                    }
                } else {
                    c.watching.remove(&user);
                    c.need_key.remove(&user);
                }
            }
        }
        C2S::FileOffer { channel, id: fid, name: fname, size, port } => {
            let Some(ip) = st.conns.get(&id).map(|c| c.ip) else { return };
            let addr = SocketAddr::new(ip, port).to_string();
            let file = Some(FileMeta { id: fid, name: fname, size, addr, hosted: false, preview: None });
            st.post(Message { id: 0, channel, from: id, name, text: String::new(), ts: 0, reply_to: None, edited: false, reactions: Vec::new(), file });
        }
        C2S::UploadStart { up, channel, name, size, preview } => {
            if size > MAX_HOSTED || !st.channels.iter().any(|c| c.id == channel) {
                return;
            }
            let name: String = name.chars().filter(|c| !c.is_control()).take(120).collect();
            let preview = preview.filter(|p| p.len() < 512 * 1024);
            if let Some(c) = st.conns.get_mut(&id) {
                c.uploads.insert(up, Upload { channel, name, size, preview, buf: Vec::with_capacity(size as usize) });
            }
        }
        C2S::UploadCancel { up } => {
            if let Some(c) = st.conns.get_mut(&id) {
                c.uploads.remove(&up);
            }
        }
        C2S::UploadEnd { up } => {
            let Some(u) = st.conns.get_mut(&id).and_then(|c| c.uploads.remove(&up)) else { return };
            if u.buf.len() as u64 != u.size {
                return;
            }
            let fid = st.next_file;
            st.next_file += 1;
            st.files_bytes += u.buf.len();
            st.files.push_back((fid, u.name.clone(), Arc::new(u.buf)));
            while st.files_bytes > FILES_BUDGET {
                match st.files.pop_front() {
                    Some((_, _, d)) => st.files_bytes -= d.len(),
                    None => break,
                }
            }
            let file = Some(FileMeta { id: fid, name: u.name, size: u.size, addr: String::new(), hosted: true, preview: u.preview });
            st.post(Message { id: 0, channel: u.channel, from: id, name, text: String::new(), ts: 0, reply_to: None, edited: false, reactions: Vec::new(), file });
        }
        C2S::Fetch { id: fid } => {
            let data = st.files.iter().find(|f| f.0 == fid).map(|f| f.2.clone());
            let Some(c) = st.conns.get_mut(&id) else { return };
            let bulk = c.bulk.clone();
            let Some(data) = data else {
                let _ = c.ctrl.send(ctrl(&S2C::FetchDone { id: fid, ok: false }));
                return;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            c.fetches.insert(fid, cancel.clone());
            std::thread::spawn(move || {
                let mut ok = true;
                for (i, chunk) in data.chunks(FILE_CHUNK).enumerate() {
                    if cancel.load(Ordering::SeqCst) {
                        ok = false;
                        break;
                    }
                    let mut p = Vec::with_capacity(chunk.len() + 16);
                    p.extend_from_slice(&fid.to_le_bytes());
                    p.extend_from_slice(&((i * FILE_CHUNK) as u64).to_le_bytes());
                    p.extend_from_slice(chunk);
                    if bulk.send(frame(K_FILEDATA, &p)).is_err() {
                        return;
                    }
                }
                let _ = bulk.send(ctrl(&S2C::FetchDone { id: fid, ok }));
            });
        }
        C2S::FetchCancel { id: fid } => {
            if let Some(f) = st.conns.get_mut(&id).and_then(|c| c.fetches.remove(&fid)) {
                f.store(true, Ordering::SeqCst);
            }
        }
        C2S::Ping(t) => {
            if let Some(c) = st.conns.get(&id) {
                let _ = c.ctrl.send(ctrl(&S2C::Pong(t)));
            }
        }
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
                if voice && room.is_none() {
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
                    if voice && o.info.voice != room {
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
