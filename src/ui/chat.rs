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
    if th().dark { Color32::from_rgb(0x00, 0xa8, 0xfc) } else { Color32::from_rgb(0x00, 0x67, 0xe0) }
}

/// Inline emoji are drawn as images over an invisible glyph. The glyph's own advance is
/// narrower than the image, so reserve the difference (plus a small gap) as leading space:
/// returns (leading space, image size).
fn emoji_slot(fonts: &egui::text::Fonts, e: &str, font: &FontId, big: bool) -> (f32, f32) {
    let row = fonts.row_height(font);
    let img = row * if big { 1.0 } else { 1.12 };
    let gap = if big { 6.0 } else { 4.0 };
    let adv = fonts.layout_no_wrap(e.to_string(), font.clone(), Color32::TRANSPARENT).size().x;
    ((img + gap - adv).max(0.0), img)
}

/// A single non-wrapping line with colour emoji (reply previews and similar). Clickable.
pub fn one_line(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) -> egui::Response {
    let font = FontId::proportional(size);
    let mut job = LayoutJob::default();
    let mut emojis: Vec<(usize, String, f32, f32)> = Vec::new();
    let mut ci = 0usize;
    for seg in emoji::segments(text) {
        match seg {
            emoji::Seg::Text(t) => {
                job.append(t, 0.0, TextFormat::simple(font.clone(), color));
                ci += t.chars().count();
            }
            emoji::Seg::Emoji(e) => {
                let (lead, img) = ui.fonts(|fo| emoji_slot(fo, e, &font, false));
                emojis.push((ci, e.to_string(), lead, img));
                job.append(e, lead, TextFormat::simple(font.clone(), Color32::TRANSPARENT));
                ci += e.chars().count();
            }
        }
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let resp = ui.add(egui::Label::new(galley.clone()).sense(Sense::click()));
    for (start, e, lead, img) in emojis {
        let a = galley.pos_from_ccursor(CCursor::new(start));
        let rect = Rect::from_center_size(resp.rect.min + Vec2::new((a.left() - lead).max(0.0) + (img + 4.0) / 2.0, a.center().y), Vec2::splat(img));
        emoji::paint(ui, rect, &e);
    }
    resp
}

/// Background of code blocks and inline `code` (Discord's).
pub fn code_bg() -> Color32 {
    if th().dark { Color32::from_rgb(0x2b, 0x2d, 0x31) } else { Color32::from_rgb(0xf2, 0xf3, 0xf5) }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

/// Inline markdown: **bold**, *italic* / _italic_, ~~strike~~, `code`.
fn inline_spans(line: &str) -> Vec<(String, Style)> {
    let mut out: Vec<(String, Style)> = Vec::new();
    let mut st = Style::default();
    let mut cur = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let flush = |cur: &mut String, st: Style, out: &mut Vec<(String, Style)>| {
        if !cur.is_empty() {
            out.push((std::mem::take(cur), st));
        }
    };
    // only treat a marker as formatting if it closes later on the line
    let closes = |from: usize, m: &[char]| -> bool {
        let mut j = from;
        while j + m.len() <= chars.len() {
            if chars[j..j + m.len()] == *m {
                return j > from;
            }
            j += 1;
        }
        false
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '`' && (st.code || closes(i + 1, &['`'])) {
            flush(&mut cur, st, &mut out);
            st.code = !st.code;
            i += 1;
            continue;
        }
        if !st.code {
            if c == '*' && i + 1 < chars.len() && chars[i + 1] == '*' && (st.bold || closes(i + 2, &['*', '*'])) {
                flush(&mut cur, st, &mut out);
                st.bold = !st.bold;
                i += 2;
                continue;
            }
            if c == '~' && i + 1 < chars.len() && chars[i + 1] == '~' && (st.strike || closes(i + 2, &['~', '~'])) {
                flush(&mut cur, st, &mut out);
                st.strike = !st.strike;
                i += 2;
                continue;
            }
            let word_edge = i == 0 || !chars[i - 1].is_alphanumeric();
            if (c == '*' || c == '_') && (st.italic || (word_edge && closes(i + 1, &[c]))) {
                flush(&mut cur, st, &mut out);
                st.italic = !st.italic;
                i += 1;
                continue;
            }
        }
        cur.push(c);
        i += 1;
    }
    flush(&mut cur, st, &mut out);
    out
}

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "use", "impl", "struct", "enum", "match", "if", "else", "for", "while", "loop", "return", "const", "static", "mod", "self", "Self", "true", "false", "None", "Some", "Ok", "Err", "def", "class", "import", "from", "function", "var", "async", "await", "new", "int", "void", "public", "private", "null", "this", "in", "of", "export", "default", "type", "interface",
];

/// Very small syntax colouring: strings, comments, numbers, keywords and <tags>.
pub fn highlight(code: &str, size: f32) -> LayoutJob {
    let font = FontId::monospace(size);
    let (base, kw, string, comment, num, tag) = if th().dark {
        (Color32::from_rgb(0xdc, 0xdc, 0xdc), Color32::from_rgb(0xc5, 0x86, 0xc0), Color32::from_rgb(0xa5, 0xd6, 0x7f), Color32::from_rgb(0x7a, 0x7f, 0x8a), Color32::from_rgb(0xf7, 0x8c, 0x6c), Color32::from_rgb(0x7c, 0xb7, 0xff))
    } else {
        (Color32::from_rgb(0x24, 0x29, 0x2e), Color32::from_rgb(0xa6, 0x26, 0xa4), Color32::from_rgb(0x22, 0x86, 0x3a), Color32::from_rgb(0x6a, 0x73, 0x7d), Color32::from_rgb(0xb3, 0x50, 0x00), Color32::from_rgb(0x00, 0x5c, 0xc5))
    };
    let mut job = LayoutJob::default();
    let fmt = |c: Color32| TextFormat::simple(font.clone(), c);
    for (li, line) in code.split('\n').enumerate() {
        if li > 0 {
            job.append("\n", 0.0, fmt(base));
        }
        let t = line.trim_start();
        if t.starts_with("//") || t.starts_with('#') || t.starts_with("--") || t.starts_with("<!--") {
            job.append(line, 0.0, fmt(comment));
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '"' || c == '\'' {
                let mut j = i + 1;
                while j < chars.len() && chars[j] != c {
                    j += 1;
                }
                let s: String = chars[i..(j + 1).min(chars.len())].iter().collect();
                job.append(&s, 0.0, fmt(string));
                i = j + 1;
            } else if c == '<' && i + 1 < chars.len() && (chars[i + 1].is_alphabetic() || chars[i + 1] == '/' || chars[i + 1] == '!') {
                let mut j = i + 1;
                while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '/' || chars[j] == '!' || chars[j] == '-') {
                    j += 1;
                }
                let s: String = chars[i..j].iter().collect();
                job.append(&s, 0.0, fmt(tag));
                i = j;
            } else if c.is_ascii_digit() {
                let mut j = i;
                while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '.') {
                    j += 1;
                }
                let s: String = chars[i..j].iter().collect();
                job.append(&s, 0.0, fmt(num));
                i = j;
            } else if c.is_alphabetic() || c == '_' {
                let mut j = i;
                while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let s: String = chars[i..j].iter().collect();
                job.append(&s, 0.0, fmt(if KEYWORDS.contains(&s.as_str()) { kw } else { base }));
                i = j;
            } else {
                job.append(&c.to_string(), 0.0, fmt(base));
                i += 1;
            }
        }
    }
    job
}

