//! diskurt relay: the same session server the desktop app runs when hosting, without UI/audio.
//!
//! Config via env (or a systemd EnvironmentFile):
//!   DISKURT_PORT      TCP+UDP port (default 47800)
//!   DISKURT_PASSWORD  password everyone uses to join (empty = open)
//!   DISKURT_ADMIN_KEY joining with this as the password makes you the owner
//!   DISKURT_QUEUE     video frames buffered per viewer (default 30)
//!   DISKURT_DATA      where channels, history and files are saved (default ./diskurt-data)

#[path = "../../src/proto.rs"]
mod proto;
#[path = "../../src/server.rs"]
mod server;

use std::net::{IpAddr, Ipv4Addr};

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

fn main() -> anyhow::Result<()> {
    let port: u16 = env("DISKURT_PORT", "47800").parse()?;
    let password = env("DISKURT_PASSWORD", "");
    let admin = env("DISKURT_ADMIN_KEY", "");
    let queue: usize = env("DISKURT_QUEUE", "30").parse()?;
    if admin.is_empty() {
        eprintln!("warning: DISKURT_ADMIN_KEY not set - the first person to join becomes owner");
    }
    let data = std::path::PathBuf::from(env("DISKURT_DATA", "diskurt-data"));
    std::fs::create_dir_all(&data)?;
    let _srv = server::start(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port, password, Some(admin), queue, true, data)?;
    println!("diskurt-relay listening on 0.0.0.0:{port} (tcp+udp), protocol v{}", proto::VERSION);
    loop {
        std::thread::park();
    }
}
