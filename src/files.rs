//! Direct peer-to-peer file transfer. Each client serves its offered files on a TCP port;
//! receivers connect straight to the sender over the VPN (no host relay, full speed).

use parking_lot::Mutex;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CHUNK: usize = 1 << 20;

pub struct Transfer {
    pub name: String,
    pub size: u64,
    pub upload: bool,
    pub done: AtomicU64,
    pub finished: AtomicBool,
    pub error: Mutex<Option<String>>,
    pub started: Instant,
    pub path: Option<PathBuf>,
    pub cancel: AtomicBool,
}

impl Transfer {
    pub fn new(name: String, size: u64, upload: bool, path: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            name,
            size,
            upload,
            done: AtomicU64::new(0),
            finished: AtomicBool::new(false),
            error: Mutex::new(None),
            started: Instant::now(),
            path,
            cancel: AtomicBool::new(false),
        })
    }
}

pub struct FileService {
    offered: Mutex<HashMap<u64, PathBuf>>,
    pub transfers: Mutex<Vec<Arc<Transfer>>>,
    pub downloads: Mutex<HashMap<u64, Arc<Transfer>>>,
    /// hosted files being received: id -> (open file, transfer)
    pub hosted_rx: Mutex<HashMap<u64, (File, Arc<Transfer>)>>,
    /// hosted uploads in flight: up -> transfer
    pub uploads: Mutex<HashMap<u32, Arc<Transfer>>>,
    pub port: u16,
}

impl FileService {
    pub fn start(bind: IpAddr, port: u16) -> anyhow::Result<Arc<FileService>> {
        let any = IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED);
        let listener = TcpListener::bind(SocketAddr::new(bind, port))
            .or_else(|_| TcpListener::bind(SocketAddr::new(bind, 0)))
            .or_else(|_| TcpListener::bind(SocketAddr::new(any, port)))
            .or_else(|_| TcpListener::bind(SocketAddr::new(any, 0)))?;
        let port = listener.local_addr()?.port();
        let svc = Arc::new(FileService {
            offered: Mutex::new(HashMap::new()),
            transfers: Mutex::new(Vec::new()),
            downloads: Mutex::new(HashMap::new()),
            hosted_rx: Mutex::new(HashMap::new()),
            uploads: Mutex::new(HashMap::new()),
            port,
        });
        let weak = Arc::downgrade(&svc);
        std::thread::Builder::new().name("file-srv".into()).spawn(move || {
            for s in listener.incoming() {
                let Some(svc) = weak.upgrade() else { break };
                if let Ok(s) = s {
                    std::thread::spawn(move || svc.serve(s));
                }
            }
        })?;
        Ok(svc)
    }

    pub fn offer(&self, path: PathBuf) -> Option<(u64, String, u64)> {
        let size = std::fs::metadata(&path).ok()?.len();
        let name = path.file_name()?.to_string_lossy().to_string();
        let id: u64 = rand::random();
        self.offered.lock().insert(id, path);
        Some((id, name, size))
    }

    fn serve(&self, mut s: TcpStream) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let mut idb = [0u8; 8];
        if s.read_exact(&mut idb).is_err() {
            return;
        }
        let Some(path) = self.offered.lock().get(&u64::from_le_bytes(idb)).cloned() else { return };
        let Ok(f) = File::open(&path) else { return };
        let size = f.metadata().map(|m| m.len()).unwrap_or(0);
        let t = Transfer::new(path.file_name().unwrap_or_default().to_string_lossy().to_string(), size, true, Some(path));
        self.transfers.lock().push(t.clone());
        let r = (|| -> std::io::Result<()> {
            s.write_all(&size.to_le_bytes())?;
            let mut f = BufReader::with_capacity(CHUNK, f);
            let mut buf = vec![0u8; CHUNK];
            loop {
                if t.cancel.load(Ordering::Relaxed) {
                    return Err(std::io::Error::other("cancelled"));
                }
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                s.write_all(&buf[..n])?;
                t.done.fetch_add(n as u64, Ordering::Relaxed);
            }
            s.flush()
        })();
        if let Err(e) = r {
            *t.error.lock() = Some(e.to_string());
        }
        t.finished.store(true, Ordering::SeqCst);
    }

    pub fn download(self: &Arc<Self>, addr: String, id: u64, name: String, size: u64, save: PathBuf) {
        let t = Transfer::new(name, size, false, Some(save.clone()));
        self.transfers.lock().push(t.clone());
        self.downloads.lock().insert(id, t.clone());
        std::thread::spawn(move || {
            let r = (|| -> anyhow::Result<()> {
                let addr: SocketAddr = addr.parse()?;
                let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
                s.write_all(&id.to_le_bytes())?;
                let mut sz = [0u8; 8];
                s.read_exact(&mut sz)?;
                let size = u64::from_le_bytes(sz);
                let mut f = BufWriter::with_capacity(CHUNK, File::create(&save)?);
                let mut buf = vec![0u8; CHUNK];
                let mut got = 0u64;
                while got < size {
                    if t.cancel.load(Ordering::Relaxed) {
                        drop(f);
                        let _ = std::fs::remove_file(&save);
                        anyhow::bail!("cancelled");
                    }
                    let n = s.read(&mut buf)?;
                    if n == 0 {
                        anyhow::bail!("connection closed at {got}/{size} bytes");
                    }
                    f.write_all(&buf[..n])?;
                    got += n as u64;
                    t.done.store(got, Ordering::Relaxed);
                }
                f.flush()?;
                Ok(())
            })();
            if let Err(e) = r {
                *t.error.lock() = Some(e.to_string());
            }
            t.finished.store(true, Ordering::SeqCst);
        });
    }
}

/// Session-only cache for hosted files (deleted on exit).
/// Downloaded chat files (images, videos…), kept between sessions so they don't download again.
pub fn cache_dir() -> PathBuf {
    crate::settings::sub_dir("cache")
}

pub fn cache_path(id: u64, name: &str) -> PathBuf {
    let safe: String = name.chars().map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).collect();
    cache_dir().join(format!("{id}_{safe}"))
}

/// Keep the cache under 2 GB: oldest files go first. Also removes the old per-session temp
/// caches older versions left behind.
pub fn trim_cache() {
    const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
    if let Ok(rd) = std::fs::read_dir(std::env::temp_dir()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with("diskurt-cache-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(cache_dir())
        .map(|rd| rd.flatten().filter_map(|e| e.metadata().ok().filter(|m| m.is_file()).map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))).collect())
        .unwrap_or_default();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort_by_key(|f| f.0);
    for (_, len, p) in files {
        if total <= LIMIT {
            break;
        }
        if std::fs::remove_file(&p).is_ok() {
            total -= len;
        }
    }
}

pub fn kind(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => "image",
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "flv" | "wmv" => "video",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "opus" | "aac" => "audio",
        "txt" | "md" | "log" | "json" | "csv" | "ini" | "cfg" | "toml" | "yaml" | "yml" | "xml" | "html" | "css" | "js" | "ts" | "rs" | "py" | "c" | "cpp" | "h" | "cs" | "java" | "lua" | "sh" | "bat" | "ps1" | "sql" | "srt" => "text",
        "zip" => "zip",
        "rar" | "7z" | "tar" | "gz" => "archive",
        _ => "file",
    }
}
