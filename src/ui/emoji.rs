//! Emoji: the full Unicode set (incl. flags) drawn from Apple's 64 px sprite sheet
//! (emoji-datasource-apple, downloaded once into the data folder and mipmapped so it stays sharp
//! at any size). Also :shortcode: replacement, recents and the picker's categories.

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Composer,
    React(u64),
    Dm,
}

pub const QUICK: [&str; 8] = ["😭", "🤍", "😂", "👍", "❤️", "🔥", "💀", "🎉"];

/// (tab icon, name)
pub const CATEGORIES: [(&str, &str); 9] = [
    ("😀", "Smileys & Emotion"),
    ("👋", "People & Body"),
    ("🐻", "Animals & Nature"),
    ("🍔", "Food & Drink"),
    ("✈️", "Travel & Places"),
    ("⚽", "Activities"),
    ("💡", "Objects"),
    ("❤️", "Symbols"),
    ("🏁", "Flags"),
];

const CLASSIC: &[(&str, &str)] = &[(":)", "🙂"), (":D", "😄"), (";)", "😉"), (":(", "🙁"), (":P", "😛"), ("<3", "❤️")];

pub struct Def {
    pub ch: String,
    pub cat: u8,
    x: u16,
    y: u16,
    pub names: Vec<String>,
}

struct Table {
    defs: Vec<Def>,
    by_key: HashMap<String, usize>,
    by_name: HashMap<String, usize>,
}

fn strip(e: &str) -> String {
    e.chars().filter(|c| *c != '\u{fe0f}').collect()
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let mut defs = Vec::new();
        for line in include_str!("../../assets/emoji.tsv").lines() {
            let mut it = line.split('\t');
            let (Some(ch), Some(cat), Some(x), Some(y), Some(names)) = (it.next(), it.next(), it.next(), it.next(), it.next()) else { continue };
            defs.push(Def { ch: ch.to_string(), cat: cat.parse().unwrap_or(7), x: x.parse().unwrap_or(0), y: y.parse().unwrap_or(0), names: names.split(',').map(|s| s.to_string()).collect() });
        }
        let by_key = defs.iter().enumerate().map(|(i, d)| (strip(&d.ch), i)).collect();
        let mut by_name = HashMap::new();
        for (i, d) in defs.iter().enumerate() {
            for n in &d.names {
                by_name.entry(n.clone()).or_insert(i);
            }
        }
        Table { defs, by_key, by_name }
    })
}

/// The table entry for an emoji, if we know it.
pub fn def(e: &str) -> Option<&'static Def> {
    let t = table();
    t.by_key.get(&strip(e)).map(|i| &t.defs[*i])
}

pub fn index_of(d: &Def) -> Option<usize> {
    table().by_key.get(&strip(&d.ch)).copied()
}

pub fn def_at(i: usize) -> Option<&'static Def> {
    table().defs.get(i)
}

pub fn in_category(cat: usize) -> impl Iterator<Item = &'static Def> {
    table().defs.iter().filter(move |d| d.cat as usize == cat)
}

pub fn search(q: &str) -> Vec<&'static Def> {
    let q = q.trim().trim_matches(':').to_lowercase().replace(' ', "_");
    if q.is_empty() {
        return Vec::new();
    }
    let t = table();
    let mut starts: Vec<&Def> = t.defs.iter().filter(|d| d.names.iter().any(|n| n.starts_with(&q))).collect();
    let more: Vec<&Def> = t.defs.iter().filter(|d| !d.names.iter().any(|n| n.starts_with(&q)) && d.names.iter().any(|n| n.contains(&q))).collect();
    starts.extend(more);
    starts.truncate(120);
    starts
}

