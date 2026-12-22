//! Contacts and direct messages, peer-to-peer over Radmin/LAN (no server involved).
//! Everyone you've been in a server with is remembered with their profile and last address;
//! a background thread pings them to show who's online. DMs go straight to the other person
//! and both sides keep the history in the data folder.

use crate::proto::{frame, read_frame_max, write_raw, K_CTRL};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const K_FILE: u8 = 1;
const MAX_DM_FILE: u64 = 50 * 1024 * 1024;

#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Profile {
    pub uid: String,
    pub name: String,
    pub color: u32,
    pub status: String,
    pub about: String,
    pub presence: u8,
    pub dm_port: u16,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Contact {
    pub profile: Profile,
    pub ip: String,
    pub last_seen: u64,
    /// servers you've met them in
    pub servers: Vec<String>,
    pub unread: u32,
    #[serde(skip)]
    pub online: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct DmFile {
    pub name: String,
    pub size: u64,
    pub path: PathBuf,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Dm {
    pub id: u64,
    pub mine: bool,
    pub text: String,
    pub ts: u64,
    #[serde(default)]
    pub file: Option<DmFile>,
    /// 0 sending, 1 delivered, 2 failed (own messages only)
    #[serde(default)]
    pub state: u8,
}

#[derive(Serialize, Deserialize)]
enum PeerMsg {
    Hello(Profile),
    Dm { id: u64, text: String, ts: u64, file: Option<(String, u64)> },
    Ack,
}

pub struct PeerService {
    pub contacts: Mutex<HashMap<String, Contact>>,
    dms: Mutex<HashMap<String, Vec<Dm>>>,
    me: Mutex<Profile>,
    /// (uid, name, text) for toasts
    pub inbox: Mutex<Vec<(String, String, String)>>,
    pub port: u16,
    stop: AtomicBool,
    ctx: Mutex<Option<egui::Context>>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn contacts_path() -> PathBuf {
    crate::settings::data_dir().join("contacts.json")
}

fn dm_path(uid: &str) -> PathBuf {
    let safe: String = uid.chars().filter(|c| c.is_ascii_alphanumeric()).take(40).collect();
    crate::settings::sub_dir("dms").join(format!("{safe}.json"))
}

fn send_msg(s: &mut TcpStream, m: &PeerMsg) -> std::io::Result<()> {
    write_raw(s, &frame(K_CTRL, &serde_json::to_vec(m).unwrap_or_default()))
}

fn recv_msg(s: &mut TcpStream) -> std::io::Result<PeerMsg> {
    let (k, p) = read_frame_max(s, 1024 * 1024)?;
    if k != K_CTRL {
        return Err(std::io::Error::other("unexpected frame"));
    }
    serde_json::from_slice(&p).map_err(std::io::Error::other)
}

impl PeerService {
    pub fn start(bind: IpAddr, port: u16, me: Profile) -> Arc<PeerService> {
        let contacts: HashMap<String, Contact> = std::fs::read(contacts_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let any = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
        let listener = (0..10)
            .find_map(|i| TcpListener::bind(SocketAddr::new(bind, port + i)).ok())
            .or_else(|| (0..10).find_map(|i| TcpListener::bind(SocketAddr::new(any, port + i)).ok()));
        let real_port = listener.as_ref().and_then(|l| l.local_addr().ok()).map(|a| a.port()).unwrap_or(0);
        let svc = Arc::new(PeerService {
            contacts: Mutex::new(contacts),
            dms: Mutex::new(HashMap::new()),
            me: Mutex::new(Profile { dm_port: real_port, ..me }),
            inbox: Mutex::new(Vec::new()),
            port: real_port,
            stop: AtomicBool::new(false),
            ctx: Mutex::new(None),
        });
        if let Some(l) = listener {
            let weak = Arc::downgrade(&svc);
            std::thread::Builder::new()
                .name("peer-listen".into())
                .spawn(move || {
                    for s in l.incoming() {
                        let Some(svc) = weak.upgrade() else { break };
                        if svc.stop.load(Ordering::SeqCst) {
                            break;
                        }
                        if let Ok(s) = s {
                            std::thread::spawn(move || svc.serve(s));
                        }
                    }
                })
                .ok();
        }
        let weak = Arc::downgrade(&svc);
        std::thread::Builder::new()
            .name("peer-ping".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                loop {
                    let Some(svc) = weak.upgrade() else { break };
                    if svc.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    svc.ping_all();
                    drop(svc);
                    std::thread::sleep(Duration::from_secs(20));
                }
            })
            .ok();
        svc
    }

    pub fn set_ctx(&self, ctx: &egui::Context) {
        *self.ctx.lock() = Some(ctx.clone());
    }

    fn repaint(&self) {
        if let Some(c) = &*self.ctx.lock() {
            c.request_repaint();
        }
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&SocketAddr::new(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), self.port), Duration::from_millis(100));
    }

    pub fn my_uid(&self) -> String {
        self.me.lock().uid.clone()
    }

    pub fn set_me(&self, p: Profile) {
        let mut m = self.me.lock();
        let port = m.dm_port;
        *m = Profile { dm_port: port, ..p };
    }

    fn save_contacts(&self) {
        if let Ok(b) = serde_json::to_vec_pretty(&*self.contacts.lock()) {
            let _ = std::fs::write(contacts_path(), b);
        }
    }

    /// Someone we're in a server with: remember them (they're online right now).
    pub fn seen(&self, u: &crate::proto::UserInfo, server: &str) {
        if u.uid.is_empty() || u.uid == self.my_uid() {
            return;
        }
        let mut changed = false;
        {
            let mut cs = self.contacts.lock();
            let c = cs.entry(u.uid.clone()).or_default();
            let prof = Profile { uid: u.uid.clone(), name: u.name.clone(), color: u.color, status: u.status.clone(), about: u.about.clone(), presence: u.presence, dm_port: if u.dm_port != 0 { u.dm_port } else { c.profile.dm_port }, avatar: u.avatar.clone(), banner: u.banner.clone() };
            if c.profile != prof || (!u.ip.is_empty() && c.ip != u.ip) || !c.online || (!server.is_empty() && !c.servers.iter().any(|s| s == server)) {
                changed = true;
            }
            // the host sees itself as 127.0.0.1 / its own address; keep a reachable one
            if !u.ip.is_empty() && !u.ip.starts_with("127.") {
                c.ip = u.ip.clone();
            }
            c.profile = prof;
            c.online = true;
            c.last_seen = now();
            if !server.is_empty() && !c.servers.iter().any(|s| s == server) {
                c.servers.push(server.to_string());
            }
        }
        if changed {
            self.save_contacts();
        }
    }

    pub fn forget(&self, uid: &str) {
        self.contacts.lock().remove(uid);
        self.save_contacts();
    }

    fn addr_of(&self, uid: &str) -> Option<SocketAddr> {
        let cs = self.contacts.lock();
        let c = cs.get(uid)?;
        let ip: IpAddr = c.ip.parse().ok()?;
        let port = if c.profile.dm_port != 0 { c.profile.dm_port } else { 47810 };
        Some(SocketAddr::new(ip, port))
    }

    fn handshake(&self, addr: SocketAddr) -> std::io::Result<(TcpStream, Profile)> {
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(1500))?;
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_nodelay(true)?;
        let me = self.me.lock().clone();
        send_msg(&mut s, &PeerMsg::Hello(me))?;
        match recv_msg(&mut s)? {
            PeerMsg::Hello(p) => Ok((s, p)),
            _ => Err(std::io::Error::other("bad hello")),
        }
    }

    fn update_from(&self, p: &Profile, ip: &str) {
        if p.uid.is_empty() {
            return;
        }
        let mut cs = self.contacts.lock();
        let c = cs.entry(p.uid.clone()).or_default();
        c.profile = p.clone();
        if !ip.is_empty() && !ip.starts_with("127.") {
            c.ip = ip.to_string();
        }
        c.online = true;
        c.last_seen = now();
    }

    fn ping_all(&self) {
        let uids: Vec<String> = self.contacts.lock().keys().cloned().collect();
        let mut handles = Vec::new();
        for uid in uids {
            let Some(addr) = self.addr_of(&uid) else { continue };
            handles.push((uid, std::thread::spawn(move || addr), addr));
        }
        let mut any = false;
        for (uid, _, addr) in handles {
            let ok = match self.handshake(addr) {
                Ok((_, p)) if p.uid == uid => {
                    self.update_from(&p, &addr.ip().to_string());
                    true
                }
                _ => false,
            };
            if let Some(c) = self.contacts.lock().get_mut(&uid) {
                if c.online != ok {
                    any = true;
                }
                c.online = ok;
            }
        }
        if any {
            self.repaint();
        }
        self.save_contacts();
    }

    fn serve(&self, mut s: TcpStream) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let ip = s.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
        let Ok(PeerMsg::Hello(them)) = recv_msg(&mut s) else { return };
        let me = self.me.lock().clone();
        if send_msg(&mut s, &PeerMsg::Hello(me)).is_err() {
            return;
        }
        self.update_from(&them, &ip);
        self.repaint();
        let Ok(PeerMsg::Dm { id, text, ts, file }) = recv_msg(&mut s) else { return };
        let file = match file {
            Some((name, size)) if size <= MAX_DM_FILE => {
                let Ok((K_FILE, bytes)) = read_frame_max(&mut s, MAX_DM_FILE as usize + 16) else { return };
                let safe: String = name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
                let path = crate::settings::sub_dir("dm-files").join(format!("{id:x}_{safe}"));
                if std::fs::write(&path, &bytes).is_err() {
                    return;
                }
                Some(DmFile { name, size: bytes.len() as u64, path })
            }
            Some(_) => return,
            None => None,
        };
        let text: String = text.chars().take(4000).collect();
        let dm = Dm { id, mine: false, text: text.clone(), ts, file, state: 1 };
        let fresh = {
            let mut all = self.dms.lock();
            let list = all.entry(them.uid.clone()).or_insert_with(|| load_dms(&them.uid));
            let fresh = !list.iter().any(|d| d.id == id && !d.mine);
            if fresh {
                list.push(dm);
                save_dms(&them.uid, list);
            }
            fresh
        };
        let _ = send_msg(&mut s, &PeerMsg::Ack);
        if fresh {
            if let Some(c) = self.contacts.lock().get_mut(&them.uid) {
                c.unread += 1;
            }
            self.save_contacts();
            let body = if text.is_empty() { "sent a file".to_string() } else { text };
            self.inbox.lock().push((them.uid.clone(), them.name.clone(), body));
            self.repaint();
        }
    }

    pub fn history(&self, uid: &str) -> Vec<Dm> {
        let mut all = self.dms.lock();
        all.entry(uid.to_string()).or_insert_with(|| load_dms(uid)).clone()
    }

    pub fn mark_read(&self, uid: &str) {
        let mut changed = false;
        if let Some(c) = self.contacts.lock().get_mut(uid) {
            changed = c.unread > 0;
            c.unread = 0;
        }
        if changed {
            self.save_contacts();
        }
    }

    pub fn total_unread(&self) -> u32 {
        self.contacts.lock().values().map(|c| c.unread).sum()
    }

    fn set_state(&self, uid: &str, id: u64, state: u8) {
        let mut all = self.dms.lock();
        if let Some(list) = all.get_mut(uid) {
            if let Some(d) = list.iter_mut().find(|d| d.id == id && d.mine) {
                d.state = state;
            }
            save_dms(uid, list);
        }
    }

    /// Send a DM (text and/or one file) on a background thread.
    pub fn send(self: &Arc<Self>, uid: &str, text: String, file: Option<PathBuf>) -> Result<(), String> {
        let file = match file {
            Some(p) => {
                let size = std::fs::metadata(&p).map(|m| m.len()).map_err(|e| e.to_string())?;
                if size > MAX_DM_FILE {
                    return Err("Files in DMs can be up to 50 MB — share bigger ones in a server.".into());
                }
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
                Some(DmFile { name, size, path: p })
            }
            None => None,
        };
        let dm = Dm { id: rand::random(), mine: true, text, ts: now(), file, state: 0 };
        {
            let mut all = self.dms.lock();
            let list = all.entry(uid.to_string()).or_insert_with(|| load_dms(uid));
            list.push(dm.clone());
            save_dms(uid, list);
        }
        self.deliver(uid.to_string(), dm);
        Ok(())
    }

    pub fn retry(self: &Arc<Self>, uid: &str, id: u64) {
        let dm = self.dms.lock().get(uid).and_then(|l| l.iter().find(|d| d.id == id && d.mine).cloned());
        if let Some(dm) = dm {
            self.set_state(uid, id, 0);
            self.deliver(uid.to_string(), dm);
        }
    }

    fn deliver(self: &Arc<Self>, uid: String, dm: Dm) {
        let svc = self.clone();
        std::thread::spawn(move || {
            let ok = (|| -> std::io::Result<()> {
                let addr = svc.addr_of(&uid).ok_or_else(|| std::io::Error::other("no address"))?;
                let (mut s, them) = svc.handshake(addr)?;
                if them.uid != uid {
                    return Err(std::io::Error::other("someone else is at that address now"));
                }
                svc.update_from(&them, &addr.ip().to_string());
                let meta = dm.file.as_ref().map(|f| (f.name.clone(), f.size));
                send_msg(&mut s, &PeerMsg::Dm { id: dm.id, text: dm.text.clone(), ts: dm.ts, file: meta })?;
                if let Some(f) = &dm.file {
                    let bytes = std::fs::read(&f.path)?;
                    s.set_write_timeout(Some(Duration::from_secs(120)))?;
                    write_raw(&mut s, &frame(K_FILE, &bytes))?;
                }
                s.set_read_timeout(Some(Duration::from_secs(120)))?;
                match recv_msg(&mut s)? {
                    PeerMsg::Ack => Ok(()),
                    _ => Err(std::io::Error::other("no ack")),
                }
            })()
            .is_ok();
            if !ok {
                if let Some(c) = svc.contacts.lock().get_mut(&uid) {
                    c.online = false;
                }
            }
            svc.set_state(&uid, dm.id, if ok { 1 } else { 2 });
            svc.repaint();
        });
    }
}

fn load_dms(uid: &str) -> Vec<Dm> {
    std::fs::read(dm_path(uid)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_dms(uid: &str, list: &[Dm]) {
    if let Ok(b) = serde_json::to_vec(list) {
        let _ = std::fs::write(dm_path(uid), b);
    }
}
