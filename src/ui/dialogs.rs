//! Modal dialogs: confirmations, channel editor (name, topic, permissions), server settings
//! (overview, roles, members, storage) and the first-time hosting wizard.

use super::*;
use crate::proto::{Channel, Overwrite, Role, Target, C2S, PERMS, P_VIEW};
use egui::{Align2, Rect};

pub enum Confirm {
    Leave,
    DeleteChannel(u32, String),
    DeleteRole(u32, String),
    Forget(String),
    Switch(std::net::SocketAddr, String),
}

pub struct ChannelEdit {
    pub id: u32,
    pub voice: bool,
    pub name: String,
    pub topic: String,
    pub overwrites: Vec<Overwrite>,
    pub tab: u8,
    pub sel: Option<Target>,
}

impl ChannelEdit {
    pub fn new(ch: &Channel) -> Self {
        ChannelEdit { id: ch.id, voice: ch.voice, name: ch.name.clone(), topic: ch.topic.clone(), overwrites: ch.overwrites.clone(), tab: 0, sel: Some(Target::Everyone) }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum CropFor {
    Avatar,
    Banner,
}

/// Crop & zoom editor for a profile picture or banner, with a live preview.
pub struct Cropper {
    pub kind: CropFor,
    img: image::RgbaImage,
    tex: egui::TextureHandle,
    zoom: f32,
    off: Vec2,
}

impl Cropper {
    pub fn open(ctx: &egui::Context, kind: CropFor) -> Option<Cropper> {
        let p = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg", "gif", "webp", "bmp"]).pick_file()?;
        let img = image::open(p).ok()?;
        // keep the editor light: work on at most 1600 px
        let img = if img.width().max(img.height()) > 1600 { img.resize(1600, 1600, image::imageops::FilterType::Triangle) } else { img };
        let img = img.to_rgba8();
        let (w, h) = img.dimensions();
        let tex = ctx.load_texture("crop", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img), egui::TextureOptions::LINEAR);
        Some(Cropper { kind, img, tex, zoom: 1.0, off: Vec2::ZERO })
    }

    fn frame_size(&self) -> Vec2 {
        match self.kind {
            CropFor::Avatar => Vec2::splat(300.0),
            CropFor::Banner => Vec2::new(480.0, 160.0),
        }
    }

    /// (scale, image rect relative to the frame centre), clamped so the image always covers the frame.
    fn layout(&mut self) -> (f32, Vec2) {
        let f = self.frame_size();
        let (iw, ih) = (self.img.width() as f32, self.img.height() as f32);
        let s = (f.x / iw).max(f.y / ih) * self.zoom;
        let size = Vec2::new(iw * s, ih * s);
        let max = (size - f) / 2.0;
        self.off.x = self.off.x.clamp(-max.x, max.x);
        self.off.y = self.off.y.clamp(-max.y, max.y);
        (s, size)
    }

    /// The chosen area as a small JPEG, base64.
    fn export(&mut self) -> Option<String> {
        let f = self.frame_size();
        let (s, size) = self.layout();
        let left = (size.x - f.x) / 2.0 - self.off.x;
        let top = (size.y - f.y) / 2.0 - self.off.y;
        let (x, y, w, h) = ((left / s) as u32, (top / s) as u32, (f.x / s) as u32, (f.y / s) as u32);
        let (out_w, out_h) = match self.kind {
            CropFor::Avatar => (256, 256),
            CropFor::Banner => (720, 240),
        };
        let crop = image::imageops::crop_imm(&self.img, x, y, w.max(1).min(self.img.width() - x), h.max(1).min(self.img.height() - y)).to_image();
        let out = image::DynamicImage::ImageRgba8(crop).resize_exact(out_w, out_h, image::imageops::FilterType::Lanczos3).to_rgb8();
        // stay well under what the host and peers accept, or the picture silently goes missing
        let limit = match self.kind {
            CropFor::Avatar => 120 * 1024,
            CropFor::Banner => 140 * 1024,
        };
        use base64::Engine;
        for q in [86u8, 78, 70, 62, 54, 46] {
            let mut buf = std::io::Cursor::new(Vec::new());
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, q).encode_image(&out).ok()?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());
            if b64.len() <= limit || q == 46 {
                return Some(b64);
            }
        }
        None
    }
}

pub struct ServerEdit {
    pub tab: u8,
    pub name: String,
    pub icon: Option<String>,
    pub quota_gb: f32,
    pub new_role: String,
    pub new_color: u32,
}

pub struct Wizard {
    pub step: u8,
    pub name: String,
    pub icon: Option<String>,
    pub template: usize,
    pub quota_gb: f32,
    pub radmin: bool,
    pub firewall: bool,
}