/// A fenced code block: dark box, monospace, coloured, selectable, scrolls when long.
pub fn code_block(ui: &mut egui::Ui, code: &str, _lang: &str) {
    egui::Frame::new().fill(code_bg()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(4.0).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width().min(760.0));
        let mut job = highlight(code.trim_end(), 14.0);
        job.wrap.max_width = ui.available_width();
        egui::ScrollArea::vertical().drag_to_scroll(false).id_salt(ui.next_auto_id()).max_height(360.0).show(ui, |ui| {
            ui.add(egui::Label::new(job).selectable(true));
        });
    });
}

/// Message body: markdown (bold, italic, strikethrough, `code`, # headers, > quotes, ``` blocks),
/// links, @mentions and colour emoji. Text is one selectable block per paragraph, so selecting
/// and copying text + emoji works.
pub fn rich_text(ui: &mut egui::Ui, text: &str, me_lower: &str, edited: bool) {
    rich_text_named(ui, None, text, me_lower, edited);
}

/// `rich_text` with the author's name in front of the first line (compact mode).
pub fn rich_text_named(ui: &mut egui::Ui, mut name: Option<(&str, Color32)>, text: &str, me_lower: &str, edited: bool) {
    let mut para: Vec<String> = Vec::new();
    let mut in_code: Option<(String, Vec<String>)> = None;
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let n = lines.len();
    for (li, line) in lines.iter().enumerate() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("```") {
            match in_code.take() {
                Some((lang, body)) => code_block(ui, &body.join("\n"), &lang),
                None => {
                    if !para.is_empty() {
                        paragraph(ui, name.take(), &para.join("\n"), me_lower, false);
                        para.clear();
                    }
                    // ```code``` on one line
                    if rest.ends_with("```") && rest.len() > 3 {
                        code_block(ui, rest.trim_end_matches("```"), "");
                    } else {
                        in_code = Some((rest.trim().to_string(), Vec::new()));
                    }
                }
            }
            continue;
        }
        match &mut in_code {
            Some((_, body)) => body.push(line.to_string()),
            None => para.push(line.to_string()),
        }
        let _ = (li, n);
    }
    if let Some((lang, body)) = in_code {
        code_block(ui, &body.join("\n"), &lang);
    }
    if !para.is_empty() || edited || name.is_some() {
        paragraph(ui, name.take(), &para.join("\n"), me_lower, edited);
    }
}

