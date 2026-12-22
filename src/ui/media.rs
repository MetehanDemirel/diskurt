//! Inline previews for shared files: images (full quality, animated GIFs), text, zip listings,
//! video thumbnails. Decoding happens on a background thread; textures are made on the UI thread.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub enum Decoded {
    /// frames + per-frame delay in ms (one frame for stills)
    Image(Vec<(egui::ColorImage, u32)>),
    Text(String, bool),
    Zip(Vec<String>, usize),
    Failed(String),
}

#[allow(dead_code)] // Failed keeps its error text for debugging
pub enum Media {
    Loading(Arc<Mutex<Option<Decoded>>>),
    Image { frames: Vec<(egui::TextureHandle, u32)>, size: [usize; 2], start: Instant, total_ms: u32 },
    Text(String, bool),
    Zip(Vec<String>, usize),
    Failed(String),
}

/// Largest texture side we upload (GPU limits); bigger images are scaled down for display only.
const MAX_SIDE: u32 = 8192;

fn decode(path: &Path, kind: &str) -> Decoded {
    match kind {
        "image" => decode_image(path).unwrap_or_else(|e| Decoded::Failed(e.to_string())),
        "text" => match std::fs::read(path) {
            Ok(b) => {
                let cut = b.len() > 64 * 1024;
                let s = String::from_utf8_lossy(&b[..b.len().min(64 * 1024)]).replace('\t', "    ");
                Decoded::Text(s, cut)
            }
            Err(e) => Decoded::Failed(e.to_string()),
        },
        "zip" => match std::fs::File::open(path).map_err(anyhow::Error::from).and_then(|f| zip::ZipArchive::new(f).map_err(anyhow::Error::from)) {
            Ok(z) => {
                let n = z.len();
                Decoded::Zip(z.file_names().take(14).map(|s| s.to_string()).collect(), n)
            }
            Err(e) => Decoded::Failed(e.to_string()),
        },
        _ => Decoded::Failed("no preview".into()),
    }
}

fn to_color(img: image::RgbaImage) -> egui::ColorImage {
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        let k = MAX_SIDE as f32 / img.width().max(img.height()) as f32;
        image::imageops::resize(&img, (img.width() as f32 * k) as u32, (img.height() as f32 * k) as u32, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let (w, h) = img.dimensions();
    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img)
}

fn decode_image(path: &Path) -> anyhow::Result<Decoded> {
    use image::AnimationDecoder;
    let is_gif = path.extension().map(|e| e.eq_ignore_ascii_case("gif")).unwrap_or(false);
    if is_gif {
        let f = std::io::BufReader::new(std::fs::File::open(path)?);
        let dec = image::codecs::gif::GifDecoder::new(f)?;
        let mut frames = Vec::new();
        for fr in dec.into_frames().take(400) {
            let fr = fr?;
            let (n, d) = fr.delay().numer_denom_ms();
            let ms = (n / d.max(1)).max(20);
            frames.push((to_color(fr.into_buffer()), ms));
        }
        if !frames.is_empty() {
            return Ok(Decoded::Image(frames));
        }
    }
    let img = image::ImageReader::open(path)?.with_guessed_format()?.decode()?.to_rgba8();
    Ok(Decoded::Image(vec![(to_color(img), 0)]))
}

#[derive(Default)]
pub struct MediaStore {
    items: HashMap<u64, Media>,
    thumbs: HashMap<u64, Option<egui::TextureHandle>>,
    /// remote images being downloaded: id -> local path once done
    fetching: HashMap<u64, Arc<Mutex<Option<Option<PathBuf>>>>>,
}

impl MediaStore {
    /// Get (starting a background decode if needed) the preview for a downloaded file.
    pub fn get(&mut self, ctx: &egui::Context, id: u64, path: &Path, kind: &str) -> &Media {
        if !self.items.contains_key(&id) {
            let slot = Arc::new(Mutex::new(None));
            let (s2, p, k, c) = (slot.clone(), path.to_path_buf(), kind.to_string(), ctx.clone());
            std::thread::spawn(move || {
                *s2.lock() = Some(decode(&p, &k));
                c.request_repaint();
            });
            self.items.insert(id, Media::Loading(slot));
        }
        // promote finished decodes to textures
        let ready = match self.items.get(&id) {
            Some(Media::Loading(slot)) => slot.lock().take(),
            _ => None,
        };
        if let Some(d) = ready {
            let m = match d {
                Decoded::Image(frames) => {
                    let size = frames[0].0.size;
                    let total_ms = frames.iter().map(|f| f.1).sum();
                    let frames = frames.into_iter().enumerate().map(|(i, (img, ms))| (ctx.load_texture(format!("media-{id}-{i}"), img, egui::TextureOptions::LINEAR), ms)).collect();
                    Media::Image { frames, size, start: Instant::now(), total_ms }
                }
                Decoded::Text(s, cut) => Media::Text(s, cut),
                Decoded::Zip(v, n) => Media::Zip(v, n),
                Decoded::Failed(e) => Media::Failed(e),
            };
            self.items.insert(id, m);
        }
        &self.items[&id]
    }

    /// An image from the web (GIF search previews): downloaded to the cache, then decoded.
    pub fn remote(&mut self, ctx: &egui::Context, url: &str) -> Option<&Media> {
        let id = id_of(url);
        if !self.items.contains_key(&id) {
            let slot = self.fetching.entry(id).or_insert_with(|| {
                let slot = Arc::new(Mutex::new(None));
                let (s2, u, c) = (slot.clone(), url.to_string(), ctx.clone());
                std::thread::spawn(move || {
                    let path = crate::files::cache_dir().join(format!("web-{id:016x}.gif"));
                    let ok = path.exists() || crate::net::download(&u, &path, 15 * 1024 * 1024, |_, _| true).is_ok();
                    *s2.lock() = Some(ok.then_some(path));
                    c.request_repaint();
                });
                slot
            });
            let done = slot.lock().take();
            match done {
                Some(Some(path)) => {
                    self.fetching.remove(&id);
                    return Some(self.get(ctx, id, &path, "image"));
                }
                Some(None) => {
                    self.fetching.remove(&id);
                    self.items.insert(id, Media::Failed("download failed".into()));
                }
                None => return None,
            }
        }
        let path = PathBuf::new();
        Some(self.get(ctx, id, &path, "image"))
    }

    /// Thumbnail sent along with a video (base64 JPEG).
    pub fn thumb(&mut self, ctx: &egui::Context, id: u64, b64: &str) -> Option<egui::TextureHandle> {
        self.thumbs
            .entry(id)
            .or_insert_with(|| {
                use base64::Engine;
                let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
                let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
                Some(ctx.load_texture(format!("thumb-{id}"), to_color(img), egui::TextureOptions::LINEAR))
            })
            .clone()
    }
}

/// Current frame of a (possibly animated) image.
pub fn frame_of(frames: &[(egui::TextureHandle, u32)], start: Instant, total_ms: u32, ctx: &egui::Context) -> egui::TextureHandle {
    if frames.len() <= 1 || total_ms == 0 {
        return frames[0].0.clone();
    }
    let mut t = (start.elapsed().as_millis() as u64 % total_ms as u64) as u32;
    for (tex, ms) in frames {
        if t < *ms {
            ctx.request_repaint_after(std::time::Duration::from_millis((*ms - t) as u64));
            return tex.clone();
        }
        t -= ms;
    }
    frames[0].0.clone()
}

/// Media id for things that aren't hosted files (links, local files); high bit keeps them apart.
pub fn id_of(key: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    h.finish() | (1 << 63)
}

pub fn open_with_default(path: &PathBuf) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}