pub const TEMPLATES: &[(&str, &str, &[(&str, bool)])] = &[
    ("Friends", "Hang out, share clips and memes", &[("general", false), ("memes", false), ("clips-and-files", false), ("Lounge", true), ("Gaming", true)]),
    ("Gaming", "Squads, LFG and an AFK corner", &[("general", false), ("looking-for-group", false), ("clips", false), ("Squad 1", true), ("Squad 2", true), ("AFK", true)]),
    ("Study / work", "Focus rooms and a place for links", &[("general", false), ("links", false), ("files", false), ("Focus Room", true), ("Meeting", true)]),
    ("Minimal", "One text and one voice channel", &[("general", false), ("Voice", true)]),
];

/// Pick an image and turn it into a 128×128 PNG (center crop), base64.
pub fn pick_icon() -> Option<String> {
    let p = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg", "gif", "webp", "bmp"]).pick_file()?;
    let img = image::open(p).ok()?;
    let side = img.width().min(img.height());
    let img = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side).resize_exact(128, 128, image::imageops::FilterType::Lanczos3);
    let mut buf = std::io::Cursor::new(Vec::new());
    img.write_to(&mut buf, image::ImageFormat::Png).ok()?;
    use base64::Engine;
    Some(base64::engine::general_purpose::STANDARD.encode(buf.into_inner()))
}

pub fn radmin_present() -> bool {
    if_addrs::get_if_addrs().unwrap_or_default().iter().any(|i| match i.ip() {
        IpAddr::V4(v) => v.octets()[0] == 26 || i.name.to_lowercase().contains("radmin"),
        _ => false,
    })
}

fn open_radmin() -> bool {
    for p in [r"C:\Program Files (x86)\Radmin VPN\RvRvpnGui.exe", r"C:\Program Files\Radmin VPN\RvRvpnGui.exe"] {
        if std::path::Path::new(p).exists() && std::process::Command::new(p).spawn().is_ok() {
            return true;
        }
    }
    false
}

fn target_label(t: &Target, roles: &[Role], users: &HashMap<String, String>) -> String {
    match t {
        Target::Everyone => "@everyone".into(),
        Target::Tier(_) => "Moderators".into(),
        Target::Role(r) => roles.iter().find(|x| x.id == *r).map(|x| x.name.clone()).unwrap_or_else(|| "deleted role".into()),
        Target::User(u) => users.get(u).cloned().unwrap_or_else(|| "someone".into()),
    }
}

fn modal_bg(ctx: &egui::Context, id: &str) {
    egui::Area::new(egui::Id::new(("modal-bg", id))).fixed_pos(ctx.screen_rect().min).order(egui::Order::Middle).show(ctx, |ui| {
        let r = ctx.screen_rect();
        ui.allocate_rect(r, Sense::click());
        ui.painter().rect_filled(r, 0.0, Color32::from_black_alpha(150));
    });
}