fn paragraph(ui: &mut egui::Ui, name: Option<(&str, Color32)>, text: &str, me_lower: &str, edited: bool) {
    let big = emoji::only_emoji(text);
    let body = FontId::proportional(ts::BODY);
    let efont = FontId::proportional(if big { 40.0 } else { ts::BODY });
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    let mut links: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut emojis: Vec<(usize, usize, String, f32, f32)> = Vec::new();
    let mut quotes: Vec<(usize, usize)> = Vec::new();
    let mut ci = 0usize;
    let push = |job: &mut LayoutJob, s: &str, f: TextFormat, ci: &mut usize| {
        job.append(s, 0.0, f);
        *ci += s.chars().count();
    };
    if let Some((n, col)) = name {
        push(&mut job, n, TextFormat::simple(semibold_font(ts::BODY), col), &mut ci);
        push(&mut job, "  ", TextFormat::simple(body.clone(), th().text), &mut ci);
    }
    let lines: Vec<&str> = text.lines().map(|l| l.trim_start()).collect();
    for (li, raw) in lines.iter().enumerate() {
        if li > 0 {
            push(&mut job, "\n", TextFormat::simple(body.clone(), th().text), &mut ci);
        }
        // headers and quotes
        let (line, size, quote) = if let Some(r) = raw.strip_prefix("### ") {
            (r, 17.0, false)
        } else if let Some(r) = raw.strip_prefix("## ") {
            (r, 20.0, false)
        } else if let Some(r) = raw.strip_prefix("# ") {
            (r, 24.0, false)
        } else if let Some(r) = raw.strip_prefix("> ") {
            (r, ts::BODY, true)
        } else {
            (*raw, ts::BODY, false)
        };
        let line_start = ci;
        if quote {
            push(&mut job, "    ", TextFormat::simple(body.clone(), th().text), &mut ci);
        }
        let heading = size > ts::BODY + 0.5;
        for (span, st) in inline_spans(line) {
            let mut f = TextFormat::simple(if st.code { FontId::monospace(14.0) } else if st.bold || heading { bold_font(size) } else { FontId::proportional(size) }, th().text);
            f.italics = st.italic;
            if st.strike {
                f.strikethrough = Stroke::new(1.0_f32, th().text);
            }
            if st.code {
                f.background = code_bg();
                push(&mut job, &span, f, &mut ci);
                continue;
            }
            for (wi, word) in span.split(' ').enumerate() {
                if wi > 0 {
                    push(&mut job, " ", f.clone(), &mut ci);
                }
                if word.is_empty() {
                    continue;
                }
                if word.starts_with("http://") || word.starts_with("https://") {
                    let mut lf = f.clone();
                    lf.color = link_color();
                    lf.underline = Stroke::new(1.0_f32, link_color());
                    let start = ci;
                    push(&mut job, word, lf, &mut ci);
                    links.push((start..ci, word.to_string()));
                } else if word.starts_with('@') && word.len() > 1 {
                    let me = !me_lower.is_empty() && word[1..].to_lowercase().starts_with(me_lower);
                    let mut mf = f.clone();
                    mf.color = if th().dark { Color32::from_rgb(0xc9, 0xcd, 0xfb) } else { th().accent };
                    mf.background = th().accent.gamma_multiply(if me { 0.45 } else { 0.3 });
                    push(&mut job, word, mf, &mut ci);
                } else {
                    for seg in emoji::segments(word) {
                        match seg {
                            emoji::Seg::Text(s) => push(&mut job, s, f.clone(), &mut ci),
                            emoji::Seg::Emoji(e) => {
                                let n = e.chars().count();
                                let mut ef = TextFormat::simple(if big { efont.clone() } else { FontId::proportional(size) }, Color32::TRANSPARENT);
                                ef.italics = false;
                                let (lead, img) = ui.fonts(|fo| emoji_slot(fo, e, &ef.font_id, big));
                                emojis.push((ci, n, e.to_string(), lead, img));
                                job.append(e, lead, ef);
                                ci += n;
                            }
                        }
                    }
                }
            }
        }
        if quote {
            quotes.push((line_start, ci));
        }
    }
    if edited {
        push(&mut job, " (edited)", TextFormat::simple(FontId::proportional(11.0), th().faint), &mut ci);
    }
    if ci == 0 {
        return;
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let resp = ui.add(egui::Label::new(galley.clone()).selectable(true).sense(Sense::click()));
    let origin = resp.rect.min;
    for (a, b) in quotes {
        let ra = galley.pos_from_ccursor(CCursor::new(a));
        let rb = galley.pos_from_ccursor(CCursor::new(b));
        ui.painter().rect_filled(Rect::from_min_max(origin + Vec2::new(0.0, ra.top()), origin + Vec2::new(4.0, rb.bottom())), 2.0, th().faint.gamma_multiply(0.7));
    }
    for (start, _n, e, lead, img) in &emojis {
        let a = galley.pos_from_ccursor(CCursor::new(*start));
        // the slot is [glyph x - leading space, + image + gap]; centre the image in it
        let slot_left = (a.left() - lead).max(0.0);
        let slot_w = img + if big { 6.0 } else { 4.0 };
        let rect = Rect::from_center_size(origin + Vec2::new(slot_left + slot_w / 2.0, a.center().y), Vec2::splat(*img));
        if ui.is_rect_visible(rect) {
            emoji::paint(ui, rect, e);
        }
    }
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

/// Search field with a drawn magnifier (the font's emoji looked off).
pub fn search_box(ui: &mut egui::Ui, text: &mut String, hint: &str, w: f32) -> egui::Response {
    let out = egui::Frame::new().fill(th().dock).corner_radius(6.0).inner_margin(egui::Margin { left: 26, right: 6, top: 3, bottom: 3 }).show(ui, |ui| {
        ui.add(egui::TextEdit::singleline(text).hint_text(hint).frame(false).desired_width(w - 32.0))
    });
    let r = out.response.rect;
    let c = r.left_center() + Vec2::new(13.0, -1.0);
    let st = Stroke::new(1.6_f32, th().faint);
    ui.painter().circle_stroke(c, 4.5, st);
    ui.painter().line_segment([c + Vec2::new(3.3, 3.3), c + Vec2::new(7.0, 7.0)], st);
    out.inner
}

/// Thin seek bar you can click or drag; returns a new position (0..1) when changed.
pub fn seek_bar(ui: &mut egui::Ui, r: Rect, frac: f32, id: egui::Id) -> Option<f32> {
    let resp = ui.interact(r.expand2(Vec2::new(6.0, 12.0)), id, Sense::click_and_drag());
    let hot = resp.hovered() || resp.dragged();
    let h = if hot { 8.0 } else { 6.0 };
    let bar = Rect::from_center_size(r.center(), Vec2::new(r.width(), h));
    ui.painter().rect_filled(bar, h / 2.0, Color32::from_white_alpha(70));
    let mut f = bar;
    f.set_width(bar.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, h / 2.0, th().accent);
    // the knob is always there (bigger while you hover / drag it)
    let kc = egui::pos2(f.right(), bar.center().y);
    ui.painter().circle_filled(kc, if hot { 8.0 } else { 6.0 }, Color32::WHITE);
    ui.painter().circle_stroke(kc, if hot { 8.0 } else { 6.0 }, Stroke::new(1.0_f32, Color32::from_black_alpha(60)));
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.dragged() || resp.clicked() {
        resp.interact_pointer_pos().map(|p| ((p.x - bar.left()) / bar.width()).clamp(0.0, 1.0))
    } else {
        None
    }
}

/// Player volume (linear gain 0..2) ↔ slider position (0..1). Cubic, like most players: the
/// bottom of the bar is really quiet, 0 is silent, the middle is a comfortable level.
pub fn vol_to_pos(g: f32) -> f32 {
    (g.clamp(0.0, 2.0) / 2.0).cbrt()
}

pub fn pos_to_vol(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    if p < 0.005 { 0.0 } else { 2.0 * p * p * p }
}

/// Preview of a text/code file in chat: highlighted, collapsed to a few lines, expandable.
pub fn code_file(ui: &mut egui::Ui, id: u64, name: &str, size: u64, body: &str, cut: bool) -> Option<&'static str> {
    let key = egui::Id::new(("code-open", id));
    let open = ui.ctx().data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    let mut act = None;
    egui::Frame::new().fill(if th().dark { Color32::from_rgb(0x1e, 0x1f, 0x22) } else { Color32::from_rgb(0xf6, 0xf8, 0xfa) }).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width().min(560.0));
        egui::Frame::new().inner_margin(12.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let shown: String = if open { body.to_string() } else { body.lines().take(6).collect::<Vec<_>>().join("\n") };
            let mut job = highlight(&shown, 12.5);
            job.wrap.max_width = ui.available_width();
            egui::ScrollArea::vertical().drag_to_scroll(false).id_salt(("code", id)).max_height(if open { 420.0 } else { 130.0 }).show(ui, |ui| {
                ui.add(egui::Label::new(job).selectable(true));
                if open && cut {
                    ui.label(RichText::new("… preview ends here — open the file for the rest").size(11.0).color(th().faint));
                }
            });
        });
        egui::Frame::new().fill(th().panel).inner_margin(egui::Margin::symmetric(10, 6)).corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if icon_btn(ui, if open { "\u{e073}" } else { ic::CHEVRON_DOWN }, th().muted, if open { "Collapse" } else { "Expand" }).clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(key, !open));
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(RichText::new(name).size(13.0).color(th().text));
                    ui.label(RichText::new(human(size)).size(11.0).color(th().faint));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_btn(ui, ic::DOWNLOAD, th().muted, "Save as…").clicked() {
                        act = Some("save");
                    }
                    if icon_btn(ui, ic::EXTERNAL, th().muted, "Open").clicked() {
                        act = Some("open");
                    }
                });
            });
        });
    });
    act
}

