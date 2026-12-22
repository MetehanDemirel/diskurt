//! Full-window viewers and extra windows: image viewer (zoom/pan), video player, popped-out
//! streams, and the always-on-top remote-control notice on the streamer's PC.

use super::*;
use egui::{Align2, Rect};

/// Smooth when scaled down (mipmaps) and up.
pub fn video_tex_opts() -> egui::TextureOptions {
    egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR }
}

fn paint_video(p: &egui::Painter, r: Rect, t: egui::TextureId) {
    p.add(egui::epaint::RectShape::filled(r, 6.0, Color32::WHITE).with_texture(t, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))));
}

pub struct PlayerView {
    pub title: String,
    /// local file, or the URL it came from
    pub source: String,
    pub player: Option<crate::player::Player>,
    pub download: Option<crate::player::Download>,
    pub error: Option<String>,
    pub tex: Option<egui::TextureHandle>,
    pub seq: u64,
    pub scrub: Option<f64>,
    /// playing inside this attachment's message instead of the big player
    pub inline: Option<u64>,
}

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

impl App {
    pub(super) fn play_file(&mut self, ctx: &egui::Context, path: std::path::PathBuf, title: String) {
        let ff = video::ffmpeg_path(&self.s);
        let (player, error) = match crate::player::Player::open(ff, path.clone(), ctx.clone()) {
            Ok(p) => (Some(p), None),
            Err(e) => (None, Some(e.to_string())),
        };
        self.player = Some(PlayerView { title, source: path.to_string_lossy().to_string(), player, download: None, error, tex: None, seq: 0, scrub: None, inline: None });
    }

    /// Play a video inside its message.
    pub(super) fn play_inline(&mut self, ctx: &egui::Context, path: std::path::PathBuf, title: String, id: u64) {
        self.play_file(ctx, path, title);
        if let Some(p) = &mut self.player {
            p.inline = Some(id);
        }
    }