impl App {
    fn crop_dialog(&mut self, ctx: &egui::Context) {
        let Some(cr) = self.cropper.as_mut() else { return };
        modal_bg(ctx, "crop");
        let mut done = None;
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Window::new(if cr.kind == CropFor::Avatar { "Edit profile picture" } else { "Edit banner" }).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            let f = cr.frame_size();
            ui.label(RichText::new("Drag to move · scroll or use the slider to zoom").color(th().muted));
            ui.add_space(6.0);
            let (area, resp) = ui.allocate_exact_size(f + Vec2::splat(40.0), Sense::click_and_drag());
            if resp.dragged() {
                cr.off += resp.drag_delta();
            }
            if resp.hovered() {
                let sc = ui.input(|i| i.raw_scroll_delta.y);
                if sc != 0.0 {
                    cr.zoom = (cr.zoom * (sc / 400.0).exp()).clamp(1.0, 6.0);
                }
            }
            let (_, size) = cr.layout();
            let frame = Rect::from_center_size(area.center(), f);
            let p = ui.painter_at(area);
            p.rect_filled(area, 8.0, th().dock);
            p.image(cr.tex.id(), Rect::from_center_size(frame.center() + cr.off, size), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::from_white_alpha(90));
            // the kept part, full brightness, in its real shape
            let kept_uv = {
                let img_r = Rect::from_center_size(frame.center() + cr.off, size);
                Rect::from_min_max(egui::pos2((frame.left() - img_r.left()) / size.x, (frame.top() - img_r.top()) / size.y), egui::pos2((frame.right() - img_r.left()) / size.x, (frame.bottom() - img_r.top()) / size.y))
            };
            let radius = if cr.kind == CropFor::Avatar { egui::CornerRadius::same(150) } else { egui::CornerRadius::same(10) };
            p.add(egui::epaint::RectShape::filled(frame, radius, Color32::WHITE).with_texture(cr.tex.id(), kept_uv));
            p.add(egui::epaint::RectShape::stroke(frame, radius, Stroke::new(2.0_f32, Color32::WHITE), egui::StrokeKind::Outside));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Zoom");
                ui.add(egui::Slider::new(&mut cr.zoom, 1.0..=6.0).show_value(false));
            });
            ui.add_space(4.0);
            ui.label(semibold("PREVIEW", 11.0).color(th().faint));
            ui.horizontal(|ui| {
                for s in [64.0f32, 40.0, 24.0] {
                    if cr.kind == CropFor::Avatar {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(s), Sense::hover());
                        ui.painter().add(egui::epaint::RectShape::filled(r, egui::CornerRadius::same((s / 2.0) as u8), Color32::WHITE).with_texture(cr.tex.id(), kept_uv));
                    }
                }
                if cr.kind == CropFor::Banner {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(300.0, 100.0), Sense::hover());
                    ui.painter().add(egui::epaint::RectShape::filled(r, egui::CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 }, Color32::WHITE).with_texture(cr.tex.id(), kept_uv));
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(semibold("Apply", 14.0).color(Color32::WHITE)).fill(th().accent).min_size(Vec2::new(90.0, 32.0))).clicked() {
                    done = cr.export();
                    if done.is_none() {
                        cancel = true;
                    }
                }
                if ui.add(egui::Button::new("Cancel").min_size(Vec2::new(0.0, 32.0))).clicked() {
                    cancel = true;
                }
            });
        });
        if let Some(b64) = done {
            match cr.kind {
                CropFor::Avatar => self.s.avatar = Some(b64),
                CropFor::Banner => self.s.banner = Some(b64),
            }
            self.cropper = None;
        } else if cancel {
            self.cropper = None;
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        self.crop_dialog(ctx);
        self.confirm_dialog(ctx);
        self.channel_editor(ctx);
        self.server_settings(ctx);
        self.wizard_dialog(ctx);
        self.forward_dialog(ctx);
    }

    /// Forward a message (text and/or its file) to a text channel or a DM.
    fn forward_dialog(&mut self, ctx: &egui::Context) {
        let Some((text, file)) = self.forward.clone() else { return };
        modal_bg(ctx, "fwd");
        let chans: Vec<(u32, String)> = self.client.as_ref().map(|c| c.session.lock().channels.iter().filter(|c| !c.voice).map(|c| (c.id, c.name.clone())).collect()).unwrap_or_default();
        let people: Vec<(String, String)> = self.peer.contacts.lock().values().map(|c| (c.profile.uid.clone(), c.profile.name.clone())).collect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut to_ch = None;
        let mut to_dm = None;
        egui::Window::new("Forward message").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_width(360.0);
            let preview: String = if text.is_empty() { file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default() } else { text.chars().take(120).collect() };
            ui.label(RichText::new(preview).color(th().muted));
            ui.separator();
            egui::ScrollArea::vertical().drag_to_scroll(false).max_height(320.0).show(ui, |ui| {
                if !chans.is_empty() {
                    section(ui, "CHANNELS");
                    for (id, n) in &chans {
                        if ui.button(format!("# {n}")).clicked() {
                            to_ch = Some(*id);
                        }
                    }
                }
                if !people.is_empty() {
                    section(ui, "DIRECT MESSAGES");
                    for (uid, n) in &people {
                        if ui.button(format!("@ {n}")).clicked() {
                            to_dm = Some(uid.clone());
                        }
                    }
                }
            });
            if ui.button("Cancel").clicked() {
                close = true;
            }
        });
        if let Some(cid) = to_ch {
            if let Some(c) = &self.client {
                if !text.is_empty() {
                    c.send(C2S::Send { channel: cid, text: text.clone(), reply_to: None });
                }
                if let Some(f) = &file {
                    c.share_file(cid, f.clone(), &self.s);
                }
            }
            close = true;
        }
        if let Some(uid) = to_dm {
            let _ = self.peer.send(&uid, text.clone(), file.clone());
            close = true;
        }
        if close {
            self.forward = None;
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let owner = self.server.is_some();
        let (title, body, action) = match c {
            Confirm::Leave if owner => ("Close your server?", "Everyone gets disconnected. Channels, chat and saved files stay on your PC and come back the next time you host.".to_string(), "Close server"),
            Confirm::Leave => ("Leave server?", "You can join again any time from the + button.".to_string(), "Leave"),
            Confirm::DeleteChannel(_, n) => ("Delete channel?", format!("#{n} and all of its messages will be deleted for everyone. This can't be undone."), "Delete channel"),
            Confirm::DeleteRole(_, n) => ("Delete role?", format!("The role \"{n}\" is removed from everyone and from channel permissions."), "Delete role"),
            Confirm::Switch(_, n) => ("Switch server?", format!("You'll leave your current server and join {n}. You can only be in one server at a time."), "Switch"),
            Confirm::Forget(_) => ("Remove from your list?", "They'll come back if you meet them in a server again. Your DM history is kept.".to_string(), "Remove"),
        };
        modal_bg(ctx, "confirm");
        let mut res = None;
        egui::Window::new(title).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(body).color(th().muted));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(semibold(action, 14.0).color(Color32::WHITE)).fill(RED.gamma_multiply(0.85)).min_size(Vec2::new(0.0, 32.0))).clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    res = Some(true);
                }
                if ui.add(egui::Button::new("Cancel").min_size(Vec2::new(0.0, 32.0))).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    res = Some(false);
                }
            });
        });
        match res {
            Some(true) => {
                let c = self.confirm.take().unwrap();
                match c {
                    Confirm::Leave => {
                        self.leave();
                        self.mode = home::Mode::Lobby;
                    }
                    Confirm::DeleteChannel(id, _) => {
                        if let Some(cl) = &self.client {
                            cl.send(C2S::DeleteChannel(id));
                        }
                        self.channel_edit = None;
                    }
                    Confirm::DeleteRole(id, _) => {
                        if let Some(cl) = &self.client {
                            cl.send(C2S::DeleteRole(id));
                        }
                    }
                    Confirm::Switch(addr, _) => {
                        self.leave();
                        self.s.host_addr = addr.ip().to_string();
                        self.join_addr(ctx, addr);
                    }
                    Confirm::Forget(uid) => {
                        self.peer.forget(&uid);
                        if self.dm_open.as_deref() == Some(uid.as_str()) {
                            self.dm_open = None;
                        }
                    }
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }

    fn channel_editor(&mut self, ctx: &egui::Context) {
        if self.channel_edit.is_none() || self.confirm.is_some() {
            return;
        }
        let Some(c) = &self.client else {
            self.channel_edit = None;
            return;
        };
        let (roles, users) = {
            let ss = c.session.lock();
            let mut users: Vec<(String, String)> = ss.users.values().filter(|u| !u.uid.is_empty()).map(|u| (u.uid.clone(), u.name.clone())).collect();
            users.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
            (ss.server.roles.clone(), users)
        };
        // people who aren't online right now but are named in overwrites
        let mut known: HashMap<String, String> = users.iter().cloned().collect();
        for (uid, ct) in self.peer.contacts.lock().iter() {
            known.entry(uid.clone()).or_insert_with(|| ct.profile.name.clone());
        }
        modal_bg(ctx, "chan");
        let ed = self.channel_edit.as_mut().unwrap();
        let mut save = false;
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut delete = false;
        let mv: Option<bool> = None;
        egui::Window::new(format!("{} {}", if ed.voice { "🔊" } else { "#" }, ed.name)).id(egui::Id::new("chan-edit")).collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_width(600.0);
            ui.set_max_height(520.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ed.tab, 0, semibold("Overview", 13.5));
                ui.selectable_value(&mut ed.tab, 1, semibold("Permissions", 13.5));
            });
            ui.separator();
            if ed.tab == 0 {
                section(ui, "CHANNEL NAME");
                ui.add(egui::TextEdit::singleline(&mut ed.name).char_limit(40).desired_width(f32::INFINITY).margin(Vec2::new(8.0, 6.0)));
                if !ed.voice {
                    ui.add_space(8.0);
                    section(ui, "TOPIC");
                    ui.add(egui::TextEdit::multiline(&mut ed.topic).char_limit(200).desired_rows(2).hint_text("What's this channel for?").desired_width(f32::INFINITY));
                }
                ui.label(RichText::new("Tip: drag channels in the sidebar to reorder them.").small().color(th().faint));
                ui.add_space(8.0);
                if ui.add(egui::Button::new(RichText::new("Delete channel").color(Color32::WHITE)).fill(RED.gamma_multiply(0.8))).clicked() {
                    delete = true;
                }
            } else {
                let mut private = ed.overwrites.iter().any(|o| o.target == Target::Everyone && o.deny & P_VIEW != 0);
                if ui.checkbox(&mut private, semibold("Private channel", 13.5)).on_hover_text("Hide it from everyone except the roles and people you allow below").changed() {
                    let ev = match ed.overwrites.iter_mut().find(|o| o.target == Target::Everyone) {
                        Some(o) => o,
                        None => {
                            ed.overwrites.push(Overwrite { target: Target::Everyone, allow: 0, deny: 0 });
                            ed.overwrites.last_mut().unwrap()
                        }
                    };
                    if private {
                        ev.deny |= P_VIEW;
                        ev.allow &= !P_VIEW;
                    } else {
                        ev.deny &= !P_VIEW;
                    }
                }
                ui.label(RichText::new("Admins and the host always see every channel. Rules for people beat role rules, which beat @everyone.").small().color(th().faint));
                ui.add_space(6.0);
                if !ed.overwrites.iter().any(|o| o.target == Target::Everyone) {
                    ed.overwrites.insert(0, Overwrite { target: Target::Everyone, allow: 0, deny: 0 });
                }
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(190.0);
                        section(ui, "ROLES & PEOPLE");
                        let mut remove = None;
                        for (i, o) in ed.overwrites.iter().enumerate() {
                            let label = target_label(&o.target, &roles, &known);
                            let sel = ed.sel.as_ref() == Some(&o.target);
                            let r = ui.selectable_label(sel, label);
                            if r.clicked() {
                                ed.sel = Some(o.target.clone());
                            }
                            if o.target != Target::Everyone {
                                r.context_menu(|ui| {
                                    if ui.button("Remove").clicked() {
                                        remove = Some(i);
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                        if let Some(i) = remove {
                            ed.overwrites.remove(i);
                            ed.sel = Some(Target::Everyone);
                        }
                        ui.add_space(4.0);
                        ui.menu_button("+ Add role or person", |ui| {
                            let mut add = |t: Target, ui: &mut egui::Ui| {
                                if !ed.overwrites.iter().any(|o| o.target == t) {
                                    ed.overwrites.push(Overwrite { target: t.clone(), allow: 0, deny: 0 });
                                }
                                ed.sel = Some(t);
                                ui.close_menu();
                            };
                            ui.label(semibold("ROLES", 11.0).color(th().faint));
                            if ui.button("Moderators").clicked() {
                                add(Target::Tier(1), ui);
                            }
                            for r in &roles {
                                if ui.button(RichText::new(&r.name).color(rgb(r.color))).clicked() {
                                    add(Target::Role(r.id), ui);
                                }
                            }
                            ui.separator();
                            ui.label(semibold("PEOPLE", 11.0).color(th().faint));
                            for (uid, n) in &users {
                                if ui.button(n).clicked() {
                                    add(Target::User(uid.clone()), ui);
                                }
                            }
                        });
                    });
                    ui.add_space(14.0);
                    ui.vertical(|ui| {
                        let Some(sel) = ed.sel.clone() else { return };
                        let Some(o) = ed.overwrites.iter_mut().find(|o| o.target == sel) else { return };
                        section(ui, &format!("PERMISSIONS FOR {}", target_label(&sel, &roles, &known).to_uppercase()));
                        for (bit, label, desc, kind) in PERMS {
                            if let Some(v) = kind {
                                if *v != ed.voice {
                                    continue;
                                }
                            }
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.set_width(250.0);
                                    ui.label(semibold(*label, 13.5).color(th().text));
                                    ui.label(RichText::new(*desc).size(11.5).color(th().faint));
                                });
                                let state = if o.allow & bit != 0 { 2 } else if o.deny & bit != 0 { 0 } else { 1 };
                                for (s, txt, col) in [(0, "✕", RED), (1, "/", th().muted), (2, "✓", GREEN)] {
                                    let on = state == s;
                                    if ui.add(egui::Button::new(RichText::new(txt).strong().color(if on { Color32::WHITE } else { col })).fill(if on { col.gamma_multiply(0.8) } else { th().active }).min_size(Vec2::new(30.0, 26.0))).on_hover_text(["Deny", "Inherit", "Allow"][s]).clicked() {
                                        o.allow &= !bit;
                                        o.deny &= !bit;
                                        match s {
                                            0 => o.deny |= bit,
                                            2 => o.allow |= bit,
                                            _ => {}
                                        }
                                    }
                                }
                            });
                            ui.add_space(2.0);
                        }
                    });
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(semibold("Save changes", 14.0).color(Color32::WHITE)).fill(th().accent).min_size(Vec2::new(0.0, 32.0))).clicked() {
                    save = true;
                }
                if ui.add(egui::Button::new("Cancel").min_size(Vec2::new(0.0, 32.0))).clicked() {
                    close = true;
                }
            });
        });
        if let Some(up) = mv {
            c.send(C2S::MoveChannel { id: ed.id, up });
        }
        if save {
            let ovs: Vec<Overwrite> = ed.overwrites.iter().filter(|o| o.allow != 0 || o.deny != 0).cloned().collect();
            c.send(C2S::EditChannel { id: ed.id, name: ed.name.clone(), topic: ed.topic.clone(), overwrites: ovs });
            close = true;
        }
        if delete {
            self.confirm = Some(Confirm::DeleteChannel(ed.id, ed.name.clone()));
        } else if close {
            self.channel_edit = None;
        }
    }

    fn server_settings(&mut self, ctx: &egui::Context) {
        if self.server_edit.is_none() || self.confirm.is_some() {
            return;
        }
        let Some(c) = &self.client else {
            self.server_edit = None;
            return;
        };
        let (info, users, my_rank) = {
            let ss = c.session.lock();
            let mut users: Vec<crate::proto::UserInfo> = ss.users.values().cloned().collect();
            users.sort_by_key(|u| u.name.to_lowercase());
            (ss.server.clone(), users, ss.me().map(|m| m.rank()).unwrap_or(0))
        };
        modal_bg(ctx, "server");
        let se = self.server_edit.as_mut().unwrap();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut sends: Vec<C2S> = Vec::new();
        let mut del_role: Option<(u32, String)> = None;
        egui::Window::new("Server settings").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.horizontal(|ui| {
                for (i, t) in ["Overview", "Roles", "Members", "Storage"].iter().enumerate() {
                    if i == 3 && my_rank < 3 {
                        continue;
                    }
                    ui.selectable_value(&mut se.tab, i as u8, semibold(*t, 13.5));
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().drag_to_scroll(false).max_height(460.0).show(ui, |ui| match se.tab {
                0 => {
                    ui.horizontal(|ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(80.0), Sense::click());
                        match se.icon.as_deref().and_then(|b| home::server_icon(ui.ctx(), b)) {
                            Some(t) => {
                                ui.painter().image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                            }
                            None => {
                                ui.painter().rect_filled(r, 20.0, th().active);
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, "Upload\nicon", FontId::proportional(12.0), th().muted);
                            }
                        }
                        if resp.on_hover_text("Choose an image").clicked() {
                            if let Some(i) = pick_icon() {
                                se.icon = Some(i);
                            }
                        }
                        ui.vertical(|ui| {
                            section(ui, "SERVER NAME");
                            ui.add(egui::TextEdit::singleline(&mut se.name).char_limit(48).desired_width(360.0).margin(Vec2::new(8.0, 6.0)));
                            if se.icon.is_some() && ui.small_button("Remove icon").clicked() {
                                se.icon = None;
                            }
                        });
                    });
                    ui.add_space(10.0);
                    if ui.add(egui::Button::new(semibold("Save", 14.0).color(Color32::WHITE)).fill(th().accent)).clicked() {
                        sends.push(C2S::EditServer { name: se.name.clone(), icon: se.icon.clone(), quota: 0 });
                    }
                }
                1 => {
                    ui.label(RichText::new("Roles group people so you can give them access to private channels. Give roles to people in the Members tab.").color(th().muted));
                    ui.add_space(6.0);
                    for r in &info.roles {
                        ui.horizontal(|ui| {
                            let (rr, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            ui.painter().circle_filled(rr.center(), 6.0, rgb(r.color));
                            let mut name = r.name.clone();
                            let resp = ui.add(egui::TextEdit::singleline(&mut name).desired_width(200.0));
                            if resp.lost_focus() && name != r.name {
                                sends.push(C2S::SaveRole(Role { id: r.id, name: name.clone(), color: r.color }));
                            }
                            for col in PALETTE.iter().take(10) {
                                let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                ui.painter().circle_filled(cr.center(), if r.color == *col { 8.0 } else { 6.0 }, rgb(*col));
                                if cresp.clicked() {
                                    sends.push(C2S::SaveRole(Role { id: r.id, name: r.name.clone(), color: *col }));
                                }
                            }
                            if ui.small_button(RichText::new("Delete").color(RED)).clicked() {
                                del_role = Some((r.id, r.name.clone()));
                            }
                        });
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut se.new_role).hint_text("New role name").desired_width(200.0));
                        for col in PALETTE.iter().take(10) {
                            let (cr, cresp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                            ui.painter().circle_filled(cr.center(), if se.new_color == *col { 8.0 } else { 6.0 }, rgb(*col));
                            if cresp.clicked() {
                                se.new_color = *col;
                            }
                        }
                        if ui.add_enabled(!se.new_role.trim().is_empty(), egui::Button::new("Create role")).clicked() {
                            sends.push(C2S::SaveRole(Role { id: 0, name: std::mem::take(&mut se.new_role), color: se.new_color }));
                        }
                    });
                }
                2 => {
                    for u in &users {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                            session_ui::draw_avatar(ui.painter(), r.center(), 28.0, u.id, u.color, &u.name, false, None, th().card);
                            ui.label(semibold(&u.name, 14.0).color(th().text));
                            if u.host {
                                ui.label(RichText::new("host").small().color(YELLOW));
                                return;
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if my_rank > u.rank() {
                                    egui::ComboBox::from_id_salt(("tier", u.id)).width(110.0).selected_text(["Member", "Moderator", "Admin"][u.role.min(2) as usize]).show_ui(ui, |ui| {
                                        for (r, l) in [(0u8, "Member"), (1, "Moderator"), (2, "Admin")] {
                                            if r < my_rank && ui.selectable_label(u.role == r, l).clicked() {
                                                sends.push(C2S::SetRole { user: u.id, role: r });
                                            }
                                        }
                                    });
                                }
                                for r in info.roles.iter().rev() {
                                    let mut on = u.roles.contains(&r.id);
                                    if ui.checkbox(&mut on, RichText::new(&r.name).color(rgb(r.color))).changed() {
                                        sends.push(C2S::GiveRole { user: u.id, role: r.id, on });
                                    }
                                }
                            });
                        });
                        ui.separator();
                    }
                    ui.label(RichText::new("Roles and tiers are remembered — people get them back when they rejoin.").small().color(th().faint));
                }
                _ => {
                    let used = info.used as f32 / 1e9;
                    section(ui, "SAVED FILES");
                    ui.add(egui::ProgressBar::new((info.used as f32 / info.quota.max(1) as f32).min(1.0)).text(format!("{:.2} GB of {:.1} GB used", used, info.quota as f32 / 1e9)));
                    ui.add_space(8.0);
                    ui.label(RichText::new("Pictures and files up to 50 MB shared in your server are kept on your PC. When the limit is reached, the oldest files are removed (their messages stay). Chat text and channels are always kept.").color(th().muted));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.label("Storage limit");
                        ui.add(egui::Slider::new(&mut se.quota_gb, 0.5..=100.0).logarithmic(true).suffix(" GB").fixed_decimals(1));
                        if ui.button("Apply").clicked() {
                            sends.push(C2S::EditServer { name: info.name.clone(), icon: info.icon.clone(), quota: (se.quota_gb as f64 * 1024.0 * 1024.0 * 1024.0) as u64 });
                        }
                    });
                    ui.add_space(6.0);
                    if ui.button("Open server data folder").clicked() {
                        let _ = std::process::Command::new("explorer").arg(crate::settings::sub_dir("server")).spawn();
                    }
                }
            });
            ui.add_space(8.0);
            if ui.button("Close").clicked() {
                close = true;
            }
        });
        for m in sends {
            c.send(m);
        }
        if let Some((id, n)) = del_role {
            self.confirm = Some(Confirm::DeleteRole(id, n));
        } else if close {
            self.server_edit = None;
        }
    }

    pub(super) fn open_server_settings(&mut self) {
        let Some(c) = &self.client else { return };
        let info = c.session.lock().server.clone();
        let name = if info.name.is_empty() { c.session.lock().server_name() } else { info.name.clone() };
        self.server_edit = Some(ServerEdit { tab: 0, name, icon: info.icon.clone(), quota_gb: info.quota as f32 / (1024.0 * 1024.0 * 1024.0), new_role: String::new(), new_color: PALETTE[0] });
    }

    pub(super) fn start_hosting(&mut self, ctx: &egui::Context) {
        if crate::server::has_data(&crate::settings::sub_dir("server")) {
            self.host(ctx);
        } else {
            self.wizard = Some(Wizard { step: 0, name: format!("{}'s server", self.s.nickname), icon: None, template: 0, quota_gb: 2.5, radmin: radmin_present(), firewall: self.firewall_ok });
        }
    }

    fn wizard_dialog(&mut self, ctx: &egui::Context) {
        let Some(w) = self.wizard.as_mut() else { return };
        modal_bg(ctx, "wizard");
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut finish = false;
        let mut fix_fw = false;
        egui::Window::new("Set up your server").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(RichText::new(format!("Step {} of 4", w.step + 1)).small().color(th().faint));
            ui.add_space(4.0);
            match w.step {
                0 => {
                    ui.label(semibold("Name your server", 20.0).color(th().strong));
                    ui.label(RichText::new("Your server lives on this PC. Friends on your Radmin network see it and join with one click.").color(th().muted));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::click());
                        match w.icon.as_deref().and_then(|b| home::server_icon(ui.ctx(), b)) {
                            Some(t) => {
                                ui.painter().image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                            }
                            None => {
                                ui.painter().rect_filled(r, 18.0, th().active);
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, "Icon", FontId::proportional(12.0), th().muted);
                            }
                        }
                        if resp.on_hover_text("Pick an icon (optional)").clicked() {
                            if let Some(i) = pick_icon() {
                                w.icon = Some(i);
                            }
                        }
                        ui.vertical(|ui| {
                            section(ui, "SERVER NAME");
                            ui.add(egui::TextEdit::singleline(&mut w.name).char_limit(48).desired_width(360.0).margin(Vec2::new(8.0, 8.0)));
                        });
                    });
                }
                1 => {
                    ui.label(semibold("Start with some channels", 20.0).color(th().strong));
                    ui.label(RichText::new("You can rename, reorder and add channels later.").color(th().muted));
                    ui.add_space(8.0);
                    for (i, (name, desc, chans)) in TEMPLATES.iter().enumerate() {
                        let sel = w.template == i;
                        egui::Frame::new().fill(if sel { th().accent.gamma_multiply(0.2) } else { th().panel }).stroke(Stroke::new(if sel { 2.0_f32 } else { 1.0_f32 }, if sel { th().accent } else { th().border })).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let r = ui.vertical(|ui| {
                                ui.label(semibold(*name, 14.5).color(th().strong));
                                ui.label(RichText::new(*desc).size(12.0).color(th().muted));
                                let list: Vec<String> = chans.iter().map(|(n, v)| if *v { format!("🔊 {n}") } else { format!("# {n}") }).collect();
                                ui.label(RichText::new(list.join("   ")).size(12.0).color(th().faint));
                            });
                            if ui.interact(r.response.rect, egui::Id::new(("tpl", i)), Sense::click()).clicked() {
                                w.template = i;
                            }
                        });
                        ui.add_space(4.0);
                    }
                }
                2 => {
                    ui.label(semibold("Saved chat & files", 20.0).color(th().strong));
                    ui.label(RichText::new("Your server keeps chat history and channels. Pictures and files under 50 MB are kept too, up to a limit — when it's full, the oldest files go first.").color(th().muted));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.label("Keep up to");
                        ui.add(egui::Slider::new(&mut w.quota_gb, 0.5..=100.0).logarithmic(true).suffix(" GB").fixed_decimals(1));
                    });
                    ui.label(RichText::new("You can change this later in Server settings → Storage.").small().color(th().faint));
                }
                _ => {
                    ui.label(semibold("Checking your PC", 20.0).color(th().strong));
                    ui.add_space(8.0);
                    let row = |ui: &mut egui::Ui, ok: bool, title: &str, sub: &str| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(if ok { "✔" } else { "✖" }).size(18.0).color(if ok { GREEN } else { RED }));
                            ui.vertical(|ui| {
                                ui.label(semibold(title, 14.0).color(th().strong));
                                ui.label(RichText::new(sub).size(12.0).color(th().muted));
                            });
                        });
                    };
                    row(ui, w.radmin, "Radmin VPN", if w.radmin { "Connected — friends on your Radmin network can reach you." } else { "Not found. Install it and join the same network as your friends (LAN works without it)." });
                    if !w.radmin {
                        ui.horizontal(|ui| {
                            ui.add_space(28.0);
                            if ui.button("Open Radmin VPN").clicked() && !open_radmin() {
                                crate::net::open_url("https://www.radmin-vpn.com/");
                            }
                            if ui.button("Download Radmin VPN").clicked() {
                                crate::net::open_url("https://www.radmin-vpn.com/");
                            }
                            if ui.button("Check again").clicked() {
                                w.radmin = radmin_present();
                            }
                        });
                    }
                    ui.add_space(6.0);
                    row(ui, w.firewall, "Windows Firewall", if w.firewall { "diskurt is allowed — friends can connect." } else { "diskurt needs a firewall rule so friends can connect. Windows will ask for permission." });
                    if !w.firewall {
                        ui.horizontal(|ui| {
                            ui.add_space(28.0);
                            if ui.add(egui::Button::new(RichText::new("Allow diskurt").color(Color32::WHITE)).fill(th().accent)).clicked() {
                                fix_fw = true;
                            }
                        });
                    }
                }
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if w.step > 0 && ui.button("Back").clicked() {
                    w.step -= 1;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let last = w.step == 3;
                    if ui.add_enabled(!w.name.trim().is_empty(), egui::Button::new(semibold(if last { "Start hosting" } else { "Next" }, 14.0).color(Color32::WHITE)).fill(if last { GREEN.gamma_multiply(0.85) } else { th().accent }).min_size(Vec2::new(120.0, 32.0))).clicked() {
                        if last {
                            finish = true;
                        } else {
                            w.step += 1;
                            if w.step == 3 {
                                w.radmin = radmin_present();
                            }
                        }
                    }
                });
            });
        });
        if fix_fw {
            self.fix_firewall();
            if let Some(w) = &mut self.wizard {
                w.firewall = self.firewall_ok;
            }
        }
        if finish {
            let w = self.wizard.take().unwrap();
            let setup = crate::server::Setup {
                name: w.name.trim().to_string(),
                icon: w.icon,
                channels: TEMPLATES[w.template].2.iter().map(|(n, v)| (n.to_string(), *v)).collect(),
                quota: (w.quota_gb as f64 * 1024.0 * 1024.0 * 1024.0) as u64,
            };
            match crate::server::init_data(&crate::settings::sub_dir("server"), setup) {
                Ok(()) => self.host(ctx),
                Err(e) => self.error = Some(format!("Couldn't save the server: {e}")),
            }
        } else if cancel {
            self.wizard = None;
        }
    }
}