/// Replace :shortcodes: (and a few classic emoticons as whole words) with emoji.
pub fn replace_shortcodes(s: &str) -> String {
    let t = table();
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find(':') {
        out.push_str(&rest[..a]);
        let after = &rest[a + 1..];
        match after.find(':') {
            Some(b) if b > 0 && after[..b].chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '+' || c == '-') => {
                if let Some(i) = t.by_name.get(&after[..b].to_lowercase()) {
                    out.push_str(&t.defs[*i].ch);
                    rest = &after[b + 1..];
                    continue;
                }
                out.push(':');
                rest = after;
            }
            _ => {
                out.push(':');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.split(' ').map(|w| CLASSIC.iter().find(|(k, _)| *k == w).map(|(_, v)| *v).unwrap_or(w)).collect::<Vec<_>>().join(" ")
}

/// Shortcode suggestions for the word being typed (":fi" → fire).
pub fn suggest(prefix: &str) -> Vec<(String, &'static str)> {
    if prefix.len() < 3 || !prefix.starts_with(':') || prefix[1..].contains(':') {
        return Vec::new();
    }
    let q = prefix[1..].to_lowercase();
    let t = table();
    let mut v: Vec<(String, &'static str)> = Vec::new();
    for d in &t.defs {
        if let Some(n) = d.names.iter().find(|n| n.starts_with(&q)) {
            v.push((format!(":{n}:"), d.ch.as_str()));
            if v.len() >= 8 {
                break;
            }
        }
    }
    v
}

// ---------------- images ----------------

const SHEET_URL: &str = "https://cdn.jsdelivr.net/npm/emoji-datasource-apple@15.1.2/img/apple/sheets/64.png";
/// 64 px images with 1 px padding on each side
const CELL: u32 = 66;

fn sheet_path() -> std::path::PathBuf {
    crate::settings::sub_dir("emoji").join("apple-64.png")
}

/// The decoded sheet, kept on the CPU: every emoji is cut out and scaled to the exact pixel
/// size it's drawn at (sampling the big sheet on the GPU looked rough at 20-30 px).
static SHEET: std::sync::Mutex<Option<std::sync::Arc<image::RgbaImage>>> = std::sync::Mutex::new(None);

thread_local! {
    /// (emoji index, pixel size) → texture
    static TILES: std::cell::RefCell<HashMap<(usize, u32), egui::TextureHandle>> = Default::default();
}

/// Load (downloading the first time) the emoji sheet in the background.
pub fn init(ctx: &egui::Context) {
    let ctx = ctx.clone();
    // the old Twemoji sheet isn't used any more
    let _ = std::fs::remove_file(crate::settings::sub_dir("emoji").join("twitter-32.png"));
    std::thread::spawn(move || {
        let path = sheet_path();
        if !path.exists() {
            let tmp = path.with_extension("part");
            if crate::net::download(SHEET_URL, &tmp, 40 * 1024 * 1024, |_, _| true).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
        let Ok(bytes) = std::fs::read(&path) else { return };
        let Ok(img) = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) else {
            let _ = std::fs::remove_file(&path);
            return;
        };
        *SHEET.lock().unwrap() = Some(std::sync::Arc::new(img.to_rgba8()));
        ctx.request_repaint();
    });
}

/// The emoji at `idx`, `px`×`px` pixels: premultiplied, then downscaled with Lanczos so the
/// edges stay clean (no dark fringes from transparent pixels).
fn tile(ctx: &egui::Context, idx: usize, px: u32) -> Option<egui::TextureHandle> {
    if let Some(t) = TILES.with(|m| m.borrow().get(&(idx, px)).cloned()) {
        return Some(t);
    }
    let sheet = SHEET.lock().unwrap().clone()?;
    let d = &table().defs[idx];
    let (x, y) = (d.x as u32 * CELL + 1, d.y as u32 * CELL + 1);
    if x + 64 > sheet.width() || y + 64 > sheet.height() {
        return None;
    }
    let mut cell = image::imageops::crop_imm(&*sheet, x, y, 64, 64).to_image();
    for p in cell.pixels_mut() {
        let a = p[3] as u32;
        for c in 0..3 {
            p[c] = ((p[c] as u32 * a + 127) / 255) as u8;
        }
    }
    let out = if px == 64 { cell } else { image::imageops::resize(&cell, px, px, image::imageops::FilterType::Lanczos3) };
    let img = egui::ColorImage::from_rgba_premultiplied([px as usize, px as usize], out.as_raw());
    let t = ctx.load_texture(format!("emoji-{idx}-{px}"), img, egui::TextureOptions::LINEAR);
    TILES.with(|m| m.borrow_mut().insert((idx, px), t.clone()));
    Some(t)
}

/// An emoji as a `px`×`px` straight-alpha image (for drawing into pictures).
pub fn rgba(e: &str, px: u32) -> Option<image::RgbaImage> {
    let t = table();
    let &idx = t.by_key.get(&strip(e))?;
    let sheet = SHEET.lock().unwrap().clone()?;
    let d = &t.defs[idx];
    let (x, y) = (d.x as u32 * CELL + 1, d.y as u32 * CELL + 1);
    let cell = image::imageops::crop_imm(&*sheet, x, y, 64, 64).to_image();
    Some(image::imageops::resize(&cell, px, px, image::imageops::FilterType::Lanczos3))
}

/// Paint an emoji into `rect`, tinted (white = as is); returns false if we have no image for it.
pub fn paint_tinted(ui: &egui::Ui, rect: egui::Rect, e: &str, tint: egui::Color32) -> bool {
    let t = table();
    let Some(&idx) = t.by_key.get(&strip(e)) else { return false };
    // exact physical pixels, so the texture maps 1:1 onto the screen
    let ppp = ui.ctx().pixels_per_point();
    let px = ((rect.width() * ppp).round() as u32).clamp(8, 64);
    let Some(tex) = tile(ui.ctx(), idx, px) else { return false };
    // snap to the pixel grid so it isn't resampled again (bigger than 64 px: just scale up)
    let r = if rect.width() * ppp > 64.5 {
        rect
    } else {
        let min = egui::pos2((rect.min.x * ppp).round() / ppp, (rect.min.y * ppp).round() / ppp);
        egui::Rect::from_min_size(min, egui::Vec2::splat(px as f32 / ppp))
    };
    ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), tint);
    true
}

/// Paint an emoji into `rect`; returns false if we have no image for it.
pub fn paint(ui: &egui::Ui, rect: egui::Rect, e: &str) -> bool {
    paint_tinted(ui, rect, e, egui::Color32::WHITE)
}

fn known(e: &str) -> bool {
    table().by_key.contains_key(&strip(e))
}

/// Remember an emoji as recently used (newest first, 24 kept).
pub fn remember(recent: &mut Vec<String>, e: &str) {
    recent.retain(|x| x != e);
    recent.insert(0, e.to_string());
    recent.truncate(24);
}

/// Quick reactions for the hover bar / menu: recents first, then Discord-ish defaults.
pub fn quick(recent: &[String], n: usize) -> Vec<String> {
    let mut v: Vec<String> = recent.iter().take(n).cloned().collect();
    for d in QUICK {
        if v.len() >= n {
            break;
        }
        if !v.iter().any(|x| x == d) {
            v.push(d.to_string());
        }
    }
    v
}

pub enum Seg<'a> {
    Text(&'a str),
    Emoji(&'a str),
}

/// Split text into plain runs and known emoji (longest match first, up to 8 code points).
pub fn segments(s: &str) -> Vec<Seg<'_>> {
    let idx: Vec<usize> = s.char_indices().map(|(i, _)| i).chain(std::iter::once(s.len())).collect();
    let mut out = Vec::new();
    let (mut i, mut text_start) = (0usize, 0usize);
    while i + 1 < idx.len() {
        let mut hit = None;
        let first = s[idx[i]..].chars().next().map(|c| c as u32).unwrap_or(0);
        if first > 0x2000 || first == 0x23 || first == 0x2a || (0x30..=0x39).contains(&first) || first == 0xa9 || first == 0xae {
            for len in (1..=8).rev() {
                if i + len < idx.len() {
                    let cand = &s[idx[i]..idx[i + len]];
                    // keycaps (#, *, digits) only count with their combining mark
                    if first < 0x80 && !cand.contains('\u{20e3}') {
                        continue;
                    }
                    if known(cand) {
                        hit = Some(len);
                        break;
                    }
                }
            }
        }
        match hit {
            Some(len) => {
                if idx[i] > text_start {
                    out.push(Seg::Text(&s[text_start..idx[i]]));
                }
                let mut end = i + len;
                // swallow a trailing variation selector
                if end + 1 < idx.len() && &s[idx[end]..idx[end + 1]] == "\u{fe0f}" {
                    end += 1;
                }
                out.push(Seg::Emoji(&s[idx[i]..idx[end]]));
                i = end;
                text_start = idx[i];
            }
            None => i += 1,
        }
    }
    if text_start < s.len() {
        out.push(Seg::Text(&s[text_start..]));
    }
    out
}

/// Emoji-only message (Discord renders these big).
pub fn only_emoji(s: &str) -> bool {
    let segs = segments(s.trim());
    !segs.is_empty() && segs.len() <= 10 && segs.iter().all(|g| match g {
        Seg::Emoji(_) => true,
        Seg::Text(t) => t.trim().is_empty(),
    })
}