    /// The player drawn inside a message, Discord style: controls appear over the video on hover
    /// (play, seek, time, volume with a pop-up slider, bigger player, close) plus save in the corner.
    pub(super) fn inline_player(&mut self, ui: &mut egui::Ui, w: f32) {
        let ctx = ui.ctx().clone();
        let mut expand = false;
        let mut close = false;
        let Some(pv) = self.player.as_mut() else { return };
        let Some(p) = pv.player.as_mut() else {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w, w * 9.0 / 16.0), Sense::hover());
            ui.painter().rect_filled(r, 8.0, Color32::BLACK);
            ui.painter().text(r.center(), Align2::CENTER_CENTER, pv.error.clone().unwrap_or_else(|| "Loading…".into()), FontId::proportional(13.0), Color32::GRAY);
            return;
        };
        let vid = Vec2::new(p.info.w as f32, p.info.h as f32);
        let k = (w / vid.x).min(400.0 / vid.y);
        let (r, resp) = ui.allocate_exact_size(vid * k, Sense::click());
        ui.painter().rect_filled(r, 8.0, Color32::BLACK);
        if let Some(t) = &pv.tex {
            paint_video(ui.painter(), r, t.id());
        }
        let vol_key = egui::Id::new("inline-vol-open");
        let vol_open = ctx.data(|d| d.get_temp::<bool>(vol_key).unwrap_or(false));
        let paused = p.is_paused() || p.ended.load(Ordering::SeqCst);
        let show = resp.hovered() || paused || vol_open || ui.rect_contains_pointer(r);
        if show {
            // bottom bar; on narrow (portrait / short) videos the seek bar gets its own full-width row
            let narrow = r.width() - 214.0 < 160.0;
            let bar = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - if narrow { 58.0 } else { 40.0 }), r.max);
            ui.painter().rect_filled(bar, egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }, Color32::from_black_alpha(170));
            let btn = |ui: &mut egui::Ui, at: egui::Pos2, glyph: &str, tip: &str, id: &str| -> egui::Response {
                let br = Rect::from_center_size(at, Vec2::splat(26.0));
                let resp = ui.interact(br, egui::Id::new(("ip", id)), Sense::click());
                ui.painter().text(br.center(), Align2::CENTER_CENTER, glyph, FontId::new(16.0, FontFamily::Name("icons".into())), if resp.hovered() { Color32::WHITE } else { Color32::from_white_alpha(210) });
                resp.on_hover_text(tip)
            };
            let cy = if narrow { bar.bottom() - 20.0 } else { bar.center().y };
            if btn(ui, egui::pos2(bar.left() + 20.0, cy), if paused { ic::PLAY } else { ic::PAUSE }, "Play / pause", "pp").clicked() {
                p.set_paused(!paused);
            }
            let dur = p.info.duration.max(0.1);
            let pos = pv.scrub.unwrap_or_else(|| p.position());
            let time = format!("{} / {}", fmt_time(pos), fmt_time(dur));
            ui.painter().text(egui::pos2(bar.left() + 40.0, cy), Align2::LEFT_CENTER, &time, FontId::proportional(12.0), Color32::WHITE);
            let seek = if narrow {
                Rect::from_min_max(egui::pos2(bar.left() + 14.0, bar.top() + 12.0), egui::pos2(bar.right() - 14.0, bar.top() + 16.0))
            } else {
                Rect::from_min_max(egui::pos2(bar.left() + 130.0, cy - 2.0), egui::pos2(bar.right() - 84.0, cy + 2.0))
            };
            if let Some(f) = chat::seek_bar(ui, seek, (pos / dur) as f32, egui::Id::new("inline-seek")) {
                p.seek(f as f64 * dur);
            }
            let vr = btn(ui, egui::pos2(bar.right() - 60.0, cy), if f32::from_bits(p.volume.load(Ordering::Relaxed)) <= 0.001 { ic::VOLUME_X } else { ic::VOLUME }, "Volume", "vol");
            if vr.clicked() {
                ctx.data_mut(|d| d.insert_temp(vol_key, !vol_open));
            }
            if btn(ui, egui::pos2(bar.right() - 22.0, cy), ic::EXPAND, "Bigger player", "big").clicked() {
                expand = true;
            }
            if vol_open {
                // vertical volume slider above the speaker icon
                let vr2 = Rect::from_center_size(egui::pos2(bar.right() - 60.0, bar.top() - 68.0), Vec2::new(36.0, 120.0));
                ui.painter().rect_filled(vr2, 8.0, Color32::from_black_alpha(200));
                let track = Rect::from_center_size(vr2.center(), Vec2::new(8.0, 96.0));
                ui.painter().rect_filled(track, 2.0, Color32::from_white_alpha(70));
                let vol = chat::vol_to_pos(f32::from_bits(p.volume.load(Ordering::Relaxed)));
                let fill = Rect::from_min_max(egui::pos2(track.left(), track.bottom() - track.height() * vol), track.max);
                ui.painter().rect_filled(fill, 2.0, th().accent);
                let resp = ui.interact(vr2, egui::Id::new("inline-vol"), Sense::click_and_drag());
                let hot = resp.hovered() || resp.dragged();
                let kc = egui::pos2(track.center().x, fill.top());
                ui.painter().circle_filled(kc, if hot { 8.0 } else { 7.0 }, Color32::WHITE);
                if let Some(pp) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
                    let v = chat::pos_to_vol((track.bottom() - pp.y) / track.height());
                    p.volume.store(v.to_bits(), Ordering::Relaxed);
                }
                // wheel over the slider nudges it
                let wheel = ui.input(|i| i.raw_scroll_delta.y);
                if resp.hovered() && wheel != 0.0 {
                    let v = chat::pos_to_vol(vol + wheel.signum() * 0.04);
                    p.volume.store(v.to_bits(), Ordering::Relaxed);
                }
                if hot {
                    egui::show_tooltip_at(ui.ctx(), ui.layer_id(), egui::Id::new("vol-tip"), vr2.left_top() - Vec2::new(0.0, 26.0), |ui| {
                        ui.label(format!("{:.0}%", vol * 100.0));
                    });
                }
                if ui.input(|i| i.pointer.any_pressed()) && !ui.ctx().pointer_interact_pos().map(|q| vr2.contains(q) || Rect::from_center_size(egui::pos2(bar.right() - 60.0, cy), Vec2::splat(26.0)).contains(q)).unwrap_or(false) {
                    ctx.data_mut(|d| d.insert_temp(vol_key, false));
                }
            }
            // top-right: close
            if btn(ui, r.right_top() + Vec2::new(-18.0, 18.0), ic::X, "Close", "x").clicked() {
                close = true;
            }
        }
        if resp.clicked() && !ui.ctx().pointer_interact_pos().map(|q| q.y > r.bottom() - 40.0).unwrap_or(false) {
            p.set_paused(!paused);
        }
        if resp.double_clicked() {
            expand = true;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        if expand {
            pv.inline = None;
        }
        if close {
            self.player = None;
        }
    }

    pub(super) fn play_url(&mut self, ctx: &egui::Context, url: String) {
        let title = url.rsplit('/').next().unwrap_or("video").split('?').next().unwrap_or("video").to_string();
        let dl = crate::player::fetch(&url, ctx.clone());
        self.player = Some(PlayerView { title, source: url, player: None, download: Some(dl), error: None, tex: None, seq: 0, scrub: None, inline: None });
    }

    /// Full-window image viewer: scroll to zoom (around the cursor), drag to pan,
    /// double-click or 0 to fit, 1 for 100%.
    pub(super) fn image_viewer(&mut self, ctx: &egui::Context) {
        let Some((id, path, name)) = self.viewer.clone() else { return };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("viewer")).fixed_pos(screen.min).order(egui::Order::Foreground).show(ctx, |ui| {
            let bg = ui.interact(screen, egui::Id::new("viewer-bg"), Sense::click_and_drag());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(232));
            let mut info = String::new();
            if let media::Media::Image { frames, size, start, total_ms } = self.media.get(ctx, id, &path, "image") {
                let tex = media::frame_of(frames, *start, *total_ms, ctx);
                let s = Vec2::new(size[0] as f32, size[1] as f32);
                let fit = ((screen.width() - 80.0) / s.x).min((screen.height() - 140.0) / s.y).min(1.0);
                let (mut zoom, mut pan) = self.viewer_zoom.unwrap_or((fit, Vec2::ZERO));
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                // wheel / pinch zoom around the cursor
                let (scroll, pinch) = ctx.input(|i| (i.raw_scroll_delta.y, i.zoom_delta()));
                let factor = (scroll / 400.0).exp() * pinch;
                if (factor - 1.0).abs() > 1e-4 {
                    let new = (zoom * factor).clamp(fit.min(0.05), 20.0);
                    if let Some(p) = pointer {
                        let rel = p - screen.center() - pan;
                        pan += rel - rel * (new / zoom);
                    }
                    zoom = new;
                }
                if bg.dragged() {
                    pan += bg.drag_delta();
                }
                let keys = ctx.input(|i| (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals), i.key_pressed(egui::Key::Minus), i.key_pressed(egui::Key::Num0), i.key_pressed(egui::Key::Num1)));
                if keys.0 {
                    zoom = (zoom * 1.25).min(20.0);
                }
                if keys.1 {
                    zoom = (zoom / 1.25).max(fit.min(0.05));
                }
                if keys.2 || bg.double_clicked() {
                    if keys.2 || (zoom - fit).abs() > 0.01 {
                        zoom = fit;
                        pan = Vec2::ZERO;
                    } else if let Some(p) = pointer {
                        let rel = p - screen.center();
                        pan = rel - rel * (1.0 / zoom);
                        zoom = 1.0;
                    }
                }
                if keys.3 {
                    zoom = 1.0;
                    pan = Vec2::ZERO;
                }
                let r = Rect::from_center_size(screen.center() + pan, s * zoom);
                ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                // the hand only while you're actually dragging the picture around
                if bg.dragged() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                // a plain click outside the picture closes
                if bg.clicked() && pointer.map(|p| !r.contains(p)).unwrap_or(false) {
                    close = true;
                }
                info = format!("{name}  ·  {}×{}  ·  {:.0}%", size[0], size[1], zoom * 100.0);
                self.viewer_zoom = Some((zoom, pan));
            }
            // toolbar
            let bar = Rect::from_center_size(egui::pos2(screen.center().x, screen.bottom() - 36.0), Vec2::new(560.0, 40.0));
            let mut bu = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
            egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(10, 4)).show(&mut bu, |ui| {
                ui.label(RichText::new(&info).size(12.5).color(Color32::from_white_alpha(210)));
                ui.separator();
                if ui.small_button("−").on_hover_text("Zoom out (−)").clicked() {
                    if let Some(z) = &mut self.viewer_zoom {
                        z.0 /= 1.25;
                    }
                }
                if ui.small_button("+").on_hover_text("Zoom in (+, or scroll)").clicked() {
                    if let Some(z) = &mut self.viewer_zoom {
                        z.0 *= 1.25;
                    }
                }
                if ui.small_button("Fit").on_hover_text("Fit to window (0 / double-click)").clicked() {
                    self.viewer_zoom = None;
                }
                if ui.small_button("100%").on_hover_text("Actual size (1)").clicked() {
                    self.viewer_zoom = Some((1.0, Vec2::ZERO));
                }
                if ui.add(egui::Button::new(semibold("Edit", 13.0).color(Color32::WHITE)).fill(th().accent)).on_hover_text("Draw, blur, crop, add text or emoji — then copy or send it").clicked() {
                    self.editor = super::editor::Editor::open(&path, &name);
                    close = true;
                }
                if ui.small_button("Save as…").clicked() {
                    if let Some(dst) = rfd::FileDialog::new().set_file_name(&name).save_file() {
                        let _ = std::fs::copy(&path, dst);
                    }
                }
                if ui.small_button("Open").clicked() {
                    media::open_with_default(&path);
                }
                if ui.small_button("Close").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.viewer = None;
            self.viewer_zoom = None;
        }
    }

    /// Video player overlay.
    pub(super) fn video_player(&mut self, ctx: &egui::Context) {
        let Some(pv) = self.player.as_mut() else { return };
        // finish downloading a link first
        let finished = pv.download.as_ref().and_then(|dl| dl.result.lock().take());
        {
            if let Some(r) = finished {
                match r {
                    Ok(path) => match crate::player::Player::open(video::ffmpeg_path(&self.s), path, ctx.clone()) {
                        Ok(p) => pv.player = Some(p),
                        Err(e) => pv.error = Some(e.to_string()),
                    },
                    Err(e) => pv.error = Some(e),
                }
                pv.download = None;
            }
        }
        if let Some(p) = pv.player.as_ref() {
            let f = p.frame.lock();
            if f.seq != pv.seq && f.rgba.len() == (f.w * f.h * 4) as usize {
                let img = egui::ColorImage::from_rgba_unmultiplied([f.w as usize, f.h as usize], &f.rgba);
                match &mut pv.tex {
                    Some(t) => t.set(img, video_tex_opts()),
                    None => pv.tex = Some(ctx.load_texture("player", img, video_tex_opts())),
                }
                pv.seq = f.seq;
            }
        }
        if pv.inline.is_some() {
            return;
        }
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let screen = ctx.screen_rect();
        let fullscreen = super::is_fullscreen();
        egui::Area::new(egui::Id::new("player")).fixed_pos(screen.min).order(egui::Order::Foreground).show(ctx, |ui| {
            let bg = ui.interact(screen, egui::Id::new("player-bg"), Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(if fullscreen { 255 } else { 200 }));
            // a comfortable size in the middle of the window, not edge to edge
            let area = if fullscreen { Rect::from_min_max(screen.min, screen.max - Vec2::new(0.0, 64.0)) } else { Rect::from_center_size(screen.center() - Vec2::new(0.0, 20.0), Vec2::new(screen.width() * 0.72, screen.height() * 0.70)) };
            ui.painter().text(egui::pos2(screen.left() + 24.0, screen.top() + 28.0), Align2::LEFT_CENTER, &pv.title, FontId::new(14.0, FontFamily::Name("semibold".into())), Color32::WHITE);
            if let Some(e) = &pv.error {
                ui.painter().text(area.center(), Align2::CENTER_CENTER, format!("Can't play this video: {e}"), FontId::proportional(15.0), Color32::from_rgb(0xfc, 0xa5, 0xa5));
            } else if let Some(dl) = &pv.download {
                let (d, t) = (dl.done.load(Ordering::Relaxed), dl.total.load(Ordering::Relaxed));
                let txt = if t > 0 { format!("Loading video… {} / {}", human(d), human(t)) } else { format!("Loading video… {}", human(d)) };
                ui.painter().text(area.center(), Align2::CENTER_CENTER, txt, FontId::proportional(15.0), Color32::from_white_alpha(200));
            }
            let Some(p) = pv.player.as_mut() else {
                if bg.clicked() {
                    close = true;
                }
                return;
            };
            let vid = Vec2::new(p.info.w as f32, p.info.h as f32);
            let k = (area.width() / vid.x).min(area.height() / vid.y);
            let vr = Rect::from_center_size(area.center(), vid * k);
            match &pv.tex {
                Some(t) => {
                    paint_video(ui.painter(), vr, t.id());
                }
                None => {
                    ui.painter().text(vr.center(), Align2::CENTER_CENTER, "…", FontId::proportional(28.0), Color32::WHITE);
                }
            }
            let vresp = ui.interact(vr, egui::Id::new("player-video"), Sense::click());
            let (space, left, right, fkey) = ctx.input(|i| (i.key_pressed(egui::Key::Space), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::F)));
            if vresp.clicked() || space {
                let pz = p.is_paused();
                p.set_paused(!pz);
            }
            if vresp.double_clicked() || fkey {
                super::win_fullscreen(!fullscreen);
            }
            if left {
                let t = p.position() - 5.0;
                p.seek(t);
            }
            if right {
                let t = p.position() + 5.0;
                p.seek(t);
            }
            if bg.clicked() && !vresp.hovered() {
                close = true;
            }
            // controls
            let bar = if fullscreen { Rect::from_min_max(egui::pos2(screen.left() + 20.0, screen.bottom() - 58.0), egui::pos2(screen.right() - 20.0, screen.bottom() - 14.0)) } else { Rect::from_min_max(egui::pos2(vr.left(), vr.bottom() + 10.0), egui::pos2(vr.right(), vr.bottom() + 54.0)) };
            let mut bu = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
            egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(10, 4)).show(&mut bu, |ui| {
                ui.set_width(bar.width() - 20.0);
                let paused = p.is_paused() || p.ended.load(Ordering::SeqCst);
                if ui.add(egui::Button::new(RichText::new(if paused { "▶" } else { "⏸" }).size(16.0).color(Color32::WHITE)).frame(false)).on_hover_text("Play / pause (Space)").clicked() {
                    p.set_paused(!paused);
                }
                let dur = p.info.duration.max(0.1);
                let mut t = pv.scrub.unwrap_or_else(|| p.position());
                ui.label(RichText::new(format!("{} / {}", fmt_time(t), fmt_time(dur))).monospace().size(12.0).color(Color32::WHITE));
                let vol_w = 150.0;
                let rest = ui.available_width() - vol_w - 160.0;
                ui.spacing_mut().slider_width = rest.max(80.0);
                let r = ui.add(egui::Slider::new(&mut t, 0.0..=dur).show_value(false));
                if r.dragged() {
                    pv.scrub = Some(t);
                }
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    p.seek(t);
                    pv.scrub = None;
                }
                ui.spacing_mut().slider_width = 140.0;
                ui.spacing_mut().interact_size.y = 26.0;
                let vol = f32::from_bits(p.volume.load(Ordering::Relaxed));
                ui.label(icon(if vol <= 0.001 { ic::VOLUME_X } else { ic::VOLUME }, 15.0).color(Color32::WHITE));
                // the slider moves along the same perceptual curve as the inline player
                let mut pos = chat::vol_to_pos(vol);
                if ui.add(egui::Slider::new(&mut pos, 0.0..=1.0).show_value(false)).on_hover_text(format!("{:.0}%", pos * 100.0)).changed() {
                    p.volume.store(chat::pos_to_vol(pos).to_bits(), Ordering::Relaxed);
                }
                if ui.add(egui::Button::new(icon(if fullscreen { ic::MINIMIZE } else { ic::MAXIMIZE }, 15.0).color(Color32::WHITE)).frame(false)).on_hover_text("Fullscreen (F)").clicked() {
                    super::win_fullscreen(!fullscreen);
                }
                if ui.small_button("Open externally").clicked() {
                    if pv.source.starts_with("http") {
                        crate::net::open_url(&pv.source);
                    } else {
                        media::open_with_default(&std::path::PathBuf::from(&pv.source));
                    }
                }
                if ui.small_button("Close").clicked() {
                    close = true;
                }
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        });
        if close {
            if fullscreen && !self.fullscreen {
                super::win_fullscreen(false);
            }
            self.player = None;
        }
    }

    /// Streams popped out into their own borderless always-on-top windows: drag to move,
    /// corner to resize, double-click for fullscreen, × (on hover) to put it back.
    pub(super) fn popouts(&mut self, ctx: &egui::Context) {
        let ids: Vec<u16> = self.popped.iter().copied().collect();
        for id in ids {
            let Some(c) = &self.client else {
                self.popped.clear();
                return;
            };
            if !c.is_watching(id) {
                self.popped.remove(&id);
                continue;
            }
            let name = c.session.lock().users.get(&(id & !crate::proto::CAM_BIT)).map(|u| u.name.clone()).unwrap_or_default();
            let tex = self.textures.get(&id).map(|t| t.0.clone());
            let mut back = false;
            let vid = egui::ViewportId::from_hash_of(("popout", id));
            ctx.show_viewport_immediate(
                vid,
                egui::ViewportBuilder::default()
                    .with_title(format!("{name} — diskurt"))
                    .with_decorations(false)
                    .with_always_on_top()
                    .with_inner_size([640.0, 360.0])
                    .with_min_inner_size([240.0, 135.0])
                    .with_icon(std::sync::Arc::new(egui::IconData { rgba: crate::icon::icon_rgba(64), width: 64, height: 64 })),
                |ctx, _| {
                    let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
                    egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ctx, |ui| {
                        let r = ui.max_rect();
                        let resp = ui.interact(r, egui::Id::new(("pop-area", id)), Sense::click_and_drag());
                        match &tex {
                            Some(t) => {
                                let ts = t.size_vec2();
                                let k = (r.width() / ts.x).min(r.height() / ts.y);
                                ui.painter().image(t.id(), Rect::from_center_size(r.center(), ts * k), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                            }
                            None => {
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, "Connecting…", FontId::proportional(14.0), Color32::GRAY);
                            }
                        }
                        if resp.drag_started() && !fs {
                            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                        }
                        if resp.double_clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
                        }
                        if fs && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                        }
                        if ui.rect_contains_pointer(r) && !fs {
                            // close
                            let x = Rect::from_center_size(r.right_top() + Vec2::new(-16.0, 16.0), Vec2::splat(24.0));
                            let xr = ui.interact(x, egui::Id::new(("pop-x", id)), Sense::click());
                            ui.painter().circle_filled(x.center(), 12.0, if xr.hovered() { RED } else { Color32::from_black_alpha(170) });
                            ui.painter().text(x.center(), Align2::CENTER_CENTER, ic::X, FontId::new(13.0, FontFamily::Name("icons".into())), Color32::WHITE);
                            if xr.on_hover_text("Put it back").clicked() {
                                back = true;
                            }
                            // resize from the bottom-right corner
                            let rh = Rect::from_min_size(r.right_bottom() - Vec2::splat(18.0), Vec2::splat(18.0));
                            let rr = ui.interact(rh, egui::Id::new(("pop-rs", id)), Sense::drag());
                            ui.painter().line_segment([rh.right_top() + Vec2::new(-3.0, 4.0), rh.left_bottom() + Vec2::new(4.0, -3.0)], Stroke::new(1.5_f32, Color32::from_white_alpha(180)));
                            ui.painter().line_segment([rh.right_top() + Vec2::new(-3.0, 10.0), rh.left_bottom() + Vec2::new(10.0, -3.0)], Stroke::new(1.5_f32, Color32::from_white_alpha(180)));
                            if rr.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                            }
                            if rr.drag_started() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(egui::ResizeDirection::SouthEast));
                            }
                        }
                    });
                    if ctx.input(|i| i.viewport().close_requested()) {
                        back = true;
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(33));
                },
            );
            if back {
                self.popped.remove(&id);
            }
        }
    }

    /// On the streamer's PC: consent prompt for remote-control requests, and while someone is in
    /// control, a small always-on-top notice (collapsible) with how to stop it.
    pub(super) fn remote_overlay(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.client else { return };
        if c.control_stop.swap(false, Ordering::SeqCst) {
            let me = c.my_id();
            c.stop_control(me);
        }
        let (requests, controller, names) = {
            let ss = c.session.lock();
            let names: HashMap<u16, String> = ss.users.iter().map(|(k, v)| (*k, v.name.clone())).collect();
            (ss.control_requests.clone(), ss.controllers.get(&ss.my_id).copied(), names)
        };
        if requests.is_empty() && controller.is_none() {
            self.remote_expanded = false;
            return;
        }
        if !requests.is_empty() && self.s.flash_taskbar && !ctx.input(|i| i.viewport().focused.unwrap_or(true)) {
            session_ui::flash_taskbar();
        }
        let (mx, my, _mw, mh) = crate::remote::monitor_rect(self.s.monitor).unwrap_or((0, 0, 1920, 1080));
        let ppp = ctx.native_pixels_per_point().unwrap_or(1.0);
        // while someone is in control, stay a small pill unless expanded (it sits over games)
        let small = !self.remote_expanded && requests.is_empty();
        let size = if small { [330.0, 36.0] } else { [430.0, if requests.is_empty() { 96.0 } else { 70.0 + 46.0 * requests.len() as f32 }] };
        let pos = egui::pos2(mx as f32 / ppp + 16.0, (my + mh) as f32 / ppp - size[1] - 64.0);
        let mut answers: Vec<(u16, bool)> = Vec::new();
        let mut stop = false;
        let mut toggle = false;
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("remote-notice"),
            egui::ViewportBuilder::default().with_title("diskurt remote control").with_decorations(false).with_always_on_top().with_resizable(false).with_taskbar(false).with_inner_size(size).with_position(pos),
            |ctx, _| {
                egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::from_rgb(0x18, 0x18, 0x1b)).stroke(Stroke::new(1.5_f32, if controller.is_some() { RED } else { th().accent })).inner_margin(10.0)).show(ctx, |ui| {
                    if small {
                        let n = controller.and_then(|c| names.get(&c).cloned()).unwrap_or_default();
                        ui.horizontal_centered(|ui| {
                            let r = ui.add(egui::Label::new(RichText::new(format!("● {n} has control · Ctrl+Alt+Q")).size(12.5).color(Color32::WHITE).strong()).truncate().sense(Sense::click()));
                            if r.on_hover_text("Show details").clicked() {
                                toggle = true;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.add(egui::Button::new(RichText::new("Stop").size(12.0).color(Color32::WHITE)).fill(RED.gamma_multiply(0.85)).corner_radius(4.0)).clicked() {
                                    stop = true;
                                }
                            });
                        });
                        return;
                    }
                    for r in &requests {
                        let n = names.get(r).cloned().unwrap_or_default();
                        ui.label(RichText::new(format!("{n} wants to control your screen (mouse + keyboard).")).color(Color32::WHITE));
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(RichText::new("Allow").color(Color32::WHITE)).fill(Color32::from_rgb(0x16, 0xa3, 0x4a))).clicked() {
                                answers.push((*r, true));
                            }
                            if ui.add(egui::Button::new(RichText::new("Deny").color(Color32::WHITE)).fill(RED.gamma_multiply(0.8))).clicked() {
                                answers.push((*r, false));
                            }
                        });
                    }
                    if let Some(cid) = controller {
                        let n = names.get(&cid).cloned().unwrap_or_default();
                        ui.label(RichText::new(format!("🖱  {n} is controlling your screen")).strong().color(Color32::WHITE));
                        ui.label(RichText::new("Press Ctrl+Alt+Q any time to take control back.").size(12.0).color(Color32::from_gray(190)));
                        ui.horizontal(|ui| {
                            if ui.add(egui::Button::new(RichText::new("Stop remote control").color(Color32::WHITE)).fill(RED.gamma_multiply(0.85))).clicked() {
                                stop = true;
                            }
                            if ui.button("Shrink").on_hover_text("Make this notice small").clicked() {
                                toggle = true;
                            }
                        });
                    }
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            },
        );
        if toggle {
            self.remote_expanded = !self.remote_expanded;
        }
        for (to, ok) in answers {
            c.answer_control(to, ok);
        }
        if stop {
            let me = c.my_id();
            c.stop_control(me);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}
