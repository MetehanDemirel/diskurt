//! Dropped folders travel as a .7z (LZMA2, small on the wire) and are saved as a plain .zip
//! (opens anywhere) on the receiving side. Both directions report progress.

use sevenz_rust2::encoder_options::Lzma2Options;
use sevenz_rust2::{ArchiveEntry, ArchiveReader, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// Folders bigger than this go as .7z (worth the CPU); smaller ones as a plain .zip.
pub const SEVENZ_ABOVE: u64 = 100 * 1024 * 1024;

#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub finished: AtomicBool,
    pub cancel: AtomicBool,
    pub error: parking_lot::Mutex<Option<String>>,
    pub result: parking_lot::Mutex<Option<PathBuf>>,
}

impl Progress {
    pub fn frac(&self) -> f32 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 { 0.0 } else { self.done.load(Ordering::Relaxed) as f32 / t as f32 }
    }
}

/// Already-compressed formats are stored as-is; squeezing them again only costs time.
fn incompressible(p: &Path) -> bool {
    let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(
        ext.as_str(),
        "zip" | "7z" | "rar" | "gz" | "xz" | "bz2" | "zst" | "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "heic" | "mp4" | "mkv" | "mov" | "webm" | "avi" | "mp3" | "ogg" | "opus" | "m4a" | "aac" | "flac" | "pak" | "cab" | "msi" | "apk" | "docx" | "xlsx" | "pptx"
    )
}

fn walk(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, String, bool)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let rel = p.strip_prefix(base).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        if p.is_dir() {
            out.push((p.clone(), rel, true));
            walk(&p, base, out);
        } else {
            out.push((p, rel, false));
        }
    }
}

struct Counting<R> {
    inner: R,
    prog: Arc<Progress>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.prog.cancel.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.prog.done.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Pack `dir` into `<temp>/<name>.7z` on a background thread.
pub fn pack(dir: PathBuf) -> Arc<Progress> {
    let prog = Arc::new(Progress::default());
    let p = prog.clone();
    std::thread::spawn(move || {
        let r = (|| -> anyhow::Result<PathBuf> {
            let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "folder".into());
            let base = dir.parent().unwrap_or(&dir).to_path_buf();
            let mut items = vec![(dir.clone(), name.clone(), true)];
            walk(&dir, &base, &mut items);
            let total: u64 = items.iter().filter(|i| !i.2).filter_map(|i| std::fs::metadata(&i.0).ok()).map(|m| m.len()).sum();
            p.total.store(total.max(1), Ordering::Relaxed);
            let out = std::env::temp_dir().join(format!("diskurt-pack-{}", rand::random::<u32>()));
            std::fs::create_dir_all(&out)?;
            if total <= SEVENZ_ABOVE {
                // small folders: a plain .zip is quick and everyone can open it
                let dest = out.join(format!("{name}.zip"));
                let mut zw = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&dest)?));
                for (path, rel, is_dir) in items {
                    let opts = zip::write::SimpleFileOptions::default().compression_method(if incompressible(&path) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated });
                    if is_dir {
                        zw.add_directory(rel, opts)?;
                        continue;
                    }
                    zw.start_file(rel, opts)?;
                    std::io::copy(&mut Counting { inner: std::fs::File::open(&path)?, prog: p.clone() }, &mut zw)?;
                }
                zw.finish()?;
                return Ok(dest);
            }
            let dest = out.join(format!("{name}.7z"));
            let mut w = ArchiveWriter::create(&dest)?;
            // smaller folders get the stronger preset; big ones stay quick
            let level = if total < 256 * 1024 * 1024 { 7 } else { 3 };
            let threads = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2).clamp(1, 8);
            let lzma = || vec![EncoderConfiguration::new(EncoderMethod::LZMA2).with_options(Lzma2Options::from_level_mt(level, threads, 16 * 1024 * 1024).into())];
            for (path, rel, is_dir) in items {
                if is_dir {
                    w.push_archive_entry::<std::fs::File>(ArchiveEntry::new_directory(&rel), None)?;
                    continue;
                }
                w.set_content_methods(if incompressible(&path) { vec![EncoderConfiguration::new(EncoderMethod::COPY)] } else { lzma() });
                let f = std::fs::File::open(&path)?;
                let reader = Counting { inner: std::io::BufReader::new(f), prog: p.clone() };
                w.push_archive_entry(ArchiveEntry::from_path(&path, rel), Some(reader))?;
            }
            w.finish()?;
            Ok(dest)
        })();
        match r {
            Ok(dest) => *p.result.lock() = Some(dest),
            Err(e) => *p.error.lock() = Some(e.to_string()),
        }
        p.finished.store(true, Ordering::SeqCst);
    });
    prog
}

/// Turn a received folder `.7z` into `<downloads>/<name>.zip` (deflate) on a background thread.
pub fn to_zip(src: PathBuf, dest_dir: PathBuf, name: String) -> Arc<Progress> {
    let prog = Arc::new(Progress::default());
    let p = prog.clone();
    std::thread::spawn(move || {
        let r = (|| -> anyhow::Result<PathBuf> {
            let mut rd = ArchiveReader::open(&src, Password::empty())?;
            let total: u64 = rd.archive().files.iter().map(|f| f.size).sum();
            p.total.store(total.max(1), Ordering::Relaxed);
            let stem = name.trim_end_matches(".7z");
            let mut dest = dest_dir.join(format!("{stem}.zip"));
            let mut i = 2;
            while dest.exists() {
                dest = dest_dir.join(format!("{stem} ({i}).zip"));
                i += 1;
            }
            let out = std::fs::File::create(&dest)?;
            let mut zw = zip::ZipWriter::new(std::io::BufWriter::new(out));
            let mut buf = vec![0u8; 256 * 1024];
            let mut failed: Option<String> = None;
            rd.for_each_entries(|entry, reader| {
                if p.cancel.load(Ordering::Relaxed) {
                    failed = Some("cancelled".into());
                    return Ok(false);
                }
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(if incompressible(Path::new(entry.name())) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated })
                    .large_file(entry.size > 0xFFFF_0000);
                if entry.is_directory {
                    if let Err(e) = zw.add_directory(entry.name(), opts) {
                        failed = Some(e.to_string());
                        return Ok(false);
                    }
                    return Ok(true);
                }
                if let Err(e) = zw.start_file(entry.name(), opts) {
                    failed = Some(e.to_string());
                    return Ok(false);
                }
                loop {
                    let n = reader.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    zw.write_all(&buf[..n])?;
                    p.done.fetch_add(n as u64, Ordering::Relaxed);
                }
                Ok(true)
            })?;
            if let Some(e) = failed {
                drop(zw);
                let _ = std::fs::remove_file(&dest);
                anyhow::bail!(e);
            }
            zw.finish()?;
            Ok(dest)
        })();
        match r {
            Ok(dest) => *p.result.lock() = Some(dest),
            Err(e) => *p.error.lock() = Some(e.to_string()),
        }
        p.finished.store(true, Ordering::SeqCst);
    });
    prog
}
