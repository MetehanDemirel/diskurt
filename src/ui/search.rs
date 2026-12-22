//! Message search, Discord-style: `from:` / `mentions:` / `has:` / `in:` filters with
//! suggestions under the search box, and a results panel (grouped by channel, highlighted
//! matches, newest/oldest, pages) that jumps to a message when clicked.

use super::*;
use crate::proto::{Channel, Message, UserInfo};
use egui::{Align2, Rect};
use egui::text::{LayoutJob, TextFormat};

const PER_PAGE: usize = 25;

/// A parsed query.
#[derive(Default, Clone)]
pub struct Query {
    pub from: Vec<String>,
    pub mentions: Vec<String>,
    pub has: Vec<String>,
    pub in_ch: Vec<String>,
    pub terms: Vec<String>,
}

pub fn parse(q: &str) -> Query {
    let mut out = Query::default();
    let mut toks = q.split_whitespace().peekable();
    while let Some(t) = toks.next() {
        let lower = t.to_lowercase();
        // "from: name" (with a space) works too
        let (key, mut val) = match lower.split_once(':') {
            Some((k, v)) if ["from", "mentions", "has", "in"].contains(&k) => (k.to_string(), v.to_string()),
            _ => {
                out.terms.push(lower);
                continue;
            }
        };
        if val.is_empty() {
            val = toks.next().map(|v| v.to_lowercase()).unwrap_or_default();
        }
        let val = val.trim_start_matches(['@', '#']).to_string();
        if val.is_empty() {
            continue;
        }
        match key.as_str() {
            "from" => out.from.push(val),
            "mentions" => out.mentions.push(val),
            "has" => out.has.push(val),
            _ => out.in_ch.push(val),
        }
    }
    out
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.from.is_empty() && self.mentions.is_empty() && self.has.is_empty() && self.in_ch.is_empty() && self.terms.is_empty()
    }
    pub fn filters(&self) -> usize {
        self.from.len() + self.mentions.len() + self.has.len() + self.in_ch.len()
    }
    fn matches(&self, m: &Message, ch: &Channel) -> bool {
        let text = m.text.to_lowercase();
        let name = m.name.to_lowercase();
        let file = m.file.as_ref().map(|f| f.name.to_lowercase()).unwrap_or_default();
        if !self.from.iter().all(|f| name.contains(f.as_str())) {
            return false;
        }
        if !self.mentions.iter().all(|u| text.contains(&format!("@{u}"))) {
            return false;
        }
        if !self.in_ch.iter().all(|c| ch.name.to_lowercase().contains(c.as_str())) {
            return false;
        }
        for h in &self.has {
            let kind = m.file.as_ref().map(|f| crate::files::kind(&f.name)).unwrap_or("");
            let ok = match h.as_str() {
                "link" | "embed" => text.contains("http://") || text.contains("https://"),
                "file" | "attachment" => m.file.is_some(),
                "image" | "picture" => kind == "image",
                "video" => kind == "video",
                "sound" | "audio" => kind == "audio",
                _ => true,
            };
            if !ok {
                return false;
            }
        }
        self.terms.iter().all(|t| text.contains(t.as_str()) || file.contains(t.as_str()))
    }
}

/// One suggestion row under the search box: what to show and what it does to the query.
struct Sugg {
    glyph: &'static str,
    title: String,
    sub: String,
    /// replaces the word being typed (None = run the search)
    insert: Option<String>,
}

