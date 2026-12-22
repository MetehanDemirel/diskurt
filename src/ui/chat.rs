//! Chat building blocks shared by server channels and DMs: message text (line breaks, wrapping,
//! links, @mentions, colour emoji), the composer (colour emoji while typing, Enter to send,
//! Shift+Enter for a new line) and link preview cards.

use super::*;
use crate::preview;
use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{Align2, Rect};

/// What a click on a link preview asks for.
pub enum LinkAct {
    ViewImage(std::path::PathBuf, String),
    PlayVideo(String),
}

fn link_color() -> Color32 {
    if th().dark { Color32::from_rgb(0x60, 0xa5, 0xfa) } else { Color32::from_rgb(0x00, 0x5f, 0xcc) }
}

/// Message body as one selectable block of text: line breaks kept (leading spaces trimmed),
/// wraps to the chat width, links clickable, @mentions highlighted, emoji drawn in colour over
/// invisible glyphs so selecting and copying text + emoji works.
pub fn rich_text(ui: &mut egui::Ui, text: &str, me_lower: &str, edited: bool) {
    let big = emoji::only_emoji(text);
    let body = FontId::proportional(15.0);
    let efont = FontId::proportional(if big { 40.0 } else { 15.0 });
    let normal = TextFormat::simple(body.clone(), th().text);
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    // (char range, url) for links, (char start, char len, emoji) for emoji
    let mut links: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut emojis: Vec<(usize, usize, String)> = Vec::new();
    let mut ci = 0usize;
    let mut push = |job: &mut LayoutJob, s: &str, f: TextFormat, ci: &mut usize| {
        job.append(s, 0.0, f);
        *ci += s.chars().count();
    };
    let lines: Vec<&str> = text.trim().lines().map(|l| l.trim()).collect();
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            push(&mut job, "\n", normal.clone(), &mut ci);
        }
        for (wi, word) in line.split(' ').enumerate() {
            if wi > 0 {
                push(&mut job, " ", normal.clone(), &mut ci);
            }
            if word.is_empty() {
                continue;
            }
            if word.starts_with("http://") || word.starts_with("https://") {
                let mut f = TextFormat::simple(body.clone(), link_color());
                f.underline = Stroke::new(1.0_f32, link_color());
                let start = ci;
                push(&mut job, word, f, &mut ci);
                links.push((start..ci, word.to_string()));
            } else if word.starts_with('@') && word.len() > 1 {
                let me = !me_lower.is_empty() && word[1..].to_lowercase().starts_with(me_lower);
                let mut f = TextFormat::simple(body.clone(), if th().dark { Color32::from_rgb(0xc7, 0xd2, 0xfe) } else { th().accent });
                f.background = th().accent.gamma_multiply(if me { 0.45 } else { 0.25 });
                push(&mut job, word, f, &mut ci);
            } else {
                for seg in emoji::segments(word) {
                    match seg {
                        emoji::Seg::Text(s) => push(&mut job, s, normal.clone(), &mut ci),
                        emoji::Seg::Emoji(e) => {
                            let n = e.chars().count();
                            emojis.push((ci, n, e.to_string()));
                            push(&mut job, e, TextFormat::simple(efont.clone(), Color32::TRANSPARENT), &mut ci);
                        }
                    }
                }
            }
        }
    }
    if edited {
        push(&mut job, " (edited)", TextFormat::simple(FontId::proportional(11.0), th().faint), &mut ci);
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let resp = ui.add(egui::Label::new(galley.clone()).selectable(true).sense(Sense::click()));
    let origin = resp.rect.min;
    for (start, n, e) in &emojis {
        let a = galley.pos_from_ccursor(CCursor::new(*start));
        let b = galley.pos_from_ccursor(CCursor::new(start + n));
        let h = a.height();
        let w = if (b.top() - a.top()).abs() < 1.0 { (b.left() - a.left()).max(h * 0.8) } else { h };
        let s = (h * 1.05).min(w.max(h));
        let rect = Rect::from_center_size(origin + Vec2::new(a.left() + w / 2.0, a.center().y), Vec2::splat(s));
        if ui.is_rect_visible(rect) {
            emoji::paint(ui, rect, e);
        }
    }
    // links: pointer over a link → hand cursor, click → browser
    let link_at = |p: egui::Pos2| -> Option<String> {
        let c = galley.cursor_from_pos(p - origin).ccursor.index;
        links.iter().find(|(r, _)| r.contains(&c)).map(|(_, u)| u.clone())
    };
    if let Some(u) = resp.hover_pos().and_then(link_at) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        resp.clone().on_hover_text(format!("Open {u}"));
    }
    if resp.clicked() {
        if let Some(u) = resp.interact_pointer_pos().and_then(link_at) {
            crate::net::open_url(&u);
        }
    }
}

