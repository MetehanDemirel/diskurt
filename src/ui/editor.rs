//! Quick image editor (from the image viewer's Edit button): draw, blur, crop, text and emoji,
//! then copy to the clipboard or send straight back into the chat you're in.
//! Every tool edits a CPU copy of the picture; each step is undoable.

use super::*;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use egui::{Pos2, Rect};
use image::{Rgba, RgbaImage};

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Pen,
    Blur,
    Crop,
    Text,
    Emoji,
}

pub struct Editor {
    pub name: String,
    img: RgbaImage,
    undo: Vec<RgbaImage>,
    tex: Option<egui::TextureHandle>,
    dirty: bool,
    tool: Tool,
    color: Color32,
    size: f32,
    /// pen stroke being drawn (image coordinates)
    stroke: Vec<Pos2>,
    /// rectangle being dragged for blur / crop (image coordinates)
    drag_from: Option<Pos2>,
    /// text being typed and where it goes
    text: Option<(Pos2, String)>,
    emoji: String,
    zoom: f32,
}

const COLORS: [u32; 8] = [0xffffff, 0x000000, 0xed4245, 0xfee75c, 0x57f287, 0x5865f2, 0xeb459e, 0xf47b20];

impl Editor {
    pub fn open(path: &std::path::Path, name: &str) -> Option<Editor> {
        let img = image::open(path).ok()?.to_rgba8();
        // keep editing fast: very large photos are scaled to 2560 px on the long side
        let img = if img.width().max(img.height()) > 2560 {
            let k = 2560.0 / img.width().max(img.height()) as f32;
            image::imageops::resize(&img, (img.width() as f32 * k) as u32, (img.height() as f32 * k) as u32, image::imageops::FilterType::Lanczos3)
        } else {
            img
        };
        Some(Editor { name: name.to_string(), img, undo: Vec::new(), tex: None, dirty: true, tool: Tool::Pen, color: Color32::from_rgb(0xed, 0x42, 0x45), size: 6.0, stroke: Vec::new(), drag_from: None, text: None, emoji: "😂".into(), zoom: 1.0 })
    }

    fn push_undo(&mut self) {
        self.undo.push(self.img.clone());
        if self.undo.len() > 25 {
            self.undo.remove(0);
        }
        self.dirty = true;
    }

    fn rgba(&self) -> Rgba<u8> {
        Rgba([self.color.r(), self.color.g(), self.color.b(), 255])
    }