impl App {
    /// The search box in the channel header, with its suggestion popup. Enter runs the search.
    pub(super) fn search_box(&mut self, ui: &mut egui::Ui, users: &[UserInfo], channels: &[Channel], server_name: &str) {
        let ctx = ui.ctx().clone();
        let mut q = self.msg_search.clone().unwrap_or_default();
        let id = egui::Id::new("msg-search-box");
        let r = ui.allocate_ui_with_layout(Vec2::new(240.0, 28.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let out = egui::Frame::new().fill(th().dock.to_opaque()).corner_radius(4.0).inner_margin(egui::Margin { left: 8, right: 26, top: 3, bottom: 3 }).show(ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut q).id(id).hint_text(format!("Search {server_name}")).frame(false).desired_width(206.0))
            });
            let rr = out.response.rect;
            let icon_at = rr.right_center() - Vec2::new(14.0, 0.0);
            if q.is_empty() {
                ui.painter().text(icon_at, Align2::CENTER_CENTER, ic::SEARCH, icon_font(15.0), th().muted);
            } else {
                let xr = Rect::from_center_size(icon_at, Vec2::splat(18.0));
                let xresp = ui.interact(xr, id.with("x"), Sense::click());
                ui.painter().text(icon_at, Align2::CENTER_CENTER, ic::X, icon_font(14.0), if xresp.hovered() { th().strong } else { th().muted });
                if xresp.clicked() {
                    q.clear();
                    ctx.data_mut(|d| d.remove::<String>(egui::Id::new("search-run")));
                }
            }
            out.inner
        });
        let resp = r.inner;
        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
            resp.request_focus();
        }
        let focused = resp.has_focus();
        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        // suggestions
        let last = q.rsplit(' ').next().unwrap_or("").to_string();
        let lower = last.to_lowercase();
        let mut list: Vec<Sugg> = Vec::new();
        if let Some((key, val)) = lower.split_once(':') {
            match key {
                "from" | "mentions" => {
                    for u in users.iter().filter(|u| u.name.to_lowercase().contains(val)).take(8) {
                        list.push(Sugg { glyph: if key == "from" { ic::USER } else { ic::AT }, title: u.name.clone(), sub: format!("{key}: {}", u.name), insert: Some(format!("{key}:{} ", u.name.replace(' ', ""))) });
                    }
                }
                "has" => {
                    for (v, d) in [("link", "a link"), ("file", "any file"), ("image", "a picture"), ("video", "a video"), ("embed", "a link preview")] {
                        if v.starts_with(val) {
                            list.push(Sugg { glyph: ic::PAPERCLIP, title: d.into(), sub: format!("has: {v}"), insert: Some(format!("has:{v} ")) });
                        }
                    }
                }
                "in" => {
                    for c in channels.iter().filter(|c| !c.voice && c.name.to_lowercase().contains(val)).take(8) {
                        list.push(Sugg { glyph: ic::HASH, title: c.name.clone(), sub: format!("in: {}", c.name), insert: Some(format!("in:{} ", c.name)) });
                    }
                }
                _ => {}
            }
        } else if q.trim().is_empty() {
            list.push(Sugg { glyph: ic::USER, title: "From a specific user".into(), sub: "from: user".into(), insert: Some("from:".into()) });
            list.push(Sugg { glyph: ic::PAPERCLIP, title: "Includes a specific type of data".into(), sub: "has: link, file, image or video".into(), insert: Some("has:".into()) });
            list.push(Sugg { glyph: ic::AT, title: "Mentions a specific user".into(), sub: "mentions: user".into(), insert: Some("mentions:".into()) });
            list.push(Sugg { glyph: ic::HASH, title: "In a specific channel".into(), sub: "in: channel".into(), insert: Some("in:".into()) });
        } else {
            list.push(Sugg { glyph: ic::SEARCH, title: format!("Search for {}", q.trim()), sub: String::new(), insert: None });
            if !lower.is_empty() {
                for u in users.iter().filter(|u| u.name.to_lowercase().contains(&lower)).take(3) {
                    list.push(Sugg { glyph: ic::USER, title: u.name.clone(), sub: format!("from: {}", u.name), insert: Some(format!("from:{} ", u.name.replace(' ', ""))) });
                }
                for u in users.iter().filter(|u| u.name.to_lowercase().contains(&lower)).take(3) {
                    list.push(Sugg { glyph: ic::AT, title: u.name.clone(), sub: format!("mentions: {}", u.name), insert: Some(format!("mentions:{} ", u.name.replace(' ', ""))) });
                }
            }
        }
        let mut run = enter && !q.trim().is_empty();
        // the popup stays while the pointer is on it: pressing the mouse there takes focus away
        // from the box before the click completes
        let pop_key = id.with("pop-rect");
        let over_pop = ctx.data(|d| d.get_temp::<Rect>(pop_key)).zip(ctx.pointer_hover_pos()).map(|(r, p)| r.expand(4.0).contains(p)).unwrap_or(false);
        let mut pop_rect: Option<Rect> = None;
        if focused || over_pop {
            let pos = resp.rect.left_bottom() + Vec2::new(-8.0, 8.0);
            let shown = egui::Area::new(id.with("sugg")).fixed_pos(egui::pos2(pos.x.min(ctx.screen_rect().right() - 380.0), pos.y)).order(egui::Order::Foreground).show(&ctx, |ui| {
                menu_frame(ui, |ui| {
                    ui.set_width(360.0);
                    if q.trim().is_empty() {
                        ui.label(semibold("Filters", 12.5).color(th().muted));
                        ui.add_space(4.0);
                    }
                    for s in &list {
                        let (rr, rresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), if s.sub.is_empty() { 34.0 } else { 46.0 }), Sense::click());
                        if rresp.hovered() {
                            ui.painter().rect_filled(rr, 4.0, th().active.to_opaque());
                        }
                        ui.painter().text(rr.left_center() + Vec2::new(16.0, 0.0), Align2::CENTER_CENTER, s.glyph, icon_font(18.0), th().muted);
                        if s.sub.is_empty() {
                            ui.painter().text(rr.left_center() + Vec2::new(38.0, 0.0), Align2::LEFT_CENTER, &s.title, semibold_font(14.5), th().strong);
                        } else {
                            ui.painter().text(rr.left_center() + Vec2::new(38.0, -9.0), Align2::LEFT_CENTER, &s.title, semibold_font(14.5), th().strong);
                            ui.painter().text(rr.left_center() + Vec2::new(38.0, 10.0), Align2::LEFT_CENTER, &s.sub, FontId::proportional(13.0), th().muted);
                        }
                        if rresp.clicked() {
                            match &s.insert {
                                Some(ins) => {
                                    let cut = q.len() - last.len();
                                    q.truncate(cut);
                                    q.push_str(ins);
                                    ui.memory_mut(|m| m.request_focus(id));
                                    chat::cursor_to_end(ui.ctx(), id, &q);
                                }
                                None => run = true,
                            }
                        }
                    }
                    if q.trim().is_empty() {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Searches every message loaded on this server.").size(12.0).color(th().faint));
                    }
                });
            });
            pop_rect = Some(shown.response.rect);
        }
        match pop_rect {
            Some(r) => ctx.data_mut(|d| d.insert_temp(pop_key, r)),
            None => ctx.data_mut(|d| d.remove::<Rect>(pop_key)),
        }
        // results follow what you type (Enter just closes the suggestions)
        let live = q.trim().to_string();
        let current: Option<String> = ctx.data(|d| d.get_temp(egui::Id::new("search-run")));
        if !parse(&live).is_empty() {
            if current.as_deref() != Some(live.as_str()) {
                ctx.data_mut(|d| {
                    d.insert_temp(egui::Id::new("search-run"), live.clone());
                    d.insert_temp(egui::Id::new("search-page"), 0usize);
                });
            }
        } else if live.is_empty() && current.is_some() && focused {
            ctx.data_mut(|d| d.remove::<String>(egui::Id::new("search-run")));
        }
        if run {
            ctx.data_mut(|d| {
                d.insert_temp(egui::Id::new("search-run"), q.trim().to_string());
                d.insert_temp(egui::Id::new("search-page"), 0usize);
            });
            resp.surrender_focus();
        }
        self.msg_search = if q.is_empty() { None } else { Some(q) };
    }

    /// The committed search, if any.
    pub(super) fn search_active(ctx: &egui::Context) -> Option<String> {
        ctx.data(|d| d.get_temp::<String>(egui::Id::new("search-run")))
    }

    /// Results panel on the right (replaces the member list while searching).
    pub(super) fn search_panel(&mut self, ctx: &egui::Context, q: &str) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let channels = ss.channels.clone();
        let users: HashMap<u16, UserInfo> = ss.users.iter().map(|(k, v)| (*k, v.clone())).collect();
        let query = parse(q);
        let mut hits: Vec<(Message, Channel)> = Vec::new();
        for ch in channels.iter().filter(|c| !c.voice) {
            if let Some(v) = ss.messages.get(&ch.id) {
                hits.extend(v.iter().filter(|m| !query.is_empty() && query.matches(m, ch)).map(|m| (m.clone(), ch.clone())));
            }
        }
        drop(ss);
        let oldest_first: bool = ctx.data(|d| d.get_temp(egui::Id::new("search-oldest"))).unwrap_or(false);
        hits.sort_by_key(|(m, _)| m.ts);
        if !oldest_first {
            hits.reverse();
        }
        let pages = hits.len().div_ceil(PER_PAGE).max(1);
        let mut page: usize = ctx.data(|d| d.get_temp(egui::Id::new("search-page"))).unwrap_or(0).min(pages - 1);
        let mut close = false;
        let mut jump: Option<(u32, u64)> = None;
        egui::SidePanel::right("search-results").exact_width(460.0).resizable(false).frame(egui::Frame::new().fill(th().panel)).show_separator_line(false).show(ctx, |ui| {
            // header: count · sort · close
            let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::hover());
            ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
            let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(hr.shrink2(Vec2::new(16.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            hui.label(bold(format!("{} Result{}", hits.len(), if hits.len() == 1 { "" } else { "s" }), 16.0).color(th().strong));
            hui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_btn(ui, ic::X, th().muted, "Close search").clicked() {
                    close = true;
                }
                let label = if oldest_first { "Oldest" } else { "Newest" };
                if ui.add(egui::Button::new(RichText::new(format!("{}  {label}", ic::ARROW_DOWN)).family(FontFamily::Name("icons".into())).size(13.5)).fill(th().active).corner_radius(6.0)).on_hover_text("Sort").clicked() {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("search-oldest"), !oldest_first));
                }
                if query.filters() > 0 {
                    ui.label(RichText::new(format!("Filters ({})", query.filters())).size(13.0).color(th().muted));
                }
            });
            let body_h = ui.available_height() - 56.0;
            egui::ScrollArea::vertical().id_salt(("search-scroll", q, page, oldest_first)).max_height(body_h).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 8, bottom: 8 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if hits.is_empty() {
                        ui.add_space(40.0);
                        ui.vertical_centered(|ui| {
                            ui.label(icon(ic::SEARCH, 34.0).color(th().faint));
                            ui.label(RichText::new("No results. Try other words or fewer filters.").color(th().muted));
                        });
                    }
                    let mut last_ch: Option<u32> = None;
                    for (m, ch) in hits.iter().skip(page * PER_PAGE).take(PER_PAGE) {
                        if last_ch != Some(ch.id) {
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(icon(ic::HASH, 16.0).color(th().faint));
                                ui.label(bold(&ch.name, 15.0).color(th().strong));
                            });
                            ui.add_space(4.0);
                            last_ch = Some(ch.id);
                        }
                        let author = users.get(&m.from).filter(|u| m.uid.is_empty() || u.uid == m.uid);
                        let color = author.map(|u| u.color).unwrap_or(m.color);
                        let cid_color = if m.from == 0 { (media::id_of(&m.uid) % 997) as u16 } else { m.from };
                        let card = egui::Frame::new().fill(th().bg.to_opaque()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_top(|ui| {
                                let (ar, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                session_ui::draw_avatar(ui.painter(), ar.center(), 36.0, cid_color, color, &m.name, false, None, th().bg.to_opaque());
                                ui.add_space(8.0);
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.horizontal(|ui| {
                                        ui.label(semibold(&m.name, 15.0).color(user_color(cid_color, color).lerp_to_gamma(Color32::WHITE, 0.25)));
                                        ui.label(RichText::new(session_ui::full_time(m.ts, self.s.clock24)).size(11.5).color(th().faint));
                                    });
                                    let body = if m.text.is_empty() { m.file.as_ref().map(|f| f.name.clone()).unwrap_or_default() } else { m.text.chars().take(400).collect() };
                                    ui.add(egui::Label::new(highlighted(&body, &query.terms, ui.available_width())).selectable(false));
                                });
                            });
                        });
                        let resp = ui.interact(card.response.rect, egui::Id::new(("search-hit", m.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Jump to message");
                        if resp.hovered() {
                            ui.painter().rect_stroke(card.response.rect, 8.0, Stroke::new(1.0_f32, th().accent), egui::StrokeKind::Inside);
                        }
                        if resp.clicked() {
                            jump = Some((ch.id, m.id));
                        }
                        ui.add_space(6.0);
                    }
                });
            });
            // pages
            if pages > 1 {
                let (fr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 52.0), Sense::hover());
                ui.painter().line_segment([fr.left_top(), fr.right_top()], Stroke::new(1.0_f32, th().dock));
                let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(fr.shrink2(Vec2::new(12.0, 8.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                if fui.add_enabled(page > 0, egui::Button::new(RichText::new(format!("{}  Previous", ic::CHEVRON_LEFT)).family(FontFamily::Name("icons".into())).size(13.5)).frame(false)).clicked() {
                    page -= 1;
                }
                let mut shown: Vec<usize> = vec![0, page.saturating_sub(1), page, page + 1, pages - 1].into_iter().filter(|p| *p < pages).collect();
                shown.sort();
                shown.dedup();
                let mut prev_p: Option<usize> = None;
                for p in shown {
                    if prev_p.map(|x| p > x + 1).unwrap_or(false) {
                        fui.label(RichText::new("…").color(th().muted));
                    }
                    let on = p == page;
                    let b = egui::Button::new(semibold((p + 1).to_string(), 14.0).color(if on { Color32::WHITE } else { th().text })).fill(if on { th().accent } else { Color32::TRANSPARENT }).corner_radius(14.0).min_size(Vec2::splat(28.0));
                    if fui.add(b).clicked() {
                        page = p;
                    }
                    prev_p = Some(p);
                }
                if fui.add_enabled(page + 1 < pages, egui::Button::new(RichText::new(format!("Next  {}", ic::CHEVRON_RIGHT)).family(FontFamily::Name("icons".into())).size(13.5)).frame(false)).clicked() {
                    page += 1;
                }
            }
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("search-page"), page));
        if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.data_mut(|d| d.remove::<String>(egui::Id::new("search-run")));
        }
        if let Some((ch, id)) = jump {
            self.view = View::Text(ch);
            self.jump_to = Some(id);
        }
    }
}

