//! Online GIF search through KLIPY (Tenor-compatible v2 API), the provider Fluxer's `fluxer_gifs` uses.
//! Needs a free API key from klipy.com (Settings → Chat). Previews are small GIFs we decode in-app;
//! sending posts the full GIF's link, which every client then previews inline.

use parking_lot::Mutex;
use std::sync::Arc;

const BASE: &str = "https://api.klipy.com/v2";

#[derive(Clone)]
pub struct Gif {
    /// small animated preview
    pub preview: String,
    /// what we send
    pub url: String,
    pub w: f32,
    pub h: f32,
}

#[derive(Default)]
pub struct Search {
    pub query: String,
    pub results: Vec<Gif>,
    pub loading: bool,
    pub error: Option<String>,
}

fn pick(formats: &serde_json::Value, keys: &[&str]) -> Option<(String, f32, f32)> {
    for k in keys {
        let f = &formats[*k];
        if let Some(u) = f["url"].as_str().filter(|u| !u.is_empty()) {
            let dims = &f["dims"];
            let (w, h) = (dims[0].as_f64().unwrap_or(200.0) as f32, dims[1].as_f64().unwrap_or(150.0) as f32);
            return Some((u.to_string(), w.max(1.0), h.max(1.0)));
        }
    }
    None
}

fn parse(v: &serde_json::Value) -> Vec<Gif> {
    let mut out = Vec::new();
    for r in v["results"].as_array().into_iter().flatten() {
        let mf = &r["media_formats"];
        let Some((preview, w, h)) = pick(mf, &["tinygif", "nanogif", "gif", "mediumgif"]) else { continue };
        let Some((url, _, _)) = pick(mf, &["gif", "mediumgif", "tinygif"]) else { continue };
        out.push(Gif { preview, url, w, h });
    }
    out
}

/// Run a search (empty query = trending) on a background thread.
pub fn run(key: &str, query: &str, into: Arc<Mutex<Search>>, ctx: egui::Context) {
    {
        let mut s = into.lock();
        s.query = query.to_string();
        s.loading = true;
        s.error = None;
    }
    let (key, q) = (key.to_string(), query.trim().to_string());
    std::thread::spawn(move || {
        let common = format!("key={}&client_key=diskurt&contentfilter=low&limit=40&media_filter=tinygif,nanogif,gif,mediumgif", crate::net::urlencode(&key));
        let url = if q.is_empty() { format!("{BASE}/featured?{common}") } else { format!("{BASE}/search?{common}&q={}", crate::net::urlencode(&q)) };
        let r = crate::net::get_json(&url);
        let mut s = into.lock();
        if s.query.trim() != q {
            return; // a newer search replaced this one
        }
        s.loading = false;
        match r {
            Ok(v) => {
                s.results = parse(&v);
                if s.results.is_empty() {
                    s.error = Some(v["error"]["message"].as_str().or(v["message"].as_str()).map(|m| m.to_string()).unwrap_or_else(|| "No GIFs found".into()));
                }
            }
            Err(e) => {
                s.results.clear();
                s.error = Some(if e.to_string().contains("401") || e.to_string().contains("403") { "KLIPY rejected the API key — check it in Settings → Chat".into() } else { format!("GIF search failed: {e}") });
            }
        }
        ctx.request_repaint();
    });
}
