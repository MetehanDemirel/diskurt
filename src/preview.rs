//! Link previews ("unfurls"). Each viewer fetches the page itself and reads its OpenGraph tags;
//! the tag priority follows Fluxer's `fluxer_unfurl` (og:* first, then twitter:*, then <title>).
//! Direct image links are downloaded and shown inline, direct video links play in the app.

use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Page,
    Image,
    Video,
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub kind: Kind,
    pub title: Option<String>,
    pub description: Option<String>,
    pub site: Option<String>,
    /// local copy of the image (direct image links, or the page's og:image)
    pub image: Option<PathBuf>,
    /// a video we can play directly
    pub video: Option<String>,
}

#[derive(Clone)]
pub enum State {
    Loading,
    Ready(Arc<Preview>),
    Failed,
}

fn cache() -> &'static Mutex<HashMap<String, State>> {
    static C: OnceLock<Mutex<HashMap<String, State>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

const VIDEO_EXT: &[&str] = &["mp4", "webm", "mov", "mkv", "m4v"];
const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];

fn ext_of(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().and_then(|f| f.rsplit_once('.')).map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

pub fn looks_like_video(url: &str) -> bool {
    VIDEO_EXT.contains(&ext_of(url).as_str())
}

/// Extract http(s) links from message text.
pub fn links(text: &str) -> Vec<String> {
    text.split_whitespace()
        .filter(|w| w.starts_with("http://") || w.starts_with("https://"))
        .map(|w| w.trim_end_matches(['.', ',', ')', '!', '?', '>', '"', '\'']).to_string())
        .filter(|w| w.len() > 10)
        .take(3)
        .collect()
}

/// Preview state for `url`, starting a background fetch the first time.
pub fn get(url: &str, ctx: &egui::Context) -> State {
    let mut c = cache().lock();
    if let Some(s) = c.get(url) {
        return s.clone();
    }
    c.insert(url.to_string(), State::Loading);
    let (u, ctx) = (url.to_string(), ctx.clone());
    std::thread::spawn(move || {
        let st = match fetch(&u) {
            Ok(p) => State::Ready(Arc::new(p)),
            Err(_) => State::Failed,
        };
        cache().lock().insert(u, st);
        ctx.request_repaint();
    });
    State::Loading
}

fn cache_file(url: &str, ext: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    crate::files::cache_dir().join(format!("link-{:016x}.{}", h.finish(), if ext.is_empty() { "bin" } else { ext }))
}

fn save_image(url: &str) -> Option<PathBuf> {
    let f = crate::net::get(url, 20 * 1024 * 1024).ok()?;
    if f.truncated || f.body.is_empty() {
        return None;
    }
    let ext = match image::guess_format(&f.body).ok()? {
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::Png => "png",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Bmp => "bmp",
        _ => "jpg",
    };
    let p = cache_file(url, ext);
    std::fs::write(&p, &f.body).ok()?;
    Some(p)
}

fn fetch(url: &str) -> anyhow::Result<Preview> {
    let ext = ext_of(url);
    let mut p = Preview { kind: Kind::Page, title: None, description: None, site: None, image: None, video: None };
    if VIDEO_EXT.contains(&ext.as_str()) {
        p.kind = Kind::Video;
        p.video = Some(url.to_string());
        p.title = url.rsplit('/').next().map(|s| s.split('?').next().unwrap_or(s).to_string());
        return Ok(p);
    }
    if IMAGE_EXT.contains(&ext.as_str()) {
        p.kind = Kind::Image;
        p.image = save_image(url);
        anyhow::ensure!(p.image.is_some(), "image download failed");
        return Ok(p);
    }
    let f = crate::net::get(url, 1024 * 1024)?;
    if f.content_type.starts_with("image/") {
        p.kind = Kind::Image;
        p.image = save_image(url);
        anyhow::ensure!(p.image.is_some(), "image download failed");
        return Ok(p);
    }
    if f.content_type.starts_with("video/") {
        p.kind = Kind::Video;
        p.video = Some(url.to_string());
        return Ok(p);
    }
    anyhow::ensure!(f.content_type.contains("html") || f.content_type.is_empty(), "not a page");
    let html = String::from_utf8_lossy(&f.body);
    let meta = MetaTags::parse(&html);
    p.title = meta.first("og:title").or_else(|| meta.first("twitter:title")).or_else(|| document_title(&html));
    p.description = meta.first("og:description").or_else(|| meta.first("description")).or_else(|| meta.first("twitter:description"));
    p.site = meta.first("og:site_name").or_else(|| meta.first("twitter:site:name")).or_else(|| meta.first("application-name")).or_else(|| host_of(&f.final_url));
    let base = f.final_url.clone();
    let image = meta.first("og:image").or_else(|| meta.first("og:image:secure_url")).or_else(|| meta.first("twitter:image")).map(|i| absolute(&base, &i));
    // a directly playable og:video (mp4/webm) plays in-app; embeds (YouTube etc.) open in the browser
    let video = meta.first("og:video:secure_url").or_else(|| meta.first("og:video:url")).or_else(|| meta.first("og:video")).map(|v| absolute(&base, &v));
    if let Some(v) = video.filter(|v| looks_like_video(v) || meta.first("og:video:type").map(|t| t.starts_with("video/mp4") || t.starts_with("video/webm")).unwrap_or(false)) {
        p.video = Some(v);
    }
    if let Some(i) = image {
        p.image = save_image(&i);
    }
    p.description = p.description.map(|d| d.chars().take(300).collect());
    anyhow::ensure!(p.title.is_some() || p.description.is_some() || p.image.is_some(), "nothing to show");
    Ok(p)
}

fn host_of(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1)?;
    let host = rest.split(['/', '?', '#']).next()?;
    Some(host.trim_start_matches("www.").to_string())
}