    /// Round brush dabs along the stroke.
    fn draw_stroke(&mut self, pts: &[Pos2]) {
        let c = self.rgba();
        let r = (self.size / 2.0).max(1.0);
        let dab = |img: &mut RgbaImage, x: f32, y: f32| {
            let (x0, x1) = ((x - r).floor().max(0.0) as u32, ((x + r).ceil() as u32).min(img.width().saturating_sub(1)));
            let (y0, y1) = ((y - r).floor().max(0.0) as u32, ((y + r).ceil() as u32).min(img.height().saturating_sub(1)));
            for py in y0..=y1 {
                for px in x0..=x1 {
                    let d = ((px as f32 + 0.5 - x).powi(2) + (py as f32 + 0.5 - y).powi(2)).sqrt();
                    let a = (r - d + 0.5).clamp(0.0, 1.0);
                    if a > 0.0 {
                        blend(img.get_pixel_mut(px, py), c, a);
                    }
                }
            }
        };
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let steps = ((b - a).length() / (r * 0.4).max(0.5)).ceil().max(1.0) as usize;
            for i in 0..=steps {
                let p = a + (b - a) * (i as f32 / steps as f32);
                dab(&mut self.img, p.x, p.y);
            }
        }
        if pts.len() == 1 {
            dab(&mut self.img, pts[0].x, pts[0].y);
        }
    }

    fn rect_px(&self, a: Pos2, b: Pos2) -> Option<(u32, u32, u32, u32)> {
        let (w, h) = (self.img.width() as f32, self.img.height() as f32);
        let x0 = a.x.min(b.x).clamp(0.0, w);
        let y0 = a.y.min(b.y).clamp(0.0, h);
        let x1 = a.x.max(b.x).clamp(0.0, w);
        let y1 = a.y.max(b.y).clamp(0.0, h);
        let (rw, rh) = ((x1 - x0) as u32, (y1 - y0) as u32);
        (rw >= 4 && rh >= 4).then_some((x0 as u32, y0 as u32, rw, rh))
    }

    fn blur(&mut self, a: Pos2, b: Pos2) {
        let Some((x, y, w, h)) = self.rect_px(a, b) else { return };
        self.push_undo();
        let part = image::imageops::crop_imm(&self.img, x, y, w, h).to_image();
        // strong enough that text and faces can't be read
        let sigma = (w.min(h) as f32 / 12.0).clamp(6.0, 30.0);
        let blurred = image::imageops::blur(&part, sigma);
        image::imageops::replace(&mut self.img, &blurred, x as i64, y as i64);
    }

    fn crop(&mut self, a: Pos2, b: Pos2) {
        let Some((x, y, w, h)) = self.rect_px(a, b) else { return };
        self.push_undo();
        self.img = image::imageops::crop_imm(&self.img, x, y, w, h).to_image();
    }

    /// Meme-style text: bold, white-ish fill with a dark outline so it reads on anything.
    fn draw_text(&mut self, at: Pos2, text: &str) {
        let Ok(font) = FontRef::try_from_slice(include_bytes!("../../assets/fonts/SFProDisplay-Bold.otf")) else { return };
        let px = (self.size * 6.0).clamp(14.0, 400.0);
        let scale = PxScale::from(px);
        let sf = font.as_scaled(scale);
        let fill = self.rgba();
        let outline = if self.color.r() as u32 + self.color.g() as u32 + self.color.b() as u32 > 200 { Rgba([0, 0, 0, 255]) } else { Rgba([255, 255, 255, 255]) };
        let ow = (px / 14.0).max(1.0) as i32;
        let mut offsets: Vec<(i32, i32, Rgba<u8>)> = Vec::new();
        for dy in -ow..=ow {
            for dx in -ow..=ow {
                if (dx != 0 || dy != 0) && dx * dx + dy * dy <= ow * ow + 1 {
                    offsets.push((dx, dy, outline));
                }
            }
        }
        offsets.push((0, 0, fill));
        for (line_i, line) in text.lines().enumerate() {
            for (dx, dy, col) in &offsets {
                let mut x = at.x;
                let y = at.y + sf.ascent() + line_i as f32 * sf.height() * 1.1;
                for ch in line.chars() {
                    let gid = font.glyph_id(ch);
                    let g = gid.with_scale_and_position(scale, ab_glyph::point(x + *dx as f32, y + *dy as f32));
                    x += sf.h_advance(gid);
                    if let Some(o) = font.outline_glyph(g) {
                        let bb = o.px_bounds();
                        let img = &mut self.img;
                        o.draw(|gx, gy, c| {
                            let (px_, py_) = (bb.min.x as i32 + gx as i32, bb.min.y as i32 + gy as i32);
                            if px_ >= 0 && py_ >= 0 && (px_ as u32) < img.width() && (py_ as u32) < img.height() {
                                blend(img.get_pixel_mut(px_ as u32, py_ as u32), *col, c);
                            }
                        });
                    }
                }
            }
        }
    }

    fn stamp_emoji(&mut self, at: Pos2) {
        let px = (self.size * 12.0).clamp(24.0, 512.0) as u32;
        let Some(e) = emoji::rgba(&self.emoji, px) else { return };
        self.push_undo();
        let (x, y) = (at.x as i64 - px as i64 / 2, at.y as i64 - px as i64 / 2);
        image::imageops::overlay(&mut self.img, &e, x, y);
    }

    /// PNG of the current picture in the download cache (for copy / send).
    fn export(&self) -> Option<std::path::PathBuf> {
        let stem = std::path::Path::new(&self.name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "image".into());
        let p = crate::files::cache_dir().join(format!("{stem}-edited-{}.png", rand::random::<u16>()));
        self.img.save(&p).ok()?;
        Some(p)
    }
}

fn blend(p: &mut Rgba<u8>, c: Rgba<u8>, a: f32) {
    for i in 0..3 {
        p.0[i] = (p.0[i] as f32 + (c.0[i] as f32 - p.0[i] as f32) * a) as u8;
    }
    p.0[3] = p.0[3].max((a * 255.0) as u8);
}

