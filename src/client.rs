//! Session client: TCP control/video link to the host, UDP voice, viewers and the local streamer.

use crate::audio::{Engine, LiveCfg, Sfx};
use crate::files::FileService;
use crate::proto::*;
use crate::settings::Settings;
use crate::video::{Streamer, Viewer};
use crossbeam_channel::{bounded, select, unbounded, Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Session {
    pub my_id: u16,
    pub users: BTreeMap<u16, UserInfo>,
    pub channels: Vec<Channel>,
    pub messages: HashMap<u32, Vec<Message>>,
    pub typing: HashMap<(u32, u16), Instant>,
    pub unread: HashMap<u32, u32>,
    pub mentions: HashMap<u32, u32>,
    /// channel the UI is looking at (doesn't accumulate unread)
    pub viewing: u32,
    pub disconnected: Option<String>,
    pub ping_ms: Option<u32>,
    pub focused: bool,
    pub speed_running: bool,
    pub speed_kbps: Option<u32>,
    pub dnd: bool,
    /// (channel, title, body, mention) for the UI to turn into toasts
    pub notify: Vec<(u32, String, String, bool)>,
    pub sfx_voice: bool,
    pub sfx_message: bool,
    pub sfx_mention: bool,
    pub my_uid: String,
    pub server: ServerInfo,
    /// short notes from the host (permission denied etc.) for toasts
    pub notices: Vec<String>,
    /// streamer -> who remotely controls their screen
    pub controllers: HashMap<u16, u16>,
    /// people asking to control my screen
    pub control_requests: Vec<u16>,
}

impl Session {
    pub fn me(&self) -> Option<&UserInfo> {
        self.users.get(&self.my_id)
    }
    /// Was `m` written by me (this session or, via uid, an earlier one)?
    pub fn mine(&self, m: &Message) -> bool {
        (!m.uid.is_empty() && m.uid == self.my_uid) || (m.from != 0 && m.from == self.my_id)
    }
    pub fn server_name(&self) -> String {
        if !self.server.name.trim().is_empty() {
            return self.server.name.clone();
        }
        let host = self.users.values().find(|u| u.host).map(|u| u.name.clone()).unwrap_or_else(|| "host".into());
        format!("{host}'s server")
    }
    fn add_message(&mut self, m: Message) {
        if m.channel != self.viewing && m.from != self.my_id {
            *self.unread.entry(m.channel).or_default() += 1;
            let me = self.me().map(|u| format!("@{}", u.name.to_lowercase())).unwrap_or_default();
            let low = m.text.to_lowercase();
            if (!me.is_empty() && low.contains(&me)) || low.contains("@everyone") {
                *self.mentions.entry(m.channel).or_default() += 1;
            }
        }
        self.typing.remove(&(m.channel, m.from));
        self.messages.entry(m.channel).or_default().push(m);
    }
}

/// Stream info for a stream id (`user`, or `user | CAM_BIT` for their webcam).
pub fn stream_of(users: &BTreeMap<u16, UserInfo>, vid: u16) -> Option<StreamInfo> {
    let u = users.get(&(vid & !CAM_BIT))?;
    if vid & CAM_BIT != 0 { u.camera.clone() } else { u.stream.clone() }
}

pub fn local_offset_secs() -> i64 {
    use std::sync::OnceLock;
    static OFF: OnceLock<i64> = OnceLock::new();
    *OFF.get_or_init(|| {
        std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "[int][TimeZoneInfo]::Local.GetUtcOffset([DateTime]::Now).TotalSeconds"])
            .creation_flags_no_window()
            .output()
            .ok()
            .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
            .unwrap_or(0)
    })
}
trait NoWindow {
    fn creation_flags_no_window(&mut self) -> &mut Self;
}
impl NoWindow for std::process::Command {
    fn creation_flags_no_window(&mut self) -> &mut Self {
        use std::os::windows::process::CommandExt;
        self.creation_flags(0x0800_0000)
    }
}

pub struct Client {
    pub session: Arc<Mutex<Session>>,
    pub viewers: Arc<Mutex<HashMap<u16, Viewer>>>,
    pub streamer: Option<Streamer>,
    pub cam_streamer: Option<Streamer>,
    pub audio: Option<Engine>,
    pub files: Arc<FileService>,
    pub log: Arc<Mutex<Vec<String>>>,
    pub host: SocketAddr,
    ctrl_tx: Sender<Vec<u8>>,
    video_tx: Sender<Vec<u8>>,
    bulk_tx: Sender<Vec<u8>>,
    my_uploads: Arc<Mutex<Vec<(String, u64, std::path::PathBuf)>>>,
    sock: TcpStream,
    udp: Arc<UdpSocket>,
    stop: Arc<AtomicBool>,
    token: u32,
    pending_watch: Arc<Mutex<HashMap<u16, StreamInfo>>>,
    stream_alive: Arc<AtomicBool>,
    watching: Mutex<HashMap<u16, Instant>>,
    pub stream_error: Arc<Mutex<Option<String>>>,
    /// injects the controller's input while someone remotely controls my screen
    injector: Arc<Mutex<Option<crate::remote::Injector>>>,
    pub control_stop: Arc<AtomicBool>,
    control_active: Arc<AtomicBool>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.control_active.store(false, Ordering::SeqCst);
        *self.injector.lock() = None;
        self.streamer = None;
        self.cam_streamer = None;
        self.audio = None;
        self.viewers.lock().clear();
        let _ = self.sock.shutdown(Shutdown::Both);
    }
}

