//! Zero-config session discovery: hosts broadcast a small UDP beacon once a second on every
//! IPv4 interface (Radmin VPN behaves like a LAN, so this reaches everyone in the Radmin network);
//! the lobby listens and lists live sessions.

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DISCOVERY_PORT: u16 = 47799;
const MAGIC: &str = "diskurt";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Beacon {
    pub magic: String,
    pub version: u32,
    /// random per host run, used to merge the same host seen on several interfaces
    pub instance: u64,
    pub host: String,
    /// server name chosen by the host
    #[serde(default)]
    pub name: String,
    pub port: u16,
    pub users: u16,
    pub password: bool,
    pub names: Vec<String>,
    /// (name, what they're doing): "in voice · Lounge", "streaming in Gaming"
    #[serde(default)]
    pub activity: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct Found {
    pub beacon: Beacon,
    pub addr: SocketAddr,
    pub seen: Instant,
}

fn interfaces() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(v) if !v.ip.is_loopback() && !v.ip.is_link_local() => {
                let bcast = v.broadcast.unwrap_or_else(|| {
                    let ip = u32::from(v.ip);
                    let mask = u32::from(v.netmask);
                    Ipv4Addr::from(ip | !mask)
                });
                Some((v.ip, bcast))
            }
            _ => None,
        })
        .collect()
}

/// Host side: broadcast `beacon()` every second until dropped.
pub struct Advertiser {
    stop: Arc<AtomicBool>,
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

pub fn advertise(beacon: impl Fn() -> Beacon + Send + 'static) -> Advertiser {
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    std::thread::Builder::new()
        .name("disc-advertise".into())
        .spawn(move || {
            let mut sockets: Vec<(UdpSocket, Ipv4Addr)> = Vec::new();
            let mut refreshed = Instant::now() - Duration::from_secs(60);
            while !st.load(Ordering::SeqCst) {
                // interfaces come and go (Radmin connects late) — rebuild every 15 s
                if refreshed.elapsed() > Duration::from_secs(15) {
                    sockets = interfaces()
                        .into_iter()
                        .filter_map(|(ip, b)| {
                            let s = UdpSocket::bind(SocketAddr::new(IpAddr::V4(ip), 0)).ok()?;
                            s.set_broadcast(true).ok()?;
                            Some((s, b))
                        })
                        .collect();
                    refreshed = Instant::now();
                }
                if let Ok(payload) = serde_json::to_vec(&beacon()) {
                    for (s, b) in &sockets {
                        let _ = s.send_to(&payload, (*b, DISCOVERY_PORT));
                        let _ = s.send_to(&payload, (Ipv4Addr::BROADCAST, DISCOVERY_PORT));
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("spawn advertiser");
    Advertiser { stop }
}

/// Client side: collects beacons; entries older than 4 s are dropped.
pub struct Browser {
    found: Arc<Mutex<HashMap<u64, Found>>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Browser {
    pub fn start() -> Option<Browser> {
        let sock = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_PORT)).ok()?;
        sock.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
        let found: Arc<Mutex<HashMap<u64, Found>>> = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (f, st) = (found.clone(), stop.clone());
        std::thread::Builder::new()
            .name("disc-browse".into())
            .spawn(move || {
                let mut buf = vec![0u8; 16 * 1024];
                while !st.load(Ordering::SeqCst) {
                    let Ok((n, src)) = sock.recv_from(&mut buf) else { continue };
                    let Ok(b) = serde_json::from_slice::<Beacon>(&buf[..n]) else { continue };
                    if b.magic != MAGIC {
                        continue;
                    }
                    let addr = SocketAddr::new(src.ip(), b.port);
                    let mut m = f.lock();
                    // same host on several networks: prefer a real LAN path over Radmin
                    let is_radmin = |a: &SocketAddr| matches!(a.ip(), IpAddr::V4(v) if v.octets()[0] == 26);
                    let keep_old = m.get(&b.instance).map(|o| o.seen.elapsed() < Duration::from_secs(3) && !is_radmin(&o.addr) && is_radmin(&addr)).unwrap_or(false);
                    if keep_old {
                        if let Some(o) = m.get_mut(&b.instance) {
                            o.beacon = b;
                            o.seen = Instant::now();
                        }
                    } else {
                        m.insert(b.instance, Found { beacon: b, addr, seen: Instant::now() });
                    }
                }
            })
            .ok()?;
        Some(Browser { found, stop })
    }

    pub fn list(&self) -> Vec<Found> {
        let mut m = self.found.lock();
        m.retain(|_, f| f.seen.elapsed() < Duration::from_secs(4));
        let mut v: Vec<Found> = m.values().cloned().collect();
        v.sort_by(|a, b| a.beacon.host.cmp(&b.beacon.host));
        v
    }
}

pub fn make_beacon(instance: u64, host: String, name: String, port: u16, password: bool, activity: Vec<(String, String)>) -> Beacon {
    let names: Vec<String> = activity.iter().map(|a| a.0.clone()).collect();
    let activity = activity.into_iter().filter(|a| !a.1.is_empty()).take(12).collect();
    Beacon { magic: MAGIC.into(), version: crate::proto::VERSION, instance, host, name, port, users: names.len() as u16, password, names, activity }
}