/// Put a text box's cursor after its last character (after an autocomplete / emoji insert).
pub fn cursor_to_end(ctx: &egui::Context, id: egui::Id, text: &str) {
    if let Some(mut st) = egui::TextEdit::load_state(ctx, id) {
        let end = egui::text::CCursor::new(text.chars().count());
        st.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        st.store(ctx, id);
    }
}

/// Multiline composer. Enter sends (returned as true), Shift+Enter adds a line.
/// Emoji are drawn in colour over the (invisible) font glyphs.
pub fn composer_edit(ui: &mut egui::Ui, id: egui::Id, text: &mut String, hint: &str, width: f32) -> (egui::Response, bool) {
    let focused = ui.memory(|m| m.has_focus(id));
    let send = focused && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let font = FontId::proportional(ts::BODY);
    let col = th().text;
    let mut layouter = |ui: &egui::Ui, s: &str, wrap: f32| {
        let mut job = LayoutJob::default();
        job.wrap.max_width = wrap;
        for seg in emoji::segments(s) {
            match seg {
                emoji::Seg::Text(t) => job.append(t, 0.0, TextFormat::simple(font.clone(), col)),
                emoji::Seg::Emoji(e) => {
                    let f = TextFormat::simple(font.clone(), Color32::TRANSPARENT);
                    let (lead, _) = ui.fonts(|fo| emoji_slot(fo, e, &font, false));
                    job.append(e, lead, f)
                }
            }
        }
        ui.fonts(|f| f.layout_job(job))
    };
    let out = egui::ScrollArea::vertical()
        .id_salt(id.with("scroll"))
        .max_height(180.0)
        .min_scrolled_height(22.0)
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
                let font = FontId::proportional(ts::BODY);
                let (lead, img) = ui.fonts(|fo| emoji_slot(fo, e, &font, false));
                let center = out.galley_pos + Vec2::new((a.left() - lead).max(0.0) + (img + 4.0) / 2.0, a.center().y);
                let rect = Rect::from_center_size(center, Vec2::splat(img));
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
            let stripe = th().border.to_opaque().lerp_to_gamma(th().faint, 0.4);
            let out = egui::Frame::new().fill(th().panel.to_opaque()).corner_radius(4.0).inner_margin(egui::Margin { left: 16, right: 16, top: 10, bottom: 14 }).show(ui, |ui| {
                ui.set_max_width(max_w.min(432.0));
                ui.spacing_mut().item_spacing.y = 6.0;
                if let Some(site) = &p.site {
                    ui.label(RichText::new(site).size(12.0).color(th().muted));
                }
                if let Some(t) = &p.title {
                    let r = ui.add(egui::Label::new(semibold(t, 15.0).color(link_color())).sense(Sense::click()));
                    if r.on_hover_text(url).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        crate::net::open_url(url);
                    }
                }
                if let Some(d) = &p.description {
                    ui.label(RichText::new(d).size(14.0).color(th().text));
                }
                if let Some(path) = &p.image {
                    if let media::Media::Image { frames, size, start, total_ms } = media.get(&ctx, id, path, "image") {
                        let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                        let (w, h) = (size[0] as f32, size[1] as f32);
                        let k = ((ui.available_width()).min(400.0) / w).min(240.0 / h).min(1.0);
                        ui.add_space(4.0);
                        let r = ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::new(w * k, h * k)).corner_radius(4.0).sense(Sense::click()));
                        if p.video.is_some() {
                            let c = r.rect.center();
                            ui.painter().circle_filled(c, 24.0, Color32::from_black_alpha(170));
                            ui.painter().text(c + Vec2::new(1.0, 0.0), Align2::CENTER_CENTER, ic::PLAY, icon_font(22.0), Color32::WHITE);
                        }
                        let tip = if p.video.is_some() { "Play" } else { "View image" };
                        if r.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            act = Some(match &p.video {
                                Some(v) => LinkAct::PlayVideo(v.clone()),
                                None => LinkAct::ViewImage(path.clone(), p.title.clone().unwrap_or_else(|| "image".into())),
                            });
                        }
                    }
                } else if let (Some(v), preview::Kind::Video) = (&p.video, p.kind) {
                    if ui.add(egui::Button::new(RichText::new(format!("{}  Play video", ic::PLAY)).family(FontFamily::Name("icons".into())).size(14.0).color(Color32::WHITE)).fill(th().accent)).clicked() {
                        act = Some(LinkAct::PlayVideo(v.clone()));
                    }
                }
            });
            let r = out.response.rect;
            ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(4.0, r.height())), egui::CornerRadius { nw: 4, sw: 4, ne: 0, se: 0 }, stripe);
        }
    }
    act
}
