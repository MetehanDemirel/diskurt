//! Small blocking HTTP client (Windows TLS via SChannel) for link previews, GIF search and updates.

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

pub const USER_AGENT: &str = concat!("Mozilla/5.0 (compatible; diskurt/", env!("CARGO_PKG_VERSION"), "; +https://github.com/MetehanDemirel/diskurt)");

pub fn agent() -> &'static ureq::Agent {
    static A: OnceLock<ureq::Agent> = OnceLock::new();
    A.get_or_init(|| {
        let mut b = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(6)).timeout_read(Duration::from_secs(15)).user_agent(USER_AGENT).redirects(6);
        if let Ok(tls) = native_tls::TlsConnector::new() {
            b = b.tls_connector(std::sync::Arc::new(tls));
        }
        b.build()
    })
}

pub struct Fetched {
    pub content_type: String,
    pub final_url: String,
    pub body: Vec<u8>,
    /// body was cut at the limit
    pub truncated: bool,
}

/// GET at most `max` bytes of `url`.
pub fn get(url: &str, max: usize) -> anyhow::Result<Fetched> {
    let resp = agent().get(url).set("Accept-Language", "en-US,en;q=0.8").call()?;
    let content_type = resp.header("content-type").unwrap_or("").to_lowercase();
    let final_url = resp.get_url().to_string();
    let mut body = Vec::new();
    resp.into_reader().take(max as u64 + 1).read_to_end(&mut body)?;
    let truncated = body.len() > max;
    body.truncate(max);
    Ok(Fetched { content_type, final_url, body, truncated })
}

pub fn get_json(url: &str) -> anyhow::Result<serde_json::Value> {
    let f = get(url, 4 * 1024 * 1024)?;
    Ok(serde_json::from_slice(&f.body)?)
}

/// Stream `url` into `path`, reporting (done, total) bytes. Fails past `max` bytes.
pub fn download(url: &str, path: &std::path::Path, max: u64, mut progress: impl FnMut(u64, u64) -> bool) -> anyhow::Result<()> {
    let resp = agent().get(url).call()?;
    let total: u64 = resp.header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if total > max {
        anyhow::bail!("file is too big ({} MB)", total / 1_000_000);
    }
    let tmp = path.with_extension("part");
    let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
    let mut r = resp.into_reader();
    let mut buf = vec![0u8; 256 * 1024];
    let mut done = 0u64;
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > max {
            drop(out);
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("file is too big");
        }
        std::io::Write::write_all(&mut out, &buf[..n])?;
        if !progress(done, total) {
            drop(out);
            let _ = std::fs::remove_file(&tmp);
            anyhow::bail!("cancelled");
        }
    }
    std::io::Write::flush(&mut out)?;
    drop(out);
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn urlencode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Open a URL in the default browser.
pub fn open_url(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).creation_flags(0x0800_0000).spawn();
    }
}