fn absolute(base: &str, u: &str) -> String {
    if u.starts_with("http://") || u.starts_with("https://") {
        return u.to_string();
    }
    if let Some(rest) = u.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let origin_end = base[scheme_end..].find('/').map(|i| i + scheme_end).unwrap_or(base.len());
    if u.starts_with('/') {
        format!("{}{}", &base[..origin_end], u)
    } else {
        let dir_end = base.rfind('/').filter(|i| *i >= origin_end).unwrap_or(origin_end);
        format!("{}/{}", &base[..dir_end], u)
    }
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';').filter(|e| *e < 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..end];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
            _ if ent.starts_with('#') => ent[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.trim().to_string()
}

fn document_title(html: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    let start = low.find("<title")?;
    let open_end = low[start..].find('>')? + start + 1;
    let close = low[open_end..].find("</title")? + open_end;
    let t = decode_entities(&html[open_end..close]);
    (!t.is_empty()).then_some(t)
}

/// `<meta property|name=... content=...>` pairs, in document order.
struct MetaTags(Vec<(String, String)>);

impl MetaTags {
    fn parse(html: &str) -> MetaTags {
        let mut out = Vec::new();
        let low = html.to_ascii_lowercase();
        let mut at = 0;
        // only the <head> matters; stop at <body> to keep it cheap
        let limit = low.find("<body").unwrap_or(low.len());
        while let Some(i) = low[at..limit].find("<meta") {
            let s = at + i;
            let Some(e) = low[s..].find('>').map(|e| s + e) else { break };
            let tag = &html[s..e];
            let attrs = attributes(tag);
            let key = attrs.iter().find(|a| a.0 == "property" || a.0 == "name" || a.0 == "itemprop").map(|a| a.1.to_lowercase());
            let content = attrs.iter().find(|a| a.0 == "content").map(|a| decode_entities(&a.1));
            if let (Some(k), Some(c)) = (key, content) {
                if !c.is_empty() {
                    out.push((k, c));
                }
            }
            at = e;
        }
        MetaTags(out)
    }

    fn first(&self, key: &str) -> Option<String> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }
}

fn attributes(tag: &str) -> Vec<(String, String)> {
    let b = tag.as_bytes();
    let mut i = 5; // past "<meta"
    let mut out = Vec::new();
    while i < b.len() {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        let ks = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'>' {
            i += 1;
        }
        let key = tag[ks..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < b.len() && b[i] == b'=' {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let val = if i < b.len() && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                i += 1;
                let vs = i;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                let v = &tag[vs..i.min(tag.len())];
                i += 1;
                v
            } else {
                let vs = i;
                while i < b.len() && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                &tag[vs..i]
            };
            if !key.is_empty() {
                out.push((key, val.to_string()));
            }
        } else if key.is_empty() {
            i += 1;
        }
    }
    out
}