/// Message text with the searched words highlighted (Discord's amber marker).
fn highlighted(text: &str, terms: &[String], width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    let lower = text.to_lowercase();
    let font = FontId::proportional(14.5);
    let normal = TextFormat::simple(font.clone(), th().text);
    let mut mark = TextFormat::simple(font, th().strong);
    mark.background = Color32::from_rgb(0xf0, 0xb2, 0x32).gamma_multiply(0.35);
    // byte ranges of every term hit (lowercasing can shift byte offsets for non-ASCII; only
    // mark ranges that land on the same char boundaries in both)
    let mut marks: Vec<(usize, usize)> = Vec::new();
    for t in terms.iter().filter(|t| !t.is_empty()) {
        let mut from = 0;
        while let Some(i) = lower[from..].find(t.as_str()) {
            let (a, b) = (from + i, from + i + t.len());
            if text.is_char_boundary(a) && text.is_char_boundary(b) && b <= text.len() {
                marks.push((a, b));
            }
            from = from + i + t.len().max(1);
        }
    }
    marks.sort();
    let mut at = 0;
    for (a, b) in marks {
        if a < at {
            continue;
        }
        job.append(&text[at..a], 0.0, normal.clone());
        job.append(&text[a..b], 0.0, mark.clone());
        at = b;
    }
    job.append(&text[at..], 0.0, normal);
    job
}