/// Multiline composer. Enter sends (returned as true), Shift+Enter adds a line.
/// Emoji are drawn in colour over the (invisible) font glyphs.
pub fn composer_edit(ui: &mut egui::Ui, id: egui::Id, text: &mut String, hint: &str, width: f32) -> (egui::Response, bool) {
    let focused = ui.memory(|m| m.has_focus(id));
    let send = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let font = FontId::proportional(14.5);
    let col = th().text;
    let mut layouter = |ui: &egui::Ui, s: &str, wrap: f32| {
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        for seg in emoji::segments(s) {
            match seg {
                emoji::Seg::Text(t) => job.append(t, 0.0, TextFormat::simple(font.clone(), col)),
                emoji::Seg::Emoji(e) => job.append(e, 0.0, TextFormat::simple(font.clone(), Color32::TRANSPARENT)),
            }
        }
        ui.fonts(|f| f.layout_job(job))
    };
    let out = egui::ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        .max_height(180.0)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            egui::TextEdit::multiline(text)
                .id(id)
                .hint_text(hint)
                .frame(false)
                .desired_rows(1)
                .desired_width(width)
                .margin(Vec2::new(6.0, 3.0))
                .lock_focus(true)
                .layouter(&mut layouter)
                .show(ui)
        })
        .inner;
    let mut ci = 0usize;
    for seg in emoji::segments(text) {
        match seg {
            emoji::Seg::Text(t) => ci += t.chars().count(),
            emoji::Seg::Emoji(e) => {
                let n = e.chars().count();
                let a = out.galley.pos_from_ccursor(CCursor::new(ci));
                let b = out.galley.pos_from_ccursor(CCursor::new(ci + n));
                let h = a.height();
                let w = if (b.top() - a.top()).abs() < 1.0 { (b.left() - a.left()).max(h * 0.8) } else { h };
                let s = (h * 1.05).min(w.max(h));
                let center = out.galley_pos + Vec2::new(a.left() + w / 2.0, a.center().y);
                let rect = Rect::from_center_size(center, Vec2::splat(s));
                if ui.clip_rect().intersects(rect) {
                    emoji::paint(ui, rect, e);
                }
                ci += n;
            }
        }
    }
    (out.response, send)
}

/// Card under a message for each link: page preview, inline image, or a playable video.
pub fn link_preview(ui: &mut egui::Ui, url: &str, media: &mut media::MediaStore, max_w: f32) -> Option<LinkAct> {
    let ctx = ui.ctx().clone();
    let p = match preview::get(url, &ctx) {
        preview::State::Ready(p) => p,
        _ => return None,
    };
    let mut act = None;
    let id = media::id_of(url);
    match p.kind {
        preview::Kind::Image => {
            let path = p.image.clone()?;
            if let media::Media::Image { frames, size, start, total_ms } = media.get(&ctx, id, &path, "image") {
                let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                let (w, h) = (size[0] as f32, size[1] as f32);
                let k = (max_w.min(420.0) / w).min(300.0 / h).min(1.0);
                let r = ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::new(w * k, h * k)).corner_radius(8.0).sense(Sense::click()));
                if r.on_hover_text("Click to view").on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                    act = Some(LinkAct::ViewImage(path, url.rsplit('/').next().unwrap_or("image").to_string()));
                }
            }
        }
        _ => {
            egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(12.0).show(ui, |ui| {
                ui.set_max_width(max_w.min(460.0));
                let (bar, _) = ui.allocate_exact_size(Vec2::new(3.0, 0.0), Sense::hover());
                let _ = bar;
                if let Some(site) = &p.site {
                    ui.label(RichText::new(site).size(11.5).color(th().faint));
                }
                if let Some(t) = &p.title {
                    let r = ui.add(egui::Label::new(semibold(t, 14.5).color(link_color())).sense(Sense::click()));
                    if r.on_hover_text("Open in browser").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        crate::net::open_url(url);
                    }
                }
                if let Some(d) = &p.description {
                    ui.label(RichText::new(d).size(12.5).color(th().muted));
                }
                if let Some(path) = &p.image {
                    if let media::Media::Image { frames, size, start, total_ms } = media.get(&ctx, id, path, "image") {
                        let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                        let (w, h) = (size[0] as f32, size[1] as f32);
                        let k = ((ui.available_width()).min(420.0) / w).min(240.0 / h).min(1.0);
                        let r = ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::new(w * k, h * k)).corner_radius(6.0).sense(Sense::click()));
                        if p.video.is_some() {
                            let c = r.rect.center();
                            ui.painter().circle_filled(c, 24.0, Color32::from_black_alpha(170));
                            ui.painter().text(c + Vec2::new(2.0, 0.0), Align2::CENTER_CENTER, "▶", FontId::proportional(22.0), Color32::WHITE);
                        }
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            act = Some(match &p.video {
                                Some(v) => LinkAct::PlayVideo(v.clone()),
                                None => LinkAct::ViewImage(path.clone(), p.title.clone().unwrap_or_else(|| "image".into())),
                            });
                        }
                    }
                } else if let (Some(v), preview::Kind::Video) = (&p.video, p.kind) {
                    if ui.add(egui::Button::new(semibold("▶  Play video", 13.5).color(Color32::WHITE)).fill(th().accent)).clicked() {
                        act = Some(LinkAct::PlayVideo(v.clone()));
                    }
                }
                ui.horizontal(|ui| {
                    if p.video.is_some() && p.image.is_some() && ui.small_button("▶ Play here").clicked() {
                        act = p.video.clone().map(LinkAct::PlayVideo);
                    }
                    if ui.small_button("Open in browser").clicked() {
                        crate::net::open_url(url);
                    }
                });
            });
        }
    }
    act
}