fn writer(mut sock: TcpStream, ctrl_rx: Receiver<Vec<u8>>, video_rx: Receiver<Vec<u8>>, bulk_rx: Receiver<Vec<u8>>) {
    loop {
        // priority: control > live video > file uploads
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
        let r = select! {
            recv(ctrl_rx) -> m => m.map(|m| write_raw(&mut sock, &m)),
            recv(video_rx) -> m => m.map(|m| write_raw(&mut sock, &m)),
            recv(bulk_rx) -> m => m.map(|m| write_raw(&mut sock, &m)),
        };
        if !matches!(r, Ok(Ok(()))) {
            break;
        }
    }
    let _ = sock.shutdown(Shutdown::Both);
}

impl Client {
    pub fn connect(s: &Settings, bind: IpAddr, host: SocketAddr, dm_port: u16, ctx: egui::Context) -> anyhow::Result<Client> {
        let mut sock = TcpStream::connect_timeout(&host, Duration::from_secs(5))?;
        sock.set_nodelay(s.tcp_nodelay)?;
        sock.write_hello(s, dm_port)?;
        sock.set_read_timeout(Some(Duration::from_secs(5)))?;
        let (kind, p) = read_frame(&mut sock)?;
        sock.set_read_timeout(None)?;
        let msg: S2C = if kind == K_CTRL { serde_json::from_slice(&p)? } else { anyhow::bail!("bad handshake") };
        let (my_id, token, udp_port, users, channels, history, server) = match msg {
            S2C::Welcome { id, token, udp_port, users, channels, history, server } => (id, token, udp_port, users, channels, history, server),
            S2C::Reject(r) => anyhow::bail!("rejected: {r}"),
            _ => anyhow::bail!("bad handshake"),
        };

        let log = Arc::new(Mutex::new(Vec::new()));
        let mut messages: HashMap<u32, Vec<Message>> = HashMap::new();
        for m in history {
            messages.entry(m.channel).or_default().push(m);
        }
        for v in messages.values_mut() {
            v.sort_by_key(|m| m.id);
        }
        let session = Arc::new(Mutex::new(Session {
            my_id,
            users: users.into_iter().map(|u| (u.id, u)).collect(),
            viewing: channels.iter().find(|c| !c.voice).map(|c| c.id).unwrap_or(0),
            channels,
            messages,
            my_uid: s.uid.clone(),
            server,
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));

        let udp = UdpSocket::bind(SocketAddr::new(bind, 0)).or_else(|_| UdpSocket::bind("0.0.0.0:0"))?;
        udp.connect(SocketAddr::new(host.ip(), udp_port))?;
        udp.set_read_timeout(Some(Duration::from_millis(300)))?;
        let udp = Arc::new(udp);

        let (ctrl_tx, ctrl_rx) = unbounded();
        let (video_tx, video_rx) = bounded(s.video_queue_frames.max(2));
        let (bulk_tx, bulk_rx) = bounded::<Vec<u8>>(16);
        {
            let ws = sock.try_clone()?;
            std::thread::Builder::new().name("cli-write".into()).spawn(move || writer(ws, ctrl_rx, video_rx, bulk_rx))?;
        }
        // UDP keepalive / registration + ping
        {
            let (udp, stop, ctrl_tx) = (udp.clone(), stop.clone(), ctrl_tx.clone());
            std::thread::Builder::new().name("cli-keepalive".into()).spawn(move || {
                let mut p = vec![U_REGISTER];
                p.extend_from_slice(&my_id.to_le_bytes());
                p.extend_from_slice(&token.to_le_bytes());
                let t0 = Instant::now();
                let mut i = 0u32;
                while !stop.load(Ordering::SeqCst) {
                    let _ = udp.send(&p);
                    if i % 4 == 0 {
                        let _ = ctrl_tx.send(ctrl(&C2S::Ping(t0.elapsed().as_micros() as u64)));
                    }
                    i += 1;
                    std::thread::sleep(Duration::from_millis(500));
                }
            })?;
        }

        let files = FileService::start(bind, s.file_port)?;
        let my_uploads: Arc<Mutex<Vec<(String, u64, std::path::PathBuf)>>> = Arc::new(Mutex::new(Vec::new()));
        let audio = Engine::start(s, udp.clone(), my_id, token);
        let viewers: Arc<Mutex<HashMap<u16, Viewer>>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_watch = Arc::new(Mutex::new(HashMap::new()));
        let injector: Arc<Mutex<Option<crate::remote::Injector>>> = Arc::new(Mutex::new(None));
        let control_stop = Arc::new(AtomicBool::new(false));
        let control_active = Arc::new(AtomicBool::new(false));

        // reader
        {
            let mut rs = sock.try_clone()?;
            let (session, viewers, log, stop) = (session.clone(), viewers.clone(), log.clone(), stop.clone());
            let audio_sh = audio.shared.clone();
            let pending = pending_watch.clone();
            let settings = s.clone();
            let (files_r, ctrl_r, mine_r) = (files.clone(), ctrl_tx.clone(), my_uploads.clone());
            let injector_r = injector.clone();
            let (cstop, cactive, monitor) = (control_stop.clone(), control_active.clone(), s.monitor);
            let t0 = Instant::now();
            std::thread::Builder::new().name("cli-read".into()).spawn(move || {
                let reason = loop {
                    let (kind, p) = match read_frame(&mut rs) {
                        Ok(v) => v,
                        Err(e) => break e.to_string(),
                    };
                    match kind {
                        K_CTRL => {
                            let Ok(msg) = serde_json::from_slice::<S2C>(&p) else { continue };
                            let mut ss = session.lock();
                            match msg {
                                S2C::Joined(u) | S2C::UserUpdate(u) => {
                                    ss.users.insert(u.id, u);
                                }
                                S2C::Left(id) => {
                                    ss.users.remove(&id);
                                    ss.control_requests.retain(|r| *r != id);
                                    ss.typing.retain(|k, _| k.1 != id);
                                    viewers.lock().remove(&id);
                                    audio_sh.remove_peer(id);
                                }
                                S2C::State { id, muted, deafened } => {
                                    if let Some(u) = ss.users.get_mut(&id) {
                                        u.muted = muted;
                                        u.deafened = deafened;
                                    }
                                }
                                S2C::Voice { id, channel } => {
                                    let before_mine = ss.me().and_then(|u| u.voice);
                                    let before = ss.users.get(&id).and_then(|u| u.voice);
                                    if let Some(u) = ss.users.get_mut(&id) {
                                        u.voice = channel;
                                    }
                                    let mine = ss.me().and_then(|u| u.voice);
                                    if ss.sfx_voice {
                                        if id == ss.my_id {
                                            audio_sh.play(if channel.is_some() { Sfx::Join } else { Sfx::Leave });
                                        } else if before_mine.is_some() && channel == before_mine {
                                            audio_sh.play(Sfx::Join);
                                        } else if before_mine.is_some() && before == before_mine {
                                            audio_sh.play(Sfx::Leave);
                                        }
                                    }
                                    if id == ss.my_id || mine.is_none() {
                                        // left the room: drop everyone's buffered audio
                                        for uid in ss.users.keys() {
                                            audio_sh.remove_peer(*uid);
                                        }
                                    } else if channel != mine {
                                        audio_sh.remove_peer(id);
                                    }
                                }
                                S2C::Channels(ch) => {
                                    let ids: Vec<u32> = ch.iter().map(|c| c.id).collect();
                                    ss.messages.retain(|k, _| ids.contains(k));
                                    ss.channels = ch;
                                }
                                S2C::History(list) => {
                                    for m in list {
                                        let v = ss.messages.entry(m.channel).or_default();
                                        if !v.iter().any(|x| x.id == m.id) {
                                            v.push(m);
                                        }
                                    }
                                    for v in ss.messages.values_mut() {
                                        v.sort_by_key(|m| m.id);
                                    }
                                }
                                S2C::Server(info) => ss.server = info,
                                S2C::Notice(n) => ss.notices.push(n),
                                S2C::Viewer { user, on } => {
                                    let name = ss.users.get(&user).map(|u| u.name.clone()).unwrap_or_default();
                                    if ss.sfx_voice {
                                        audio_sh.play(if on { Sfx::Join } else { Sfx::Leave });
                                    }
                                    if on {
                                        ss.notices.push(format!("{name} is watching your stream"));
                                    }
                                }
                                S2C::ControlRequest { from } => {
                                    if !ss.control_requests.contains(&from) {
                                        ss.control_requests.push(from);
                                    }
                                    audio_sh.play(Sfx::Mention);
                                }
                                S2C::Control { streamer, controller } => {
                                    match controller {
                                        Some(c) => {
                                            ss.controllers.insert(streamer, c);
                                        }
                                        None => {
                                            ss.controllers.remove(&streamer);
                                        }
                                    }
                                    if streamer == ss.my_id {
                                        if controller.is_some() {
                                            *injector_r.lock() = Some(crate::remote::Injector::new(monitor));
                                            cstop.store(false, Ordering::SeqCst);
                                            cactive.store(true, Ordering::SeqCst);
                                            crate::remote::guard(cstop.clone(), cactive.clone(), ctx.clone());
                                        } else {
                                            *injector_r.lock() = None;
                                            cactive.store(false, Ordering::SeqCst);
                                        }
                                    }
                                }
                                S2C::Input { ev } => {
                                    if let Some(inj) = injector_r.lock().as_mut() {
                                        inj.apply(&ev);
                                    }
                                }
                                S2C::Message(m) => {
                                    if !ss.mine(&m) {
                                        let me = ss.me().map(|u| format!("@{}", u.name.to_lowercase())).unwrap_or_default();
                                        let low = m.text.to_lowercase();
                                        let mention = low.contains(&me) || low.contains("@everyone") || low.contains("@here");
                                        let away = m.channel != ss.viewing || !ss.focused;
                                        if !ss.dnd {
                                            if mention && ss.sfx_mention {
                                                audio_sh.play(Sfx::Mention);
                                            } else if away && ss.sfx_message {
                                                audio_sh.play(Sfx::Message);
                                            }
                                        }
                                        if away || mention {
                                            let ch = ss.channels.iter().find(|c| c.id == m.channel).map(|c| c.name.clone()).unwrap_or_default();
                                            let body = if let Some(f) = &m.file { format!("sent {}", f.name) } else { m.text.clone() };
                                            ss.notify.push((m.channel, format!("{}  ·  #{ch}", m.name), body, mention));
                                        }
                                    }
                                    if let Some(f) = m.file.as_ref().filter(|f| f.hosted) {
                                        let mine = ss.mine(&m);
                                        let local = if mine {
                                            let mut u = mine_r.lock();
                                            u.iter().position(|x| x.0 == f.name && x.1 == f.size).map(|i| u.remove(i).2)
                                        } else {
                                            None
                                        };
                                        match local {
                                            Some(p) => {
                                                // our own upload: show the original file, no need to download it back
                                                let t = crate::files::Transfer::new(f.name.clone(), f.size, false, Some(p));
                                                t.done.store(f.size, Ordering::Relaxed);
                                                t.finished.store(true, Ordering::SeqCst);
                                                files_r.downloads.lock().insert(f.id, t);
                                            }
                                            None => fetch_hosted(&files_r, &ctrl_r, f.id, &f.name, f.size),
                                        }
                                    }
                                    ss.add_message(m)
                                }
                                S2C::MessageUpdate(m) => {
                                    if let Some(x) = ss.messages.get_mut(&m.channel).and_then(|v| v.iter_mut().find(|x| x.id == m.id)) {
                                        *x = m;
                                    }
                                }
                                S2C::MessageDeleted { id, channel } => {
                                    if let Some(v) = ss.messages.get_mut(&channel) {
                                        v.retain(|m| m.id != id);
                                    }
                                }
                                S2C::Typing { channel, user } => {
                                    ss.typing.insert((channel, user), Instant::now());
                                }
                                S2C::Kicked => {
                                    ss.disconnected = Some("you were kicked by the host".into());
                                }
                                S2C::StreamStarted { id, info } => {
                                    let mine = ss.me().and_then(|u| u.voice);
                                    if ss.sfx_voice && id != ss.my_id && mine.is_some() && ss.users.get(&id).and_then(|u| u.voice) == mine {
                                        audio_sh.play(Sfx::Stream);
                                    }
                                    if let Some(u) = ss.users.get_mut(&id) {
                                        u.stream = Some(info);
                                    }
                                }
                                S2C::CamStarted { id, info } => {
                                    if let Some(u) = ss.users.get_mut(&id) {
                                        u.camera = Some(info);
                                    }
                                }
                                S2C::CamStopped(id) => {
                                    if let Some(u) = ss.users.get_mut(&id) {
                                        u.camera = None;
                                    }
                                    viewers.lock().remove(&(id | CAM_BIT));
                                }
                                S2C::StreamStopped(id) => {
                                    if let Some(u) = ss.users.get_mut(&id) {
                                        u.stream = None;
                                    }
                                    viewers.lock().remove(&id);
                                }
                                S2C::Pong(t) => {
                                    let rtt = (t0.elapsed().as_micros() as u64).saturating_sub(t);
                                    ss.ping_ms = Some((rtt / 1000) as u32);
                                }
                                S2C::FetchDone { id, ok } => {
                                    if let Some((f, t)) = files_r.hosted_rx.lock().remove(&id) {
                                        drop(f);
                                        if !ok {
                                            *t.error.lock() = Some("not available any more".into());
                                        }
                                        t.finished.store(true, Ordering::SeqCst);
                                    }
                                }
                                S2C::ProbeResult { kbps } => {
                                    ss.speed_running = false;
                                    ss.speed_kbps = Some(kbps);
                                }
                                S2C::Welcome { .. } | S2C::Reject(_) => {}
                            }
                            drop(ss);
                            ctx.request_repaint();
                        }
                        K_HEADER if p.len() > 2 => {
                            let user = u16::from_le_bytes([p[0], p[1]]);
                            let info = stream_of(&session.lock().users, user).or_else(|| pending.lock().get(&user).cloned());
                            // never drop a header: fall back to unknown size (decoder scales to 1080p)
                            let info = info.unwrap_or(StreamInfo { codec: "?".into(), width: 0, height: 0, fps: 0, bitrate_kbps: 0, has_audio: false });
                            let mut vs = viewers.lock();
                            vs.remove(&user);
                            match Viewer::start(&settings, info, p[2..].to_vec(), log.clone(), ctx.clone()) {
                                Ok(v) => {
                                    vs.insert(user, v);
                                }
                                Err(e) => log.lock().push(format!("viewer: {e}")),
                            }
                        }
                        K_FILEDATA if p.len() > 16 => {
                            use std::io::Write;
                            let id = u64::from_le_bytes(p[0..8].try_into().unwrap());
                            let mut rx = files_r.hosted_rx.lock();
                            let cancelled = match rx.get_mut(&id) {
                                Some((f, t)) => {
                                    if t.cancel.load(Ordering::Relaxed) {
                                        true
                                    } else {
                                        if f.write_all(&p[16..]).is_err() {
                                            *t.error.lock() = Some("couldn't write to disk".into());
                                        }
                                        t.done.fetch_add((p.len() - 16) as u64, Ordering::Relaxed);
                                        false
                                    }
                                }
                                None => false,
                            };
                            if cancelled {
                                if let Some((f, t)) = rx.remove(&id) {
                                    drop(f);
                                    if let Some(path) = &t.path {
                                        let _ = std::fs::remove_file(path);
                                    }
                                    *t.error.lock() = Some("cancelled".into());
                                    t.finished.store(true, Ordering::SeqCst);
                                }
                                let _ = ctrl_r.send(ctrl(&C2S::FetchCancel { id }));
                            }
                            ctx.request_repaint_after(Duration::from_millis(200));
                        }
                        K_VIDEO if p.len() > 3 => {
                            let user = u16::from_le_bytes([p[0], p[1]]);
                            let key = p[2] & FLAG_KEY != 0;
                            if let Some(v) = viewers.lock().get_mut(&user) {
                                v.feed(key, p[3..].to_vec());
                            }
                        }
                        _ => {}
                    }
                };
                if !stop.load(Ordering::SeqCst) {
                    session.lock().disconnected = Some(reason);
                    ctx.request_repaint();
                }
            })?;
        }

        Ok(Client {
            session,
            viewers,
            streamer: None,
            cam_streamer: None,
            audio: Some(audio),
            files,
            log,
            host,
            ctrl_tx,
            video_tx,
            bulk_tx,
            my_uploads,
            sock,
            udp,
            stop,
            token,
            pending_watch,
            stream_alive: Arc::new(AtomicBool::new(false)),
            watching: Mutex::new(HashMap::new()),
            stream_error: Arc::new(Mutex::new(None)),
            injector,
            control_stop,
            control_active,
        })
    }

    pub fn my_id(&self) -> u16 {
        self.session.lock().my_id
    }

    pub fn send(&self, m: C2S) {
        let _ = self.ctrl_tx.send(ctrl(&m));
    }

    pub fn join_voice(&self, ch: Option<u32>) {
        if ch.is_none() {
            let ids: Vec<u16> = self.watching.lock().keys().copied().collect();
            for id in ids {
                self.watch(id, false);
            }
        }
        self.send(C2S::JoinVoice(ch));
    }

    pub fn set_state(&self, muted: bool, deafened: bool) {
        if let Some(a) = &self.audio {
            a.shared.muted.store(muted, Ordering::Relaxed);
            a.shared.deafened.store(deafened, Ordering::Relaxed);
        }
        self.send(C2S::State { muted, deafened });
    }

    pub fn watch(&self, user: u16, on: bool) {
        if on {
            if let Some(info) = stream_of(&self.session.lock().users, user) {
                self.pending_watch.lock().insert(user, info);
            }
            self.watching.lock().insert(user, Instant::now());
        } else {
            self.watching.lock().remove(&user);
            self.viewers.lock().remove(&user);
        }
        self.send(C2S::Watch { user, on });
    }

    pub fn is_watching(&self, user: u16) -> bool {
        self.watching.lock().contains_key(&user)
    }

    /// Every stream (screen or camera id) I'm watching or about to.
    pub fn watched_ids(&self) -> Vec<u16> {
        let mut v: Vec<u16> = self.watching.lock().keys().copied().collect();
        v.extend(self.pending_watch.lock().keys().copied());
        v.sort();
        v.dedup();
        v
    }

    /// Called every UI frame: keeps watched streams alive without the user having to rejoin.
    pub fn tick(&mut self) {
        let streams: HashMap<u16, bool> = self.session.lock().users.values().flat_map(|u| [(u.id, u.stream.is_some()), (u.id | CAM_BIT, u.camera.is_some())]).collect();
        let mut resend = Vec::new();
        {
            let mut w = self.watching.lock();
            w.retain(|id, _| streams.contains_key(id));
            let mut vs = self.viewers.lock();
            for (id, last) in w.iter_mut() {
                if !streams.get(id).copied().unwrap_or(false) {
                    continue;
                }
                let dead = vs.get(id).map(|v| !v.alive()).unwrap_or(true);
                if dead && last.elapsed() > Duration::from_secs(3) {
                    vs.remove(id);
                    *last = Instant::now();
                    resend.push(*id);
                }
            }
        }
        for id in resend {
            self.log.lock().push(format!("re-requesting stream from #{id}"));
            self.send(C2S::Watch { user: id, on: true });
        }
        // our own encoder died (ffmpeg error): clean up so the button resets
        if self.streamer.is_some() && !self.stream_alive.load(Ordering::SeqCst) {
            self.streamer = None;
            if let Some(a) = &mut self.audio {
                a.stop_loopback();
            }
        }
    }

    /// Push filler data to the host for 4 s; the host replies with the measured rate.
    pub fn speed_test(&self) {
        {
            let mut ss = self.session.lock();
            if ss.speed_running {
                return;
            }
            ss.speed_running = true;
        }
        let video_tx = self.video_tx.clone();
        std::thread::spawn(move || {
            let chunk = frame(K_PROBE, &vec![0x5au8; 32 * 1024]);
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(4) {
                if video_tx.send_timeout(chunk.clone(), Duration::from_millis(500)).is_err() {
                    break;
                }
            }
            // same queue as the filler so it arrives after all of it (control would jump ahead)
            let _ = video_tx.send(ctrl(&C2S::ProbeEnd));
        });
    }

    pub fn set_profile(&self, s: &Settings) {
        self.send(C2S::Profile { name: s.nickname.clone(), color: s.color, status: s.status.clone(), about: s.about.clone(), presence: s.presence, avatar: s.avatar.clone(), banner: s.banner.clone() });
    }

    /// Share a file: up to 100 MB goes through the host so everyone sees it automatically;
    /// bigger files are offered peer-to-peer.
    pub fn share_file(&self, channel: u32, path: std::path::PathBuf, s: &Settings) {
        self.share(channel, path, s, false);
    }

    pub fn share(&self, channel: u32, path: std::path::PathBuf, s: &Settings, folder: bool) {
        let Ok(meta) = std::fs::metadata(&path) else { return };
        if meta.len() > MAX_HOSTED {
            if let Some((id, name, size)) = self.files.offer(path) {
                self.send(C2S::FileOffer { channel, id, name, size, port: self.files.port, folder });
            }
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
        let size = meta.len();
        let up: u32 = rand::random();
        let t = crate::files::Transfer::new(name.clone(), size, true, Some(path.clone()));
        self.files.uploads.lock().insert(up, t.clone());
        self.my_uploads.lock().push((name.clone(), size, path.clone()));
        let (bulk, files) = (self.bulk_tx.clone(), self.files.clone());
        let ffmpeg = crate::video::ffmpeg_path(s);
        std::thread::spawn(move || {
            let preview = if crate::files::kind(&name) == "video" { crate::video::thumbnail(&ffmpeg, &path) } else { None };
            let _ = bulk.send(ctrl(&C2S::UploadStart { up, channel, name, size, preview, folder }));
            let r = (|| -> std::io::Result<()> {
                use std::io::Read;
                let mut f = std::fs::File::open(&path)?;
                let mut buf = vec![0u8; FILE_CHUNK];
                loop {
                    if t.cancel.load(Ordering::Relaxed) {
                        return Err(std::io::Error::other("cancelled"));
                    }
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    let mut p = Vec::with_capacity(n + 4);
                    p.extend_from_slice(&up.to_le_bytes());
                    p.extend_from_slice(&buf[..n]);
                    bulk.send(frame(K_UPLOAD, &p)).map_err(|_| std::io::Error::other("disconnected"))?;
                    t.done.fetch_add(n as u64, Ordering::Relaxed);
                }
                Ok(())
            })();
            match r {
                Ok(()) => {
                    let _ = bulk.send(ctrl(&C2S::UploadEnd { up }));
                }
                Err(e) => {
                    let _ = bulk.send(ctrl(&C2S::UploadCancel { up }));
                    *t.error.lock() = Some(e.to_string());
                }
            }
            t.finished.store(true, Ordering::SeqCst);
            files.uploads.lock().remove(&up);
        });
    }

    /// Fetch a hosted file again (e.g. after cancelling).
    pub fn fetch(&self, id: u64, name: &str, size: u64) {
        fetch_hosted(&self.files, &self.ctrl_tx, id, name, size);
    }

    pub fn apply_live(&self, s: &Settings) {
        let (vols, svols) = {
            let ss = self.session.lock();
            // muted for me = volume 0
            let v = ss.users.values().filter_map(|u| if s.local_mutes.contains(&u.name) { Some((u.id, 0.0)) } else { s.user_volumes.get(&u.name).map(|v| (u.id, *v)) }).collect();
            let sv = ss.users.values().filter_map(|u| s.stream_volumes.get(&u.name).map(|v| (u.id, *v))).collect();
            (v, sv)
        };
        {
            let mut ss = self.session.lock();
            ss.sfx_voice = s.sfx_voice;
            ss.sfx_message = s.sfx_message;
            ss.sfx_mention = s.sfx_mention;
            ss.dnd = s.presence == 2;
        }
        if let Some(a) = &self.audio {
            *a.shared.cfg.write() = LiveCfg::from(s);
            *a.shared.volumes.write() = vols;
            *a.shared.stream_volumes.write() = svols;
        }
    }

    pub fn restart_audio(&mut self, s: &Settings) {
        let (m, d) = self.audio.as_ref().map(|a| (a.shared.muted.load(Ordering::Relaxed), a.shared.deafened.load(Ordering::Relaxed))).unwrap_or_default();
        let had_loop = self.streamer.is_some() && s.share_audio;
        self.audio = None;
        let mut e = Engine::start(s, self.udp.clone(), self.my_id(), self.token);
        e.shared.muted.store(m, Ordering::Relaxed);
        e.shared.deafened.store(d, Ordering::Relaxed);
        if had_loop {
            e.start_loopback(s.stream_audio_kbps, stream_source(s), s.full_loopback);
        }
        self.audio = Some(e);
    }

    // ---- remote control ----

    pub fn request_control(&self, streamer: u16) {
        self.send(C2S::ControlRequest { streamer });
    }

    pub fn answer_control(&self, to: u16, ok: bool) {
        self.session.lock().control_requests.retain(|r| *r != to);
        self.send(C2S::ControlAnswer { to, ok });
    }

    pub fn stop_control(&self, streamer: u16) {
        self.send(C2S::ControlStop { streamer });
    }

    pub fn send_input(&self, streamer: u16, ev: InputEv) {
        self.send(C2S::Input { streamer, ev });
    }

    pub fn start_stream(&mut self, s: &Settings) -> anyhow::Result<()> {
        self.stop_stream();
        let (ctrl_tx, video_tx) = (self.ctrl_tx.clone(), self.video_tx.clone());
        let (codec, fps, kbps, has_audio) = (crate::video::codec_name(&s.encoder).to_string(), s.fps, s.bitrate_kbps, s.share_audio);
        let mut fixed = s.clone();
        if fixed.capture == "camera" {
            fixed.capture = "ddagrab".into();
        }
        let s = &fixed;
        let alive = Arc::new(AtomicBool::new(true));
        self.stream_alive = alive.clone();
        let ctrl_exit = self.ctrl_tx.clone();
        let mut need_key = false;
        let log = self.log.clone();
        let stream_error = self.stream_error.clone();
        *stream_error.lock() = None;
        let st = Streamer::start(
            s,
            self.log.clone(),
            move |header, w, h| {
                // StreamStart first so viewers know the size before the header arrives
                let info = StreamInfo { codec: codec.clone(), width: w, height: h, fps, bitrate_kbps: kbps, has_audio };
                let _ = ctrl_tx.send(ctrl(&C2S::StreamStart(info)));
                let _ = ctrl_tx.send(frame(K_HEADER, &header));
            },
            move |key, tag| {
                if need_key && !key {
                    return;
                }
                need_key = false;
                let mut p = Vec::with_capacity(tag.len() + 1);
                p.push(if key { FLAG_KEY } else { 0 });
                p.extend_from_slice(&tag);
                if let Err(TrySendError::Full(_)) = video_tx.try_send(frame(K_VIDEO, &p)) {
                    need_key = true;
                }
            },
            move |err: Option<String>| {
                alive.store(false, Ordering::SeqCst);
                log.lock().push(format!("[enc] encoder exited{}", err.as_ref().map(|e| format!(": {e}")).unwrap_or_default()));
                if let Some(e) = err {
                    *stream_error.lock() = Some(e);
                }
                let _ = ctrl_exit.send(ctrl(&C2S::StreamStop));
            },
        )?;
        self.streamer = Some(st);
        let me = self.my_id();
        self.watch(me, true);
        if s.share_audio {
            if let Some(a) = &mut self.audio {
                a.start_loopback(s.stream_audio_kbps, stream_source(s), s.full_loopback);
            }
        }
        Ok(())
    }

    /// Webcam as a second stream (`my id | CAM_BIT`), independent of screen sharing.
    pub fn start_camera(&mut self, s: &Settings) -> anyhow::Result<()> {
        self.stop_camera();
        let mut cs = s.clone();
        cs.capture = "camera".into();
        if cs.camera.is_empty() {
            cs.camera = crate::video::list_cameras(s).into_iter().next().ok_or_else(|| anyhow::anyhow!("no webcam found"))?;
        }
        cs.fps = 30;
        cs.out_height = cs.out_height.min(720).max(360);
        cs.bitrate_kbps = 1_500;
        let (ctrl_tx, video_tx, ctrl_exit) = (self.ctrl_tx.clone(), self.video_tx.clone(), self.ctrl_tx.clone());
        let codec = crate::video::codec_name(&cs.encoder).to_string();
        let mut need_key = false;
        let err = self.stream_error.clone();
        let st = Streamer::start(
            &cs,
            self.log.clone(),
            move |header, w, h| {
                let info = StreamInfo { codec: codec.clone(), width: w, height: h, fps: 30, bitrate_kbps: 1_500, has_audio: false };
                let _ = ctrl_tx.send(ctrl(&C2S::CamStart(info)));
                let _ = ctrl_tx.send(frame(K_CAM_HEADER, &header));
            },
            move |key, tag| {
                if need_key && !key {
                    return;
                }
                need_key = false;
                let mut p = Vec::with_capacity(tag.len() + 1);
                p.push(FLAG_CAM | if key { FLAG_KEY } else { 0 });
                p.extend_from_slice(&tag);
                if let Err(TrySendError::Full(_)) = video_tx.try_send(frame(K_VIDEO, &p)) {
                    need_key = true;
                }
            },
            move |e: Option<String>| {
                if let Some(e) = e {
                    *err.lock() = Some(format!("Webcam: {e}"));
                }
                let _ = ctrl_exit.send(ctrl(&C2S::CamStop));
            },
        )?;
        self.cam_streamer = Some(st);
        let me = self.my_id() | CAM_BIT;
        self.watch(me, true);
        Ok(())
    }

    pub fn stop_camera(&mut self) {
        if self.cam_streamer.take().is_some() {
            self.send(C2S::CamStop);
        }
        let me = self.my_id() | CAM_BIT;
        self.watch(me, false);
    }

    pub fn stop_stream(&mut self) {
        if self.streamer.take().is_some() {
            self.send(C2S::StreamStop);
        }
        let me = self.my_id();
        self.watch(me, false);
        if let Some(a) = &mut self.audio {
            a.stop_loopback();
        }
    }
}

trait Hello {
    fn write_hello(&mut self, s: &Settings, dm_port: u16) -> std::io::Result<()>;
}
impl Hello for TcpStream {
    fn write_hello(&mut self, s: &Settings, dm_port: u16) -> std::io::Result<()> {
        write_raw(self, &ctrl(&C2S::Hello { name: s.nickname.clone(), password: s.password.clone(), version: VERSION, uid: s.uid.clone(), dm_port }))
    }
}

/// Start receiving a hosted file into the session cache.
/// What the stream sound captures, from the settings.
fn stream_source(s: &Settings) -> crate::appaudio::Source {
    match s.stream_audio_source.strip_prefix("app:") {
        Some(exe) if !exe.is_empty() => crate::appaudio::Source::App(exe.to_string()),
        _ => crate::appaudio::Source::All { excluded: s.stream_audio_exclude.clone() },
    }
}

fn fetch_hosted(files: &Arc<FileService>, ctrl_tx: &Sender<Vec<u8>>, id: u64, name: &str, size: u64) {
    if size > MAX_HOSTED {
        return;
    }
    let path = crate::files::cache_path(id, name);
    // already downloaded in an earlier session: use it as is
    if std::fs::metadata(&path).map(|m| m.len() == size && size > 0).unwrap_or(false) {
        let t = crate::files::Transfer::new(name.to_string(), size, false, Some(path));
        t.done.store(size, std::sync::atomic::Ordering::Relaxed);
        t.finished.store(true, std::sync::atomic::Ordering::Relaxed);
        files.downloads.lock().insert(id, t);
        return;
    }
    let Ok(f) = std::fs::File::create(&path) else { return };
    let t = crate::files::Transfer::new(name.to_string(), size, false, Some(path));
    files.downloads.lock().insert(id, t.clone());
    files.hosted_rx.lock().insert(id, (f, t));
    let _ = ctrl_tx.send(ctrl(&C2S::Fetch { id }));
}
