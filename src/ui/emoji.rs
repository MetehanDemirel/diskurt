//! Emoji: the full Unicode set (incl. flags) from the Twemoji sprite sheet (emoji-datasource,
//! downloaded once into the data folder), plus crisp embedded Twemoji PNGs for common ones.
//! Also :shortcode: replacement and the picker's categories.

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Composer,
    React(u64),
    Dm,
}

pub const QUICK: [&str; 8] = ["👍", "😂", "❤️", "🔥", "😮", "😢", "🎉", "💀"];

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

pub fn name_of(e: &str) -> Option<&'static str> {
    let t = table();
    t.by_key.get(&strip(e)).map(|i| t.defs[*i].names[0].as_str())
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

include!(concat!(env!("OUT_DIR"), "/twemoji.rs"));

fn key(e: &str) -> String {
    let cps: Vec<u32> = e.chars().map(|c| c as u32).collect();
    let keep_fe0f = cps.contains(&0x200d);
    cps.iter().filter(|c| keep_fe0f || **c != 0xfe0f).map(|c| format!("{c:x}")).collect::<Vec<_>>().join("-")
}

fn png(e: &str) -> Option<&'static [u8]> {
    let k = key(e);
    TWEMOJI.binary_search_by(|(n, _)| (*n).cmp(k.as_str())).ok().map(|i| TWEMOJI[i].1)
}

const SHEET_URL: &str = "https://cdn.jsdelivr.net/npm/emoji-datasource-twitter@15.1.2/img/twitter/sheets/32.png";
const CELL: f32 = 34.0;

fn sheet_path() -> std::path::PathBuf {
    crate::settings::sub_dir("emoji").join("twitter-32.png")
}

struct Sheet {
    tex: egui::TextureHandle,
    size: egui::Vec2,
}

thread_local! {
    static CACHE: std::cell::RefCell<HashMap<String, Option<egui::TextureHandle>>> = Default::default();
    static SHEET: std::cell::RefCell<Option<Sheet>> = const { std::cell::RefCell::new(None) };
}

static SHEET_RGBA: std::sync::Mutex<Option<egui::ColorImage>> = std::sync::Mutex::new(None);

/// Load (downloading the first time) the emoji sheet in the background.
pub fn init(ctx: &egui::Context) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let path = sheet_path();
        if !path.exists() {
            let _ = crate::net::download(SHEET_URL, &path, 20 * 1024 * 1024, |_, _| true);
        }
        let Ok(bytes) = std::fs::read(&path) else { return };
        let Ok(img) = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) else {
            let _ = std::fs::remove_file(&path);
            return;
        };
        let img = img.to_rgba8();
        let (w, h) = img.dimensions();
        *SHEET_RGBA.lock().unwrap() = Some(egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img));
        ctx.request_repaint();
    });
}

fn with_sheet<R>(ctx: &egui::Context, f: impl FnOnce(&Sheet) -> R) -> Option<R> {
    SHEET.with(|s| {
        let mut s = s.borrow_mut();
        if s.is_none() {
            if let Some(img) = SHEET_RGBA.lock().unwrap().take() {
                let size = egui::vec2(img.size[0] as f32, img.size[1] as f32);
                *s = Some(Sheet { tex: ctx.load_texture("emoji-sheet", img, egui::TextureOptions::LINEAR), size });
            }
        }
        s.as_ref().map(f)
    })
}

/// Colour image of an emoji, sized by the caller.
pub fn image(ctx: &egui::Context, e: &str) -> Option<egui::Image<'static>> {
    let own = CACHE.with(|c| {
        c.borrow_mut()
            .entry(e.to_string())
            .or_insert_with(|| {
                let bytes = png(e)?;
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.to_rgba8();
                let (w, h) = img.dimensions();
                Some(ctx.load_texture(format!("emoji-{}", key(e)), egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img), egui::TextureOptions::LINEAR))
            })
            .clone()
    });
    if let Some(t) = own {
        return Some(egui::Image::new((t.id(), t.size_vec2())));
    }
    let t = table();
    let d = &t.defs[*t.by_key.get(&strip(e))?];
    with_sheet(ctx, |s| {
        let min = egui::pos2((d.x as f32 * CELL + 1.0) / s.size.x, (d.y as f32 * CELL + 1.0) / s.size.y);
        let max = egui::pos2(((d.x as f32 + 1.0) * CELL - 1.0) / s.size.x, ((d.y as f32 + 1.0) * CELL - 1.0) / s.size.y);
        egui::Image::new((s.tex.id(), egui::vec2(32.0, 32.0))).uv(egui::Rect::from_min_max(min, max))
    })
}

/// Paint an emoji into `rect`; returns false if we have no image for it.
pub fn paint(ui: &egui::Ui, rect: egui::Rect, e: &str) -> bool {
    match image(ui.ctx(), e) {
        Some(img) => {
            img.paint_at(ui, rect);
            true
        }
        None => false,
    }
}

fn known(e: &str) -> bool {
    png(e).is_some() || table().by_key.contains_key(&strip(e))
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