impl App {
    /// The editor window (full-screen overlay like the viewer).
    pub(super) fn image_editor(&mut self, ctx: &egui::Context) {
        let Some(ed) = self.editor.as_mut() else { return };
        if ed.dirty || ed.tex.is_none() {
            let (w, h) = (ed.img.width() as usize, ed.img.height() as usize);
            let ci = egui::ColorImage::from_rgba_unmultiplied([w, h], ed.img.as_raw());
            match &mut ed.tex {
                Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
                None => ed.tex = Some(ctx.load_texture("editor", ci, egui::TextureOptions::LINEAR)),
            }
            ed.dirty = false;
        }
        let screen = ctx.screen_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ed.text.is_none();
        let mut copy = false;
        let mut send = false;
        egui::Area::new(egui::Id::new("editor")).fixed_pos(screen.min).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(235));
            // picture area
            let area = Rect::from_min_max(screen.min + Vec2::new(24.0, 76.0), screen.max - Vec2::new(24.0, 24.0));
            let isz = Vec2::new(ed.img.width() as f32, ed.img.height() as f32);
            let fit = (area.width() / isz.x).min(area.height() / isz.y).min(1.0);
            let k = fit * ed.zoom;
            let r = Rect::from_center_size(area.center(), isz * k);
            let to_img = |p: Pos2| Pos2::new((p.x - r.left()) / k, (p.y - r.top()) / k);
            let to_scr = |p: Pos2| r.min + p.to_vec2() * k;
            let resp = ui.interact(area, egui::Id::new("editor-canvas"), Sense::click_and_drag());
            if let Some(t) = &ed.tex {
                ui.painter().with_clip_rect(area).image(t.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            // wheel zooms the view
            let wheel = ui.input(|i| i.raw_scroll_delta.y);
            if resp.hovered() && wheel != 0.0 {
                ed.zoom = (ed.zoom * if wheel > 0.0 { 1.12 } else { 1.0 / 1.12 }).clamp(0.2, 8.0);
            }
            let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
            match ed.tool {
                Tool::Pen => {
                    if resp.drag_started() {
                        ed.stroke.clear();
                    }
                    if let (true, Some(p)) = (resp.dragged() || resp.drag_started(), pointer) {
                        ed.stroke.push(to_img(p));
                    }
                    if ed.stroke.len() > 1 {
                        let pts: Vec<Pos2> = ed.stroke.iter().map(|p| to_scr(*p)).collect();
                        ui.painter().add(egui::Shape::line(pts, Stroke::new(ed.size * k, ed.color)));
                    }
                    if resp.drag_stopped() || (resp.clicked() && ed.stroke.is_empty()) {
                        if resp.clicked() {
                            if let Some(p) = pointer {
                                ed.stroke = vec![to_img(p)];
                            }
                        }
                        let pts = std::mem::take(&mut ed.stroke);
                        if !pts.is_empty() {
                            ed.push_undo();
                            ed.draw_stroke(&pts);
                        }
                    }
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                }
                Tool::Blur | Tool::Crop => {
                    if resp.drag_started() {
                        ed.drag_from = pointer.map(to_img);
                    }
                    if let (Some(a), Some(p)) = (ed.drag_from, pointer) {
                        let sel = Rect::from_two_pos(to_scr(a), p);
                        if ed.tool == Tool::Crop {
                            // dim what will be cut away
                            for part in [Rect::from_min_max(r.min, Pos2::new(r.right(), sel.top())), Rect::from_min_max(Pos2::new(r.left(), sel.bottom()), r.max), Rect::from_min_max(Pos2::new(r.left(), sel.top()), Pos2::new(sel.left(), sel.bottom())), Rect::from_min_max(Pos2::new(sel.right(), sel.top()), Pos2::new(r.right(), sel.bottom()))] {
                                ui.painter().rect_filled(part.intersect(r), 0.0, Color32::from_black_alpha(150));
                            }
                        } else {
                            ui.painter().rect_filled(sel, 0.0, Color32::from_white_alpha(30));
                        }
                        ui.painter().rect_stroke(sel, 0.0, Stroke::new(1.5_f32, Color32::WHITE), egui::StrokeKind::Middle);
                        if resp.drag_stopped() {
                            let b = to_img(p);
                            if ed.tool == Tool::Crop {
                                ed.crop(a, b);
                            } else {
                                ed.blur(a, b);
                            }
                            ed.drag_from = None;
                        }
                    }
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                    }
                }
                Tool::Text => {
                    if resp.clicked() && ed.text.is_none() {
                        if let Some(p) = pointer {
                            ed.text = Some((to_img(p), String::new()));
                        }
                    }
                    if resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::Text);
                    }
                }
                Tool::Emoji => {
                    if resp.clicked() {
                        if let Some(p) = pointer {
                            ed.stamp_emoji(to_img(p));
                        }
                    }
                    if let Some(p) = resp.hover_pos() {
                        let s = (ed.size * 12.0).clamp(24.0, 512.0) * k;
                        emoji::paint_tinted(ui, Rect::from_center_size(p, Vec2::splat(s)), &ed.emoji, Color32::from_white_alpha(170));
                    }
                }
            }
            // text being typed: a box on the picture, Enter draws it
            let mut commit: Option<(Pos2, String)> = None;
            if let Some((at, t)) = &mut ed.text {
                let spos = to_scr(*at);
                let px = (ed.size * 6.0).clamp(14.0, 400.0) * k;
                let mut tui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(spos, Vec2::new(600.0, px * 1.6 + 8.0))));
                let te = tui.add(egui::TextEdit::singleline(t).font(FontId::new(px.max(12.0), FontFamily::Name("bold".into()))).text_color(ed.color).frame(true).hint_text("Type, then Enter").desired_width(560.0));
                te.request_focus();
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    commit = Some((*at, t.clone()));
                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    commit = Some((*at, String::new()));
                }
            }
            if let Some((at, t)) = commit {
                ed.text = None;
                if !t.trim().is_empty() {
                    ed.push_undo();
                    ed.draw_text(at, &t);
                }
            }
            // toolbar
            let bar = Rect::from_min_max(screen.min + Vec2::new(16.0, 14.0), Pos2::new(screen.right() - 16.0, screen.top() + 62.0));
            let mut bu = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
            egui::Frame::new().fill(th().card.to_opaque()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(10.0).inner_margin(egui::Margin::symmetric(10, 6)).show(&mut bu, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (t, glyph, tip) in [(Tool::Pen, ic::PENCIL, "Draw"), (Tool::Blur, ic::EYE_OFF, "Blur an area"), (Tool::Crop, ic::SHRINK, "Crop"), (Tool::Text, ic::FILE_TEXT, "Text"), (Tool::Emoji, ic::SMILE, "Emoji")] {
                    let on = ed.tool == t;
                    let b = egui::Button::new(icon(glyph, 17.0).color(if on { Color32::WHITE } else { th().text })).fill(if on { th().accent } else { th().active }).corner_radius(6.0).min_size(Vec2::splat(34.0));
                    if ui.add(b).on_hover_text(tip).clicked() {
                        ed.tool = t;
                        ed.text = None;
                    }
                }
                ui.add_space(8.0);
                for c in COLORS {
                    let col = rgb(c);
                    let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                    ui.painter().circle_filled(cr.center(), 10.0, col);
                    if ed.color == col {
                        ui.painter().circle_stroke(cr.center(), 12.0, Stroke::new(2.0_f32, th().strong));
                    }
                    if cresp.clicked() {
                        ed.color = col;
                    }
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Size").color(th().muted));
                ui.add(egui::Slider::new(&mut ed.size, 2.0..=40.0).show_value(false));
                if ed.tool == Tool::Emoji {
                    for e in ["😂", "😭", "💀", "🔥", "❤️", "👍", "😎", "🤡", "👀", "💯"] {
                        let (er, eresp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                        if ed.emoji == e {
                            ui.painter().rect_filled(er, 6.0, th().active);
                        }
                        emoji::paint(ui, Rect::from_center_size(er.center(), Vec2::splat(22.0)), e);
                        if eresp.clicked() {
                            ed.emoji = e.to_string();
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(egui::Button::new(semibold("Cancel", 14.0)).fill(th().active).min_size(Vec2::new(0.0, 34.0))).clicked() {
                        close = true;
                    }
                    if ui.add(egui::Button::new(semibold("Send to chat", 14.0).color(Color32::WHITE)).fill(th().accent).min_size(Vec2::new(0.0, 34.0))).on_hover_text("Adds it to your message box").clicked() {
                        send = true;
                    }
                    if ui.add(egui::Button::new(RichText::new(format!("{}  Copy", ic::COPY)).family(FontFamily::Name("icons".into())).size(14.0)).fill(th().active).min_size(Vec2::new(0.0, 34.0))).on_hover_text("Copy to clipboard").clicked() {
                        copy = true;
                    }
                    let can_undo = !ed.undo.is_empty();
                    if ui.add_enabled(can_undo, egui::Button::new(RichText::new(format!("{}  Undo", ic::REPLY)).family(FontFamily::Name("icons".into())).size(14.0)).fill(th().active).min_size(Vec2::new(0.0, 34.0))).on_hover_text("Ctrl+Z").clicked() {
                        if let Some(prev) = ed.undo.pop() {
                            ed.img = prev;
                            ed.dirty = true;
                        }
                    }
                });
            });
            if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) && ed.text.is_none() {
                if let Some(prev) = ed.undo.pop() {
                    ed.img = prev;
                    ed.dirty = true;
                }
            }
        });
        if copy {
            if let Some(p) = self.editor.as_ref().and_then(|e| e.export()) {
                let ok = crate::clipboard::copy_image(&p);
                self.toast(if ok { "Copied" } else { "Couldn't copy the picture" }, "", if ok { th().accent } else { RED });
            }
        }
        if send {
            if let Some(p) = self.editor.as_ref().and_then(|e| e.export()) {
                // into the message box of wherever you are: the DM, or the channel
                if self.mode == home::Mode::Home && self.dm_open.is_some() {
                    self.dm_pending.push(p);
                } else {
                    self.pending.push(p);
                }
                self.focus_composer = true;
                self.toast("Ready to send", "Press Enter to send it (add a message if you like).", th().accent);
            }
            close = true;
        }
        if close {
            self.editor = None;
        }
    }
}
