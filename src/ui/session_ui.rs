//! In-session UI: channel sidebar with voice rooms, chat, member list, voice/stream stage,
//! profile cards, emoji picker and the stream mini-player.

use super::*;
use crate::client::local_offset_secs;
use crate::proto::{Channel, Message, UserInfo, C2S};
use egui::{Align2, Pos2, Rect};

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Text(u32),
    Voice(u32),
}

enum Act {
    EditChannel(u32),
    Send(C2S),
    JoinVoice(Option<u32>),
    Watch(u16, bool),
    Download(crate::proto::FileMeta),
    Attach,
    ToggleMute,
    ToggleDeafen,
    Stream,
    Camera,
    Leave,
    Settings(Tab),
    Fetch(crate::proto::FileMeta),
    /// download a P2P folder bundle into the cache (it's turned into a .zip on save)
    FetchFolder(crate::proto::FileMeta),
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn days_to_ymd(z: i64) -> (i64, u32, u32) {
    // civil-from-days (Howard Hinnant)
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn clock(ts: u64, h24: bool) -> String {
    let local = ts as i64 + local_offset_secs();
    let sod = local.rem_euclid(86_400);
    let (h, m) = (sod / 3600, (sod % 3600) / 60);
    if h24 {
        format!("{h:02}:{m:02}")
    } else {
        format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" })
    }
}

pub(super) fn full_time(ts: u64, h24: bool) -> String {
    let off = local_offset_secs();
    let (day, today) = ((ts as i64 + off).div_euclid(86_400), (now_secs() + off).div_euclid(86_400));
    let c = clock(ts, h24);
    if day == today {
        format!("Today at {c}")
    } else if day == today - 1 {
        format!("Yesterday at {c}")
    } else {
        let (y, m, d) = days_to_ymd(day);
        format!("{d:02}.{m:02}.{y} {c}")
    }
}

fn when(ts: u64, s: &Settings) -> String {
    if !s.relative_time {
        return full_time(ts, s.clock24);
    }
    let d = (now_secs() - ts as i64).max(0);
    match d {
        0..=44 => "just now".into(),
        45..=89 => "a minute ago".into(),
        90..=3599 => format!("{} minutes ago", (d + 30) / 60),
        3600..=5399 => "an hour ago".into(),
        5400..=86_399 => format!("{} hours ago", (d + 1800) / 3600),
        _ => full_time(ts, s.clock24),
    }
}

/// Flash the taskbar button until the window is focused.
pub(super) fn flash_taskbar() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, FlashWindowEx, FLASHWINFO, FLASHW_TIMERNOFG, FLASHW_TRAY};
    let title: Vec<u16> = "diskurt".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let h = FindWindowW(std::ptr::null(), title.as_ptr());
        if !h.is_null() {
            let fi = FLASHWINFO { cbSize: std::mem::size_of::<FLASHWINFO>() as u32, hwnd: h, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 3, dwTimeout: 0 };
            FlashWindowEx(&fi);
        }
    }
}

pub fn presence_color(p: u8) -> Color32 {
    match p {
        1 => YELLOW,
        2 => RED,
        _ => GREEN,
    }
}

thread_local! {
    /// custom profile pictures by (session id, name), with the hash of the image they came from
    static AVATARS: std::cell::RefCell<HashMap<(u16, String), (u64, egui::TextureHandle)>> = Default::default();
    static BANNERS: std::cell::RefCell<HashMap<u64, egui::TextureHandle>> = Default::default();
}

fn decode_b64(ctx: &egui::Context, b64: &str, name: &str) -> Option<egui::TextureHandle> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img), egui::TextureOptions::LINEAR))
}

/// Remember someone's profile picture so `draw_avatar` shows it.
pub fn register_avatar(ctx: &egui::Context, id: u16, name: &str, b64: Option<&str>) {
    AVATARS.with(|a| {
        let mut a = a.borrow_mut();
        let key = (id, name.to_string());
        match b64 {
            None => {
                a.remove(&key);
            }
            Some(b) => {
                let h = media::id_of(b);
                if a.get(&key).map(|x| x.0) != Some(h) {
                    if let Some(t) = decode_b64(ctx, b, "avatar") {
                        a.insert(key, (h, t));
                    }
                }
            }
        }
    });
}

pub fn banner_texture(ctx: &egui::Context, b64: &str) -> Option<egui::TextureHandle> {
    banner_tex(ctx, b64)
}

fn banner_tex(ctx: &egui::Context, b64: &str) -> Option<egui::TextureHandle> {
    let h = media::id_of(b64);
    BANNERS.with(|m| {
        let mut m = m.borrow_mut();
        if !m.contains_key(&h) {
            let t = decode_b64(ctx, b64, "banner")?;
            m.insert(h, t);
        }
        m.get(&h).cloned()
    })
}

/// A picture filling `r` without stretching: the middle of it, cropped to `r`'s shape (any
/// banner / avatar ratio looks right).
pub fn paint_cover(p: &egui::Painter, r: Rect, tex: &egui::TextureHandle, radius: egui::CornerRadius) {
    let ts = tex.size_vec2();
    let k = (r.width() / ts.x).max(r.height() / ts.y);
    let uv = Rect::from_center_size(egui::pos2(0.5, 0.5), Vec2::new((r.width() / (ts.x * k)).min(1.0), (r.height() / (ts.y * k)).min(1.0)));
    p.add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(tex.id(), uv));
}

/// A texture painted into a rounded rectangle (a circle when the radius is half the size).
pub fn paint_tex(p: &egui::Painter, r: Rect, tex: egui::TextureId, radius: egui::CornerRadius) {
    p.add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(tex, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0))));
}

pub fn draw_avatar(p: &egui::Painter, center: Pos2, size: f32, id: u16, color: u32, name: &str, speaking: bool, dot: Option<Color32>, ring_bg: Color32) {
    let col = user_color(id, color);
    let pic = AVATARS.with(|a| a.borrow().get(&(id, name.to_string())).map(|x| x.1.clone()));
    p.circle_filled(center, size / 2.0, col);
    if let Some(t) = &pic {
        paint_cover(p, Rect::from_center_size(center, Vec2::splat(size)), t, egui::CornerRadius::same((size / 2.0).min(255.0) as u8));
    }
    if speaking {
        p.circle_stroke(center, size / 2.0 + 1.5, Stroke::new(2.5_f32, GREEN));
    }
    if pic.is_none() {
        let init = name.chars().next().unwrap_or('?').to_uppercase().to_string();
        p.text(center, Align2::CENTER_CENTER, init, FontId::new(size * 0.44, FontFamily::Name("semibold".into())), Color32::WHITE);
    }
    if let Some(d) = dot {
        let c = center + Vec2::splat(size * 0.36);
        p.circle_filled(c, size * 0.17 + 2.0, ring_bg);
        p.circle_filled(c, size * 0.17, d);
    }
}


/// Profile card contents (also used as the live preview in settings).
pub fn profile_card_body(ui: &mut egui::Ui, u: &UserInfo) {
    profile_card_ext(ui, u, &[], |_| {});
}

/// Discord's profile popout: banner, big avatar overlapping it, name, status, about me,
/// roles and member-since, then whatever `extra` adds (e.g. the "Message @name" box).
pub fn profile_card_ext(ui: &mut egui::Ui, u: &UserInfo, roles: &[crate::proto::Role], extra: impl FnOnce(&mut egui::Ui)) {
    let w = 300.0;
    let col = user_color(u.id, u.color);
    let card = th().card.to_opaque().lerp_to_gamma(Color32::BLACK, if th().dark { 0.12 } else { 0.0 });
    egui::Frame::new().fill(card).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(110) }).show(ui, |ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing.y = 0.0;
        register_avatar(ui.ctx(), u.id, &u.name, u.avatar.as_deref());
        let bh = 106.0;
        let (banner, _) = ui.allocate_exact_size(Vec2::new(w, bh), Sense::hover());
        let top = egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 };
        ui.painter().rect_filled(banner, top, col.gamma_multiply(0.75));
        if let Some(t) = u.banner.as_deref().and_then(|b| banner_tex(ui.ctx(), b)) {
            paint_cover(ui.painter(), banner, &t, top);
        }
        // avatar with a ring cut out of the banner, presence dot bottom-right
        let ac = banner.left_bottom() + Vec2::new(16.0 + 44.0, 0.0);
        ui.painter().circle_filled(ac, 46.0, card);
        draw_avatar(ui.painter(), ac, 80.0, u.id, u.color, &u.name, false, Some(presence_color(u.presence)), card);
        ui.add_space(48.0);
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 16 }).show(ui, |ui| {
            ui.set_width(w - 32.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.label(bold(&u.name, 20.0).color(th().strong));
                let (txt, c) = match u.rank() {
                    3 => ("HOST", GREEN),
                    2 => ("ADMIN", Color32::from_rgb(0xf9, 0x73, 0x16)),
                    1 => ("MOD", Color32::from_rgb(0x38, 0xbd, 0xf8)),
                    _ => ("", th().muted),
                };
                if !txt.is_empty() {
                    egui::Frame::new().fill(c.gamma_multiply(0.22)).corner_radius(4.0).inner_margin(egui::Margin::symmetric(5, 1)).show(ui, |ui| {
                        ui.label(bold(txt, 10.5).color(c));
                    });
                }
                if u.stream.is_some() {
                    egui::Frame::new().fill(RED).corner_radius(4.0).inner_margin(egui::Margin::symmetric(5, 1)).show(ui, |ui| {
                        ui.label(bold("LIVE", 10.5).color(Color32::WHITE));
                    });
                }
            });
            let p = ["Online", "Idle", "Do Not Disturb"][u.presence.min(2) as usize];
            ui.label(RichText::new(if u.status.is_empty() { p.to_string() } else { u.status.clone() }).size(14.0).color(th().text));
            let section = |ui: &mut egui::Ui, t: &str| {
                ui.add_space(10.0);
                ui.label(bold(t, 12.0).color(th().strong));
            };
            if !u.about.is_empty() {
                section(ui, "About Me");
                ui.label(RichText::new(&u.about).size(14.0).color(th().text));
            }
            if u.joined > 0 {
                section(ui, "Member Since");
                ui.label(RichText::new(full_time(u.joined, true)).size(14.0).color(th().text));
            }
            if !roles.is_empty() {
                section(ui, "Roles");
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    for r in roles {
                        egui::Frame::new().fill(th().hover.to_opaque()).corner_radius(4.0).inner_margin(egui::Margin { left: 6, right: 8, top: 3, bottom: 3 }).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                let (d, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                                ui.painter().circle_filled(d.center(), 6.0, rgb(r.color));
                                ui.label(RichText::new(&r.name).size(12.5).color(th().text));
                            });
                        });
                    }
                });
            }
            extra(ui);
        });
    });
}

/// One row of the member list (Discord: 42 px, 32 px avatar with status, coloured name,
/// one faint sub line).
#[allow(clippy::too_many_arguments)]
fn member_row(ui: &mut egui::Ui, id: u16, color: u32, name: &str, presence: u8, name_col: Color32, sub: &str, sub_icon: Option<&str>, sub_col: Color32, speaking: bool, host: bool, offline: bool, selected: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
    let hov = resp.hovered();
    if hov || selected {
        ui.painter().rect_filled(r, 4.0, if selected { th().active } else { th().hover });
    }
    let p = ui.painter();
    let ring = if selected { th().active } else if hov { th().hover } else { th().panel };
    let dim = offline && !hov;
    let ac = r.left_center() + Vec2::new(24.0, 0.0);
    draw_avatar(p, ac, 32.0, id, color, name, speaking, if offline { None } else { Some(presence_color(presence)) }, ring.to_opaque());
    if dim {
        p.circle_filled(ac, 16.5, th().panel.to_opaque().gamma_multiply(0.55));
    }
    let x = r.left() + 48.0;
    let max_w = r.right() - x - if host { 26.0 } else { 6.0 };
    let ncol = if dim { name_col.gamma_multiply(0.45) } else { name_col };
    let ng = p.layout(name.to_string(), semibold_font(ts::MEMBER), ncol, max_w);
    let ng = if ng.rows.len() > 1 { p.layout_no_wrap(name.chars().take(18).collect::<String>() + "…", semibold_font(ts::MEMBER), ncol) } else { ng };
    let name_w = ng.size().x;
    let ny = if sub.is_empty() { r.center().y - ng.size().y / 2.0 } else { r.center().y - ng.size().y + 1.0 };
    p.galley(egui::pos2(x, ny), ng, ncol);
    if host {
        p.text(egui::pos2(x + name_w + 6.0, ny + 9.0), Align2::LEFT_CENTER, ic::CROWN, icon_font(13.0), YELLOW);
    }
    if !sub.is_empty() {
        let mut sx = x;
        if let Some(g) = sub_icon {
            p.text(egui::pos2(sx, r.center().y + 9.0), Align2::LEFT_CENTER, g, icon_font(12.0), sub_col);
            sx += 16.0;
        }
        let sg = p.layout_no_wrap(sub.chars().take(34).collect(), FontId::proportional(ts::SUB), if sub_icon.is_some() { sub_col.lerp_to_gamma(th().faint, 0.4) } else { th().faint });
        p.galley(egui::pos2(sx, r.center().y + 2.0), sg, th().faint);
    }
    resp
}

pub(super) fn row(ui: &mut egui::Ui, selected: bool, h: f32) -> (Rect, egui::Response) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click_and_drag());
    if selected || resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, if selected { th().active } else { th().hover });
    }
    (rect, resp)
}

impl App {
    /// Session upkeep that runs whatever page is showing: disconnects, toasts, frames, contacts.
    pub(super) fn session_background(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let disc = c.session.lock().disconnected.clone();
        if let Some(r) = disc {
            self.leave();
            self.error = Some(format!("Disconnected — {r}"));
            self.toast("Disconnected", &r, RED);
            return;
        }
        let (notices, users, server_name) = {
            let mut ss = c.session.lock();
            (std::mem::take(&mut ss.notices), ss.users.values().cloned().collect::<Vec<_>>(), ss.server_name())
        };
        for n in notices {
            self.toast("diskurt", &n, YELLOW);
        }
        let audio_notes: Vec<String> = self.client.as_ref().and_then(|c| c.audio.as_ref()).map(|a| std::mem::take(&mut *a.shared.notices.lock())).unwrap_or_default();
        for n in audio_notes {
            self.toast("Stream sound", &n, YELLOW);
        }
        let leaks: Vec<String> = self.client.as_ref().and_then(|c| c.audio.as_ref()).map(|a| std::mem::take(&mut *a.shared.leaks.lock())).unwrap_or_default();
        for app in leaks {
            if !self.s.stream_audio_exclude.iter().any(|x| x.eq_ignore_ascii_case(&app)) {
                self.s.stream_audio_exclude.push(app.clone());
            }
            self.toast("Stream sound", &format!("Left {app} out of your stream sound — it was replaying your voice."), YELLOW);
        }
        for u in &users {
            register_avatar(ctx, u.id, &u.name, u.avatar.as_deref());
        }
        if self.last_seen_sync.elapsed().as_secs() >= 3 {
            self.last_seen_sync = Instant::now();
            for u in &users {
                self.peer.seen(u, &server_name);
            }
        }
        self.voice_rules();
        self.own_preview(ctx);
        self.upload_frames(ctx);
        if self.mode != super::home::Mode::Server {
            let Some(c) = self.client.as_ref() else { return };
            let notes: Vec<(u32, String, String, bool)> = c.session.lock().notify.drain(..).collect();
            for (_, title, body, mention) in notes {
                if self.s.presence == 2 || self.s.notify_mode == "none" || (self.s.notify_mode == "mentions" && !mention) {
                    continue;
                }
                self.toast(&title, &body, if mention { YELLOW } else { th().accent });
            }
        }
    }

    /// Streams belong to a voice channel, like Discord: you watch the ones in your room, and
    /// leaving the room ends yours and closes theirs.
    fn voice_rules(&mut self) {
        let Some(c) = self.client.as_mut() else { return };
        let me = c.my_id();
        let (my_voice, rooms): (Option<u32>, HashMap<u16, Option<u32>>) = {
            let ss = c.session.lock();
            (ss.me().and_then(|u| u.voice), ss.users.iter().map(|(k, u)| (*k, u.voice)).collect())
        };
        // I left or switched rooms: my screen share and camera stop
        if self.last_voice.is_some() && my_voice != self.last_voice {
            if c.streamer.is_some() {
                c.stop_stream();
            }
            if c.cam_streamer.is_some() {
                c.stop_camera();
            }
        }
        self.last_voice = my_voice;
        // auto-watch: screen shares and webcams in my room start playing by themselves
        if let Some(room) = my_voice {
            let live: Vec<(u16, bool, bool)> = c.session.lock().users.values().filter(|u| u.id != me && u.voice == Some(room)).map(|u| (u.id, u.stream.is_some(), u.camera.is_some())).collect();
            let watched = c.watched_ids();
            for (uid, stream, cam) in live {
                for (id, on, want) in [(uid, stream, self.s.auto_watch_streams), (uid | crate::proto::CAM_BIT, cam, self.s.auto_watch_cams)] {
                    if !on {
                        // their stream ended: a later one auto-plays again
                        self.watch_dismissed.remove(&id);
                        continue;
                    }
                    if want && !watched.contains(&id) && !self.watch_dismissed.contains(&id) {
                        c.watch(id, true);
                        self.watch_started.insert(id, Instant::now());
                    }
                }
            }
        }
        // streams from people who aren't in my room (any more) close
        for id in c.watched_ids() {
            let owner = id & !crate::proto::CAM_BIT;
            let fresh = self.watch_started.get(&id).map(|t| t.elapsed().as_secs_f32() < 3.0).unwrap_or(false);
            if owner == me || fresh {
                continue;
            }
            let theirs = rooms.get(&owner).copied().flatten();
            if theirs.is_none() || theirs != my_voice {
                c.watch(id, false);
                self.popped.remove(&id);
                if self.focused == Some(id) {
                    self.focused = None;
                }
            }
        }
    }

    /// Alt+↑/↓ switches text channels, Ctrl+Shift+M / D mute and deafen.
    fn session_shortcuts(&mut self, ctx: &egui::Context) {
        // (Ctrl+Shift+M / D are global, see hotkeys.rs)
        let (up, down) = ctx.input(|i| {
            let alt = i.modifiers.alt && !i.modifiers.ctrl;
            (alt && i.key_pressed(egui::Key::ArrowUp), alt && i.key_pressed(egui::Key::ArrowDown))
        });
        if up || down {
            if let (Some(c), View::Text(cur)) = (&self.client, self.view) {
                let ids: Vec<u32> = c.session.lock().channels.iter().filter(|c| !c.voice).map(|c| c.id).collect();
                if let Some(i) = ids.iter().position(|x| *x == cur) {
                    let n = if up { i.checked_sub(1) } else { (i + 1 < ids.len()).then_some(i + 1) };
                    if let Some(n) = n {
                        self.view = View::Text(ids[n]);
                    }
                }
            }
        }
    }

    /// Stop decoding my own stream preview while diskurt is in the background.
    fn own_preview(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let me = c.my_id();
        let streaming = c.streamer.is_some();
        let active = ctx.input(|i| i.viewport().focused.unwrap_or(true) && !i.viewport().minimized.unwrap_or(false));
        if !streaming {
            self.self_paused = false;
            return;
        }
        if self.s.pause_own_preview && !active && c.is_watching(me) {
            c.watch(me, false);
            self.self_paused = true;
        } else if active && self.self_paused {
            c.watch(me, true);
            self.self_paused = false;
        }
    }

    pub(super) fn session(&mut self, ctx: &egui::Context) {
        self.session_background(ctx);
        self.session_shortcuts(ctx);
        let Some(c) = self.client.as_ref() else { return };
        {
            let mut ss = c.session.lock();
            let valid = match self.view {
                View::Text(id) | View::Voice(id) => ss.channels.iter().any(|ch| ch.id == id),
            };
            if !valid {
                self.view = View::Text(ss.channels.iter().find(|c| !c.voice).map(|c| c.id).unwrap_or(0));
            }
            if let View::Text(id) = self.view {
                // entering a channel with unread messages: remember where the new ones start
                if ss.viewing != id {
                    let un = ss.unread.get(&id).copied().unwrap_or(0) as usize;
                    self.new_line = ss.messages.get(&id).filter(|v| un > 0 && v.len() >= un).map(|v| (id, v[v.len() - un].id));
                }
                ss.viewing = id;
                ss.unread.remove(&id);
                ss.mentions.remove(&id);
            } else {
                ss.viewing = 0;
            }
            ss.typing.retain(|_, t| t.elapsed().as_secs() < 6);
        }
        let my_voice = c.session.lock().me().and_then(|u| u.voice);
        let stream_err = c.stream_error.lock().take();
        match (my_voice, self.voice_since) {
            (Some(v), Some((cur, _))) if v == cur => {}
            (Some(v), _) => self.voice_since = Some((v, Instant::now())),
            (None, _) => self.voice_since = None,
        }
        if let Some(e) = stream_err {
            self.toast("Screen share failed", &e, RED);
        }
        let notes: Vec<(u32, String, String, bool)> = std::mem::take(&mut self.client.as_ref().map(|c| c.session.lock().notify.drain(..).collect()).unwrap_or_default());
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        for (ch, title, body, mention) in notes {
            let looking = focused && self.view == View::Text(ch);
            let allowed = match self.s.notify_mode.as_str() {
                "none" => false,
                "mentions" => mention,
                _ => true,
            };
            if self.s.presence == 2 || !allowed || looking {
                continue;
            }
            self.toast(&title, &body, if mention { YELLOW } else { th().accent });
            if !focused && self.s.flash_taskbar {
                flash_taskbar();
            }
        }

        let mut acts: Vec<Act> = Vec::new();
        if !self.fullscreen {
            self.sidebar(ctx, &mut acts);
            if let (Some(q), View::Text(_)) = (App::search_active(ctx), self.view) {
                self.search_panel(ctx, &q);
            } else if self.s.show_members && matches!(self.view, View::Text(_)) {
                self.member_list(ctx);
            }
        }
        match self.view {
            View::Text(cid) => self.text_view(ctx, cid, &mut acts),
            View::Voice(cid) => self.voice_view(ctx, cid, &mut acts),
        }
        if matches!(self.view, View::Text(_)) && !self.fullscreen {
            self.mini_player(ctx);
        }
        self.end_drags(ctx);
        self.profile_popup(ctx, &mut acts);
        self.new_channel_dialog(ctx);
        self.go_live_dialog(ctx);
        if let View::Text(cid) = self.view {
            let mut dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
            dropped.extend(std::mem::take(&mut self.pasted_files));
            if !dropped.is_empty() {
                self.pending.extend(dropped);
                self.focus_composer = true;
            }
            let _ = cid;
        }
        self.apply(acts);
    }

    /// Share a file, or pack a folder first (.zip up to 100 MB, .7z above).
    pub(super) fn share_path(&mut self, cid: u32, p: std::path::PathBuf) {
        if p.is_dir() {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            self.packs.push(Pack { prog: crate::folder::pack(p), to: PackTarget::Channel(cid), name });
        } else if let Some(c) = &self.client {
            c.share_file(cid, p, &self.s);
        }
    }

    pub(super) fn toast(&mut self, title: &str, body: &str, color: Color32) {
        self.toasts.push((title.to_string(), body.chars().take(220).collect(), Instant::now(), color));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub(super) fn draw_toasts(&mut self, ctx: &egui::Context) {
        self.toasts.retain(|t| t.2.elapsed().as_secs_f32() < 6.0);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
        let screen = ctx.screen_rect();
        let mut y = screen.top() + if self.s.custom_titlebar { 42.0 } else { 12.0 };
        let mut close = None;
        for (i, (title, body, _, col)) in self.toasts.iter().enumerate() {
            let area = egui::Area::new(egui::Id::new(("toast", i))).fixed_pos(egui::pos2(screen.right() - 344.0, y)).order(egui::Order::Tooltip).show(ctx, |ui| {
                egui::Frame::new().fill(th().card.to_opaque()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).inner_margin(12.0).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_width(306.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 34.0), Sense::hover());
                        ui.painter().rect_filled(r, 2.0, *col);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(semibold(title.as_str(), 14.0).color(th().strong));
                            if !body.is_empty() {
                                let short: String = body.chars().take(70).collect();
                                chat::one_line(ui, &short, 13.0, th().muted);
                            }
                        });
                    });
                });
            });
            if area.response.interact(Sense::click()).clicked() {
                close = Some(i);
            }
            y += area.response.rect.height() + 8.0;
        }
        if let Some(i) = close {
            self.toasts.remove(i);
        }
    }

    /// Discord-style "Go Live" picker: which screen, quality, sound.
    /// Go Live: 1) what to share (a screen or one window), 2) quality (three plain choices, custom
    /// tucked away), 3) sound on/off. That's it.
    fn go_live_dialog(&mut self, ctx: &egui::Context) {
        let Some(mons) = self.go_live.clone() else { return };
        let mut open = true;
        let mut go = false;
        let radmin = self.over_radmin();
        let mons = if mons.is_empty() { vec![(0u32, "Main screen".to_string())] } else { mons };
        if self.s.capture == "camera" {
            self.s.capture = "ddagrab".into();
        }
        let tab_key = egui::Id::new("golive-tab");
        let windows_tab: bool = ctx.data(|d| d.get_temp(tab_key)).unwrap_or(!self.s.capture_window.is_empty());
        egui::Window::new("Go Live").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).open(&mut open).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.spacing_mut().item_spacing.y = 6.0;
            // 1 — what to share
            ui.horizontal(|ui| {
                if segment(ui, "Screen", !windows_tab).clicked() {
                    ctx.data_mut(|d| d.insert_temp(tab_key, false));
                    self.s.capture_window.clear();
                }
                if segment(ui, "Window", windows_tab).clicked() {
                    ctx.data_mut(|d| d.insert_temp(tab_key, true));
                }
            });
            if !windows_tab {
                ui.horizontal_wrapped(|ui| {
                    for (i, label) in &mons {
                        let sel = self.s.monitor == *i && self.s.capture_window.is_empty();
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(144.0, 84.0), Sense::click());
                        let p = ui.painter();
                        p.rect_filled(r, 8.0, if sel { th().accent.gamma_multiply(0.25) } else { th().panel.to_opaque() });
                        p.rect_stroke(r, 8.0, Stroke::new(if sel { 2.0_f32 } else { 1.0_f32 }, if sel { th().accent } else if resp.hovered() { th().muted } else { th().border.to_opaque() }), egui::StrokeKind::Inside);
                        p.text(r.center() - Vec2::new(0.0, 16.0), Align2::CENTER_CENTER, ic::MONITOR, icon_font(24.0), if sel { th().strong } else { th().muted });
                        let (name, rest) = label.split_once(" · ").unwrap_or((label.as_str(), ""));
                        p.text(r.center() + Vec2::new(0.0, 12.0), Align2::CENTER_CENTER, name, semibold_font(14.0), th().strong);
                        if !rest.is_empty() {
                            p.text(r.center() + Vec2::new(0.0, 28.0), Align2::CENTER_CENTER, rest, FontId::proportional(11.5), th().muted);
                        }
                        if resp.clicked() {
                            self.s.monitor = *i;
                            self.s.capture_window.clear();
                        }
                    }
                });
            } else {
                let wins: Vec<String> = match ctx.data(|d| d.get_temp::<(Instant, Vec<String>)>(egui::Id::new("golive-wins"))) {
                    Some((t, v)) if t.elapsed().as_secs() < 3 => v,
                    _ => {
                        let v = video::list_windows();
                        ctx.data_mut(|d| d.insert_temp(egui::Id::new("golive-wins"), (Instant::now(), v.clone())));
                        v
                    }
                };
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    for w in &wins {
                        let label: String = w.chars().take(60).collect();
                        if menu_item(ui, if self.s.capture_window == *w { ic::CHECK } else { "" }, &label, th().text) {
                            self.s.capture_window = w.clone();
                        }
                    }
                    if wins.is_empty() {
                        ui.label(RichText::new("No windows to share.").color(th().muted));
                    }
                });
            }
            ui.add_space(6.0);
            // 2 — quality
            ui.label(semibold("Quality", 13.0).color(th().muted));
            ui.horizontal_wrapped(|ui| {
                for (label, tip, h, fps) in [("Smooth", "Fast games — 720p, 60 fps", 720u32, 60u32), ("Balanced", "Most things — 1080p, 45 fps", 1080, 45), ("Sharp text", "Code, documents, menus — 1080p, 30 fps", 1080, 30)] {
                    let on = self.s.out_height == h && self.s.fps == fps;
                    if segment(ui, label, on).on_hover_text(tip).clicked() {
                        self.s.out_height = h;
                        self.s.fps = fps;
                        self.s.bitrate_kbps = video::auto_bitrate(h, fps, radmin);
                    }
                }
            });
            egui::CollapsingHeader::new(RichText::new(format!("Custom  ·  {} · {} fps", if self.s.out_height == 0 { "native".to_string() } else { format!("{}p", self.s.out_height) }, self.s.fps)).size(13.0).color(th().muted)).id_salt("golive-custom").show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (h, label) in [(480u32, "480p"), (720, "720p"), (960, "960p"), (1080, "1080p"), (1440, "1440p"), (0, "Native")] {
                        if segment(ui, label, self.s.out_height == h).clicked() {
                            self.s.out_height = h;
                            self.s.bitrate_kbps = video::auto_bitrate(h, self.s.fps, radmin);
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for f in [20u32, 30, 45, 60] {
                        if segment(ui, &format!("{f} fps"), self.s.fps == f).clicked() {
                            self.s.fps = f;
                            self.s.bitrate_kbps = video::auto_bitrate(self.s.out_height, f, radmin);
                        }
                    }
                });
            });
            if radmin && self.s.bitrate_kbps > RADMIN_SAFE_KBPS {
                warn(ui, "More than Radmin usually carries — viewers may stutter. Pick Smooth or Balanced.");
            }
            ui.add_space(4.0);
            // 3 — sound
            toggle_row(ui, &mut self.s.share_audio, "Share sound", "What your apps play — voice chats are never included");
            ui.add_space(6.0);
            let ready = !windows_tab || !self.s.capture_window.is_empty();
            if ui.add_enabled(ready, egui::Button::new(semibold("Go Live", 15.0).color(Color32::WHITE)).fill(th().accent).corner_radius(8.0).min_size(Vec2::new(460.0, 40.0))).clicked() {
                go = true;
            }
        });
        if go {
            self.go_live = None;
            self.s.stream_audio_source = "all".into();
            let s = self.s.clone();
            if let Some(c) = &mut self.client {
                if let Err(e) = c.start_stream(&s) {
                    self.toast("Screen share failed", &e.to_string(), RED);
                }
            }
        } else if !open {
            self.go_live = None;
        }
    }

    fn invite(&self) -> String {
        let Some(c) = &self.client else { return String::new() };
        let port = c.host.port();
        let ip = if self.server.is_some() {
            match self.bind() {
                IpAddr::V4(v) if !v.is_unspecified() => v.to_string(),
                _ => self.ips.first().map(|i| i.1.to_string()).unwrap_or_else(|| "?".into()),
            }
        } else {
            c.host.ip().to_string()
        };
        if port == 47800 { ip } else { format!("{ip}:{port}") }
    }

    fn upload_frames(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let ids: Vec<u16> = c.viewers.lock().keys().copied().collect();
        self.textures.retain(|k, _| ids.contains(k));
        for id in &ids {
            let vs = c.viewers.lock();
            let Some(v) = vs.get(id) else { continue };
            let f = v.frame.lock();
            if f.seq == 0 || f.rgba.len() != (f.w * f.h * 4) as usize || self.textures.get(id).map(|t| t.1) == Some(f.seq) {
                continue;
            }
            let img = egui::ColorImage::from_rgba_unmultiplied([f.w as usize, f.h as usize], &f.rgba);
            match self.textures.get_mut(id) {
                Some(t) => {
                    t.0.set(img, super::viewers::video_tex_opts());
                    t.1 = f.seq;
                }
                None => {
                    let t = ctx.load_texture(format!("s{id}"), img, super::viewers::video_tex_opts());
                    self.textures.insert(*id, (t, f.seq));
                }
            }
        }
    }

    fn apply(&mut self, acts: Vec<Act>) {
        for a in acts {
            match &a {
                Act::Leave => {
                    self.confirm = Some(Confirm::Leave);
                    continue;
                }
                Act::EditChannel(id) => {
                    let ch = self.client.as_ref().and_then(|c| c.session.lock().channels.iter().find(|c| c.id == *id).cloned());
                    if let Some(ch) = ch {
                        self.channel_edit = Some(super::dialogs::ChannelEdit::new(&ch));
                    }
                    continue;
                }
                Act::Settings(t) => {
                    self.tab = *t;
                    self.show_settings = true;
                }
                Act::ToggleMute => {
                    self.muted = !self.muted;
                    if !self.muted {
                        self.deafened = false;
                    }
                }
                Act::ToggleDeafen => {
                    self.deafened = !self.deafened;
                    self.muted = self.deafened;
                }
                _ => {}
            }
            let sfx_mute = self.s.sfx_mute;
            let settings = self.s.clone();
            let Some(c) = self.client.as_mut() else { return };
            match a {
                Act::Send(m) => c.send(m),
                Act::JoinVoice(ch) => c.join_voice(ch),
                Act::Watch(u, on) => {
                    if on {
                        self.watch_started.insert(u, Instant::now());
                        self.watch_dismissed.remove(&u);
                    } else {
                        self.watch_dismissed.insert(u);
                    }
                    c.watch(u, on);
                    self.focused = if on { Some(u) } else { None };
                }
                Act::Download(f) => {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                        c.files.download(f.addr, f.id, f.name, f.size, p);
                    }
                }
                Act::Fetch(f) => c.fetch(f.id, &f.name, f.size),
                Act::FetchFolder(f) => {
                    let path = crate::files::cache_path(f.id, &f.name);
                    c.files.download(f.addr, f.id, f.name, f.size, path);
                }
                Act::Attach => {
                    let _ = &settings;
                    if let Some(list) = rfd::FileDialog::new().pick_files() {
                        self.pending.extend(list);
                        self.focus_composer = true;
                    }
                }
                Act::ToggleMute | Act::ToggleDeafen => {
                    c.set_state(self.muted, self.deafened);
                    if sfx_mute {
                        if let Some(a) = &c.audio {
                            a.shared.play(if self.muted { audio::Sfx::Mute } else { audio::Sfx::Unmute });
                        }
                    }
                }
                Act::Camera if settings.camera_disabled && c.cam_streamer.is_none() => {
                    self.toasts.push(("Camera is disabled".into(), "Right-click the camera button (or Settings → Screen Share) to enable it.".into(), Instant::now(), YELLOW));
                }
                Act::Camera => {
                    if c.cam_streamer.is_some() {
                        c.stop_camera();
                    } else if let Err(e) = c.start_camera(&settings) {
                        self.toasts.push(("Camera".into(), e.to_string(), Instant::now(), RED));
                    }
                }
                Act::Stream => {
                    if c.streamer.is_some() {
                        c.stop_stream();
                    } else {
                        self.go_live = Some(video::list_monitors());
                    }
                }
                _ => {}
            }
        }
    }

    // ---------------- left sidebar ----------------

    fn sidebar(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let me = ss.me().cloned();
        let is_host = me.as_ref().map(|u| u.can_manage_channels()).unwrap_or(false);
        let can_move = me.as_ref().map(|u| u.can_moderate()).unwrap_or(false);
        let owner = me.as_ref().map(|u| u.host).unwrap_or(false);
        let my_voice = me.as_ref().and_then(|u| u.voice);
        let channels: Vec<Channel> = ss.channels.clone();
        let users: Vec<UserInfo> = ss.users.values().cloned().collect();
        let unread = ss.unread.clone();
        let mentions = ss.mentions.clone();
        drop(ss);
        let server_name = c.session.lock().server_name();
        let shared = c.audio.as_ref().map(|a| a.shared.clone());
        let watching: Vec<u16> = users.iter().filter(|u| c.is_watching(u.id)).map(|u| u.id).collect();
        let invite = self.invite();
        let my_id = me.as_ref().map(|u| u.id).unwrap_or(0);
        let speaking = |id: u16| shared.as_ref().map(|s| if id == my_id { s.transmitting.load(Ordering::Relaxed) && my_voice.is_some() } else { s.is_speaking(id) }).unwrap_or(false);
        let panel_h = self.user_panel_height();

        egui::SidePanel::left("sidebar").exact_width(SIDEBAR_W).resizable(false).frame(egui::Frame::new().fill(th().panel)).show_separator_line(false).show(ctx, |ui| {
            // header: server name ▾ opens the server menu
            let (hr, hresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::click());
            let menu_id = egui::Id::new("server-menu");
            let open = ui.memory(|m| m.is_popup_open(menu_id));
            if hresp.hovered() || open {
                ui.painter().rect_filled(hr, 0.0, th().hover);
            }
            let name_gal = ui.painter().layout(server_name.clone(), bold_font(16.0), th().strong, hr.width() - 52.0);
            ui.painter().galley(hr.left_center() + Vec2::new(16.0, -name_gal.size().y / 2.0), name_gal, th().strong);
            ui.painter().text(hr.right_center() - Vec2::new(20.0, 0.0), Align2::CENTER_CENTER, if open { ic::X } else { ic::CHEVRON_DOWN }, icon_font(16.0), th().text);
            ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
            if hresp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(menu_id));
            }
            egui::popup_below_widget(ui, menu_id, &hresp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_width(hr.width() - 20.0);
                if menu_item(ui, ic::USER, "Copy Invite", th().accent.lerp_to_gamma(Color32::WHITE, 0.3)) {
                    ui.ctx().copy_text(invite.clone());
                    self.toasts.push(("Invite copied".into(), invite.clone(), Instant::now(), th().accent));
                }
                if is_host {
                    menu_sep(ui);
                    if menu_item(ui, ic::SETTINGS, "Server Settings", th().text) {
                        self.server_edit_req = true;
                    }
                    if menu_item(ui, ic::PLUS, "Create Text Channel", th().text) {
                        self.new_channel = Some((String::new(), false));
                    }
                    if menu_item(ui, ic::VOLUME, "Create Voice Channel", th().text) {
                        self.new_channel = Some((String::new(), true));
                    }
                }
                menu_sep(ui);
                if menu_item(ui, ic::SETTINGS, "User Settings", th().text) {
                    acts.push(Act::Settings(Tab::Profile));
                }
                menu_sep(ui);
                if menu_item(ui, ic::LOG_OUT, if owner { "Close Server" } else { "Leave Server" }, RED) {
                    acts.push(Act::Leave);
                }
            });
            egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).max_height(ui.available_height() - panel_h - 8.0).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 12, bottom: 8 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (voice, title) in [(false, "Text Channels"), (true, "Voice Channels")] {
                        let collapsed = self.collapsed.contains(&voice);
                        // category header
                        let (cr, cresp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 28.0), Sense::click());
                        let col = if cresp.hovered() { th().text } else { th().faint };
                        ui.painter().text(cr.left_center() + Vec2::new(4.0, 2.0), Align2::LEFT_CENTER, if collapsed { ic::CHEVRON_RIGHT } else { ic::CHEVRON_DOWN }, icon_font(11.0), col);
                        ui.painter().text(cr.left_center() + Vec2::new(18.0, 2.0), Align2::LEFT_CENTER, title, semibold_font(12.5), col);
                        if is_host {
                            let pr = Rect::from_center_size(cr.right_center() + Vec2::new(-10.0, 2.0), Vec2::splat(18.0));
                            let presp = ui.interact(pr, egui::Id::new(("cat-plus", voice)), Sense::click());
                            ui.painter().text(pr.center(), Align2::CENTER_CENTER, ic::PLUS, icon_font(15.0), if presp.hovered() { th().text } else { th().faint });
                            if presp.on_hover_text("Create Channel").clicked() {
                                self.new_channel = Some((String::new(), voice));
                            }
                        }
                        if cresp.clicked() {
                            if collapsed {
                                self.collapsed.remove(&voice);
                            } else {
                                self.collapsed.insert(voice);
                            }
                        }
                        let mut prev_same: Option<u32> = None;
                        for ch in channels.iter().filter(|c| c.voice == voice) {
                            let selected = match self.view {
                                View::Text(id) => !voice && id == ch.id,
                                View::Voice(id) => voice && id == ch.id,
                            };
                            let members: Vec<&UserInfo> = users.iter().filter(|u| u.voice == Some(ch.id)).collect();
                            let un = unread.get(&ch.id).copied().unwrap_or(0);
                            let mn = mentions.get(&ch.id).copied().unwrap_or(0);
                            if collapsed && !selected && members.is_empty() && un == 0 {
                                continue;
                            }
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click_and_drag());
                            let hov = resp.hovered();
                            if selected || hov {
                                ui.painter().rect_filled(rect, 4.0, if selected { th().active } else { th().hover });
                            }
                            // drag & drop: channels (admins) and people into voice channels (mods)
                            if is_host && resp.drag_started() {
                                self.drag_channel = Some(ch.id);
                            }
                            let hovered_drop = ui.ctx().pointer_hover_pos().map(|p| rect.contains(p)).unwrap_or(false);
                            let released = ui.input(|i| i.pointer.any_released());
                            if let Some(d) = self.drag_channel.filter(|d| *d != ch.id && hovered_drop && channels.iter().any(|c| c.id == *d && c.voice == voice)) {
                                let upper = ui.ctx().pointer_hover_pos().map(|p| p.y < rect.center().y).unwrap_or(false);
                                let y = if upper { rect.top() } else { rect.bottom() };
                                ui.painter().line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], Stroke::new(2.0_f32, th().accent));
                                if released {
                                    acts.push(Act::Send(C2S::PlaceChannel { id: d, after: if upper { prev_same } else { Some(ch.id) } }));
                                }
                            }
                            if voice && hovered_drop {
                                if let Some(u) = self.drag_user {
                                    ui.painter().rect_stroke(rect, 4.0, Stroke::new(2.0_f32, th().accent), egui::StrokeKind::Inside);
                                    if released {
                                        acts.push(Act::Send(C2S::MoveUser { user: u, channel: ch.id }));
                                    }
                                }
                            }
                            prev_same = Some(ch.id);
                            // unread pip on the panel edge
                            if un > 0 && !selected {
                                let x = ui.max_rect().left() - 8.0;
                                ui.painter().rect_filled(Rect::from_center_size(egui::pos2(x, rect.center().y), Vec2::new(8.0, 8.0)), 4.0, th().strong);
                            }
                            let p = ui.painter();
                            let col = if selected || un > 0 || mn > 0 { th().strong } else if hov { th().text } else { th().faint };
                            p.text(rect.left_center() + Vec2::new(10.0, 0.0), Align2::LEFT_CENTER, if voice { ic::VOLUME } else { ic::HASH }, icon_font(19.0), if selected { th().muted } else { th().faint });
                            let font = if un > 0 || selected { semibold_font(ts::CHANNEL) } else { semibold_font(ts::CHANNEL) };
                            let right_reserve = if is_host && (hov || selected) { 28.0 } else { 0.0 } + if mn > 0 { 26.0 } else { 0.0 };
                            let gal = p.layout(ch.name.clone(), font, col, rect.width() - 40.0 - right_reserve);
                            let name_w = gal.size().x;
                            p.galley(rect.left_center() + Vec2::new(36.0, -gal.size().y / 2.0), gal, col);
                            if ch.overwrites.iter().any(|o| o.target == crate::proto::Target::Everyone && o.deny & crate::proto::P_VIEW != 0) {
                                p.text(rect.left_center() + Vec2::new(40.0 + name_w, 0.0), Align2::LEFT_CENTER, "\u{e10b}", icon_font(12.0), th().faint);
                            }
                            let mut x = rect.right() - 8.0;
                            if mn > 0 {
                                let c = egui::pos2(x - 8.0, rect.center().y);
                                p.rect_filled(Rect::from_center_size(c, Vec2::new(if mn > 9 { 22.0 } else { 16.0 }, 16.0)), 8.0, RED);
                                p.text(c, Align2::CENTER_CENTER, if mn > 99 { "99+".into() } else { mn.to_string() }, bold_font(11.0), Color32::WHITE);
                                x -= 26.0;
                            }
                            if is_host && (hov || selected) {
                                let gr = Rect::from_center_size(egui::pos2(x - 8.0, rect.center().y), Vec2::splat(18.0));
                                let gresp = ui.interact(gr, egui::Id::new(("ch-gear", ch.id)), Sense::click());
                                ui.painter().text(gr.center(), Align2::CENTER_CENTER, ic::SETTINGS, icon_font(15.0), if gresp.hovered() { th().text } else { th().muted });
                                if gresp.on_hover_text("Edit Channel").clicked() {
                                    acts.push(Act::EditChannel(ch.id));
                                }
                            }
                            if resp.clicked() {
                                if voice {
                                    if my_voice != Some(ch.id) {
                                        acts.push(Act::JoinVoice(Some(ch.id)));
                                    }
                                    self.view = View::Voice(ch.id);
                                } else {
                                    self.view = View::Text(ch.id);
                                }
                            }
                            let resp = if voice && my_voice != Some(ch.id) { resp.on_hover_text("Join voice") } else { resp };
                            resp.context_menu(|ui| {
                                if !voice && menu_item(ui, ic::CHECK, "Mark As Read", th().text) {
                                    if let Some(c) = &self.client {
                                        c.session.lock().unread.remove(&ch.id);
                                    }
                                    ui.close_menu();
                                }
                                if voice && my_voice != Some(ch.id) && menu_item(ui, ic::VOLUME, "Join Voice", th().text) {
                                    acts.push(Act::JoinVoice(Some(ch.id)));
                                    ui.close_menu();
                                }
                                if menu_item(ui, ic::HASH, "Copy Channel ID", th().text) {
                                    ui.ctx().copy_text(ch.id.to_string());
                                    ui.close_menu();
                                }
                                if is_host {
                                    menu_sep(ui);
                                    if menu_item(ui, ic::SETTINGS, "Edit Channel", th().text) {
                                        acts.push(Act::EditChannel(ch.id));
                                        ui.close_menu();
                                    }
                                    if menu_item(ui, ic::TRASH, "Delete Channel", RED) {
                                        self.confirm = Some(Confirm::DeleteChannel(ch.id, ch.name.clone()));
                                        ui.close_menu();
                                    }
                                }
                            });
                            // people in this voice channel
                            for u in members {
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click_and_drag());
                                if resp.hovered() {
                                    ui.painter().rect_filled(Rect::from_min_max(r.min + Vec2::new(28.0, 0.0), r.max), 4.0, th().hover);
                                }
                                if can_move && resp.drag_started() {
                                    self.drag_user = Some(u.id);
                                }
                                let p = ui.painter();
                                let talk = speaking(u.id);
                                draw_avatar(p, r.left_center() + Vec2::new(48.0, 0.0), 24.0, u.id, u.color, &u.name, talk, None, th().panel);
                                let ncol = if talk || resp.hovered() { th().strong } else { th().muted };
                                let mut x = r.right() - 8.0;
                                let ic_font = icon_font(14.0);
                                if u.deafened || u.server_deafened {
                                    p.text(egui::pos2(x, r.center().y), Align2::RIGHT_CENTER, ic::HEADPHONE_OFF, ic_font.clone(), RED);
                                    x -= 20.0;
                                }
                                let local = self.s.local_mutes.contains(&u.name);
                                if u.muted || u.server_muted || local {
                                    // grey = muted just for you
                                    p.text(egui::pos2(x, r.center().y), Align2::RIGHT_CENTER, ic::MIC_OFF, ic_font.clone(), if u.muted || u.server_muted { RED } else { th().muted });
                                    x -= 20.0;
                                }
                                if u.camera.is_some() {
                                    p.text(egui::pos2(x, r.center().y), Align2::RIGHT_CENTER, ic::VIDEO, ic_font.clone(), th().muted);
                                    x -= 20.0;
                                }
                                if u.stream.is_some() {
                                    let w = watching.contains(&u.id);
                                    let br = Rect::from_min_max(egui::pos2(x - 36.0, r.center().y - 8.0), egui::pos2(x, r.center().y + 8.0));
                                    p.rect_filled(br, 8.0, if w { th().accent } else { RED });
                                    p.text(br.center(), Align2::CENTER_CENTER, "LIVE", bold_font(10.5), Color32::WHITE);
                                    x -= 42.0;
                                }
                                let gal = p.layout(u.name.clone(), FontId::new(14.5, FontFamily::Name("semibold".into())), ncol, (x - r.left() - 66.0).max(20.0));
                                p.galley(r.left_center() + Vec2::new(66.0, -gal.size().y / 2.0), gal, ncol);
                                if resp.clicked() {
                                    if u.stream.is_some() {
                                        if !watching.contains(&u.id) {
                                            acts.push(Act::Watch(u.id, true));
                                        }
                                        self.focused = Some(u.id);
                                        self.view = View::Voice(ch.id);
                                    } else {
                                        self.profile_card = Some((u.id, r.right_top() + Vec2::new(8.0, 0.0)));
                                    }
                                }
                                let resp = resp.on_hover_text(if u.stream.is_some() { "Watch Stream" } else { "View Profile" });
                                let u2 = (*u).clone();
                                let my_rank = me.as_ref().map(|m| m.rank()).unwrap_or(0);
                                resp.context_menu(|ui| self.user_menu(ui, &u2, my_id, my_rank, false, acts));
                            }
                        }
                        ui.add_space(14.0);
                    }
                });
            });
        });
    }

    /// Height of the floating user panel (bigger while connected to voice).
    pub(super) fn user_panel_height(&self) -> f32 {
        let in_voice = self.client.as_ref().and_then(|c| c.session.lock().me().and_then(|u| u.voice)).is_some();
        if in_voice { 52.0 + 92.0 } else { 52.0 }
    }

    /// Discord's bottom-left panel, floating over the server rail and the channel / DM list:
    /// voice connection (when in voice) and you — avatar, status, mic, headset, settings.
    pub(super) fn user_panel(&mut self, ctx: &egui::Context) {
        let mut acts: Vec<Act> = Vec::new();
        let h = self.user_panel_height();
        let screen = ctx.screen_rect();
        let w = RAIL_W + SIDEBAR_W - 16.0;
        let pos = egui::pos2(screen.left() + 8.0, screen.bottom() - h - 8.0);
        let (me, my_voice, ch_name, server_name, ping, streaming, camming) = match &self.client {
            Some(c) => {
                let ss = c.session.lock();
                let me = ss.me().cloned();
                let v = me.as_ref().and_then(|u| u.voice);
                let ch = v.and_then(|v| ss.channels.iter().find(|c| c.id == v).map(|c| c.name.clone())).unwrap_or_default();
                (me, v, ch, ss.server_name(), ss.ping_ms, c.streamer.is_some(), c.cam_streamer.is_some())
            }
            None => (None, None, String::new(), String::new(), None, false, false),
        };
        let shared = self.client.as_ref().and_then(|c| c.audio.as_ref()).map(|a| a.shared.clone());
        let talking = shared.as_ref().map(|s| s.transmitting.load(Ordering::Relaxed) && my_voice.is_some()).unwrap_or(false);
        let my_id = me.as_ref().map(|u| u.id).unwrap_or(1);
        let name = me.as_ref().map(|u| u.name.clone()).unwrap_or_else(|| self.s.nickname.clone());
        register_avatar(ctx, my_id, &name, self.s.avatar.as_deref());
        egui::Area::new(egui::Id::new("user-panel")).fixed_pos(pos).order(egui::Order::Middle).show(ctx, |ui| {
            let fill = th().dock.to_opaque().lerp_to_gamma(th().panel.to_opaque(), 0.35);
            egui::Frame::new().fill(fill).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).shadow(egui::epaint::Shadow { offset: [0, 2], blur: 10, spread: 0, color: Color32::from_black_alpha(50) }).show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                if let Some(vc) = my_voice {
                    // voice connection
                    egui::Frame::new().inner_margin(egui::Margin { left: 10, right: 8, top: 10, bottom: 8 }).show(ui, |ui| {
                        ui.set_width(w - 18.0);
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(icon(ic::SIGNAL, 15.0).color(GREEN));
                                    ui.label(bold("Voice Connected", 14.0).color(GREEN));
                                    if let Some(p) = ping {
                                        ui.label(RichText::new(format!("{p} ms")).size(11.5).color(th().faint));
                                    }
                                });
                                let dur = self.voice_since.map(|v| v.1.elapsed().as_secs()).unwrap_or(0);
                                let dur = if dur >= 3600 { format!("{}:{:02}:{:02}", dur / 3600, dur / 60 % 60, dur % 60) } else { format!("{:02}:{:02}", dur / 60, dur % 60) };
                                let l = ui.add(egui::Label::new(RichText::new(format!("{ch_name} / {server_name} · {dur}")).size(12.5).color(th().muted)).truncate().sense(Sense::click()));
                                if l.on_hover_text("Open the voice channel").clicked() {
                                    self.mode = home::Mode::Server;
                                    self.view = View::Voice(vc);
                                }
                            });
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_btn(ui, ic::PHONE_OFF, th().text, "Disconnect").clicked() {
                                    acts.push(Act::JoinVoice(None));
                                    if streaming {
                                        acts.push(Act::Stream);
                                    }
                                    if camming {
                                        acts.push(Act::Camera);
                                    }
                                }
                            });
                        });
                        ui.add_space(8.0);
                        // a clear gap so they read as two buttons
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.columns(2, |cols| {
                            let big = |ui: &mut egui::Ui, glyph: &str, on: bool, tip: &str, enabled: bool| -> egui::Response {
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
                                let bg = if on { th().accent } else if resp.hovered() && enabled { th().active.to_opaque() } else { th().hover.to_opaque() };
                                ui.painter().rect_filled(r, 6.0, bg);
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, glyph, icon_font(18.0), if on { Color32::WHITE } else if enabled { th().text } else { RED.gamma_multiply(0.8) });
                                resp.on_hover_text(tip)
                            };
                            let cam_off = self.s.camera_disabled && !camming;
                            let cam_tip = if camming { "Turn Off Camera" } else if cam_off { "Camera disabled · right-click to enable" } else { "Turn On Camera · right-click for options" };
                            let cr = big(&mut cols[0], if cam_off { ic::VIDEO_OFF } else { ic::VIDEO }, camming, cam_tip, self.ffmpeg_ok && !cam_off);
                            if cr.clicked() && self.ffmpeg_ok {
                                acts.push(Act::Camera);
                            }
                            cr.context_menu(|ui| {
                                if menu_item(ui, if self.s.camera_disabled { ic::VIDEO } else { ic::VIDEO_OFF }, if self.s.camera_disabled { "Enable Camera" } else { "Disable Camera" }, if self.s.camera_disabled { th().text } else { RED }) {
                                    self.s.camera_disabled = !self.s.camera_disabled;
                                    if self.s.camera_disabled && camming {
                                        acts.push(Act::Camera);
                                    }
                                    ui.close_menu();
                                }
                                if menu_item(ui, ic::SETTINGS, "Camera Settings", th().text) {
                                    acts.push(Act::Settings(Tab::Camera));
                                    ui.close_menu();
                                }
                            });
                            if big(&mut cols[1], ic::MONITOR_UP, streaming, if streaming { "Stop Streaming" } else { "Share Your Screen" }, self.ffmpeg_ok).clicked() && self.ffmpeg_ok {
                                acts.push(Act::Stream);
                            }
                        });
                    });
                    let r = ui.cursor();
                    ui.painter().line_segment([egui::pos2(r.left() + 8.0, r.top()), egui::pos2(r.left() + w - 8.0, r.top())], Stroke::new(1.0_f32, th().border.to_opaque()));
                }
                // you
                egui::Frame::new().inner_margin(egui::Margin { left: 6, right: 6, top: 6, bottom: 6 }).show(ui, |ui| {
                    ui.set_width(w - 12.0);
                    ui.set_height(40.0);
                    ui.horizontal_centered(|ui| {
                        // mic ▾ · headset ▾ · gear, evenly spaced and flush with the right edge
                        let who_w = (w - 12.0 - (44.0 + 44.0 + 34.0) - 2.0 * 4.0).max(80.0);
                        let (wr, wresp) = ui.allocate_exact_size(Vec2::new(who_w, 40.0), Sense::click());
                        if wresp.hovered() {
                            ui.painter().rect_filled(wr, 6.0, th().hover.to_opaque());
                        }
                        draw_avatar(ui.painter(), wr.left_center() + Vec2::new(20.0, 0.0), 32.0, my_id, self.s.color, &name, talking, Some(presence_color(self.s.presence)), fill);
                        let ng = ui.painter().layout(name.clone(), semibold_font(14.0), th().strong, who_w - 52.0);
                        ui.painter().galley(wr.left_center() + Vec2::new(44.0, -ng.size().y + 1.0), ng, th().strong);
                        let pres = ["Online", "Idle", "Do Not Disturb"][self.s.presence.min(2) as usize];
                        let sub = if self.s.status.is_empty() { pres.to_string() } else { self.s.status.clone() };
                        let sg = ui.painter().layout(sub, FontId::proportional(12.0), th().faint, who_w - 52.0);
                        ui.painter().galley(wr.left_center() + Vec2::new(44.0, 2.0), sg, th().faint);
                        let pid = egui::Id::new("status-popup");
                        if wresp.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(pid));
                        }
                        egui::popup_above_or_below_widget(ui, pid, &wresp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                            ui.set_min_width(220.0);
                            for (p, label) in [(0u8, "Online"), (1, "Idle"), (2, "Do Not Disturb")] {
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
                                if resp.hovered() {
                                    ui.painter().rect_filled(r, 4.0, th().accent);
                                }
                                ui.painter().circle_filled(r.left_center() + Vec2::new(14.0, 0.0), 5.0, presence_color(p));
                                ui.painter().text(r.left_center() + Vec2::new(28.0, 0.0), Align2::LEFT_CENTER, label, semibold_font(14.0), if resp.hovered() { Color32::WHITE } else { th().text });
                                if self.s.presence == p {
                                    ui.painter().text(r.right_center() - Vec2::new(10.0, 0.0), Align2::RIGHT_CENTER, ic::CHECK, icon_font(14.0), if resp.hovered() { Color32::WHITE } else { th().text });
                                }
                                if resp.clicked() {
                                    self.s.presence = p;
                                    if let Some(c) = &self.client {
                                        c.set_profile(&self.s);
                                    }
                                }
                            }
                            menu_sep(ui);
                            if menu_item(ui, ic::PENCIL, "Edit Profile", th().text) {
                                acts.push(Act::Settings(Tab::Profile));
                            }
                            if menu_item(ui, ic::COPY, "Copy Username", th().text) {
                                ui.ctx().copy_text(name.clone());
                            }
                        });
                        // mic / headset with device chevrons, settings
                        let dev_menu = |ui: &mut egui::Ui, input: bool, s: &mut Settings, devs: &[String]| -> bool {
                            let mut changed = false;
                            ui.label(semibold(if input { "Input Device" } else { "Output Device" }, 12.0).color(th().muted));
                            let cur = if input { &mut s.input_device } else { &mut s.output_device };
                            let mut all = vec![String::new()];
                            all.extend(devs.iter().cloned());
                            for d in all {
                                let label = if d.is_empty() { "Windows default".to_string() } else { d.clone() };
                                let on = *cur == d;
                                if menu_item(ui, if on { ic::CHECK } else { "" }, &label, th().text) {
                                    *cur = d;
                                    changed = true;
                                }
                            }
                            changed
                        };
                        let mut restart = false;
                        for kind in 0..2 {
                            let (glyph, on_red, tip) = if kind == 0 {
                                (if self.muted { ic::MIC_OFF } else { ic::MIC }, self.muted, if self.muted { "Unmute" } else { "Mute" })
                            } else {
                                (if self.deafened { ic::HEADPHONE_OFF } else { ic::HEADPHONES }, self.deafened, if self.deafened { "Undeafen" } else { "Deafen" })
                            };
                            ui.add_space(4.0);
                            let (r, _) = ui.allocate_exact_size(Vec2::new(44.0, 32.0), Sense::hover());
                            let main = Rect::from_min_max(r.min, egui::pos2(r.left() + 30.0, r.bottom()));
                            let chev = Rect::from_min_max(egui::pos2(r.left() + 30.0, r.top()), r.max);
                            let mresp = ui.interact(main, egui::Id::new(("up-btn", kind)), Sense::click());
                            let cresp = ui.interact(chev, egui::Id::new(("up-chev", kind)), Sense::click());
                            let hot = mresp.hovered() || cresp.hovered();
                            if on_red {
                                ui.painter().rect_filled(r, 6.0, RED.gamma_multiply(0.18));
                            } else if hot {
                                ui.painter().rect_filled(r, 6.0, th().hover.to_opaque());
                            }
                            ui.painter().text(main.center(), Align2::CENTER_CENTER, glyph, icon_font(18.0), if on_red { RED } else { th().text });
                            ui.painter().text(chev.center(), Align2::CENTER_CENTER, ic::CHEVRON_DOWN, icon_font(11.0), if cresp.hovered() { th().text } else { th().faint });
                            if mresp.on_hover_text(tip).clicked() {
                                acts.push(if kind == 0 { Act::ToggleMute } else { Act::ToggleDeafen });
                            }
                            let pid = egui::Id::new(("dev-menu", kind));
                            if cresp.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(pid));
                            }
                            let devs = if kind == 0 { self.in_devs.clone() } else { self.out_devs.clone() };
                            // as wide as the longest device name (within reason)
                            let longest = devs.iter().map(|d| ui.painter().layout_no_wrap(d.clone(), semibold_font(14.0), Color32::WHITE).size().x).fold(160.0f32, f32::max);
                            egui::popup_above_or_below_widget(ui, pid, &cresp, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                                ui.set_min_width((longest + 52.0).min(480.0));
                                ui.set_max_width(480.0);
                                restart |= dev_menu(ui, kind == 0, &mut self.s, &devs);
                                menu_sep(ui);
                                if menu_item(ui, ic::SETTINGS, "Voice Settings", th().text) {
                                    acts.push(Act::Settings(Tab::Voice));
                                }
                            });
                        }
                        let (gr, gresp) = ui.allocate_exact_size(Vec2::new(34.0, 32.0), Sense::click());
                        if gresp.hovered() {
                            ui.painter().rect_filled(gr, 6.0, th().hover.to_opaque());
                        }
                        ui.painter().text(gr.center(), Align2::CENTER_CENTER, ic::SETTINGS, icon_font(18.0), th().text);
                        if gresp.on_hover_text("User Settings").clicked() {
                            acts.push(Act::Settings(Tab::Profile));
                        }
                        if restart {
                            let s = self.s.clone();
                            if let Some(c) = &mut self.client {
                                c.restart_audio(&s);
                                c.set_state(self.muted, self.deafened);
                            }
                        }
                    });
                });
            });
        });
        self.apply(acts);
    }

    pub(super) fn end_drags(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_released()) {
            self.drag_channel = None;
            self.drag_user = None;
        }
        let label = self.drag_channel.map(|_| "Move channel").or(self.drag_user.map(|_| "Move to voice channel"));
        if let (Some(l), Some(p)) = (label, ctx.pointer_hover_pos()) {
            ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("drag"))).text(p + Vec2::new(14.0, 4.0), Align2::LEFT_TOP, l, FontId::proportional(12.5), th().strong);
        }
    }

    /// Height taken by the waiting-files tray, so the chat makes room for it.
    fn pending_h(&self) -> f32 {
        if self.pending.is_empty() { 0.0 } else { 118.0 }
    }

    /// Files dropped, pasted or attached wait here until you press Send.
    fn pending_tray(&mut self, ui: &mut egui::Ui) {
        if self.pending.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let mut remove = None;
        egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                for (i, p) in self.pending.iter().enumerate() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(96.0, 80.0), Sense::hover());
                    ui.painter().rect_filled(r, 6.0, th().dock);
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let kind = if p.is_dir() { "folder" } else { crate::files::kind(&name) };
                    let mut drawn = false;
                    if kind == "image" {
                        if let media::Media::Image { frames, size, .. } = self.media.get(&ctx, media::id_of(&p.to_string_lossy()), p, "image") {
                            let s = Vec2::new(size[0] as f32, size[1] as f32);
                            let k = (r.width() / s.x).max(r.height() / s.y);
                            let uv_w = (r.width() / (s.x * k)).min(1.0);
                            let uv_h = (r.height() / (s.y * k)).min(1.0);
                            let uv = Rect::from_center_size(egui::pos2(0.5, 0.5), Vec2::new(uv_w, uv_h));
                            ui.painter().add(egui::epaint::RectShape::filled(r, 6.0, Color32::WHITE).with_texture(frames[0].0.id(), uv));
                            drawn = true;
                        }
                    }
                    if !drawn {
                        let g = match kind {
                            "video" => ic::MONITOR,
                            "folder" => ic::FILE,
                            _ => ic::FILE,
                        };
                        ui.painter().text(r.center() - Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, g, FontId::new(24.0, FontFamily::Name("icons".into())), th().accent);
                        let short: String = name.chars().take(14).collect();
                        ui.painter().text(r.center() + Vec2::new(0.0, 18.0), Align2::CENTER_CENTER, short, FontId::proportional(11.0), th().muted);
                    }
                    let x = Rect::from_center_size(r.right_top() + Vec2::new(-10.0, 10.0), Vec2::splat(18.0));
                    let xr = ui.interact(x, egui::Id::new(("pend-x", i)), Sense::click());
                    ui.painter().circle_filled(x.center(), 9.0, if xr.hovered() { RED } else { Color32::from_black_alpha(180) });
                    ui.painter().text(x.center(), Align2::CENTER_CENTER, ic::X, FontId::new(11.0, FontFamily::Name("icons".into())), Color32::WHITE);
                    if xr.on_hover_text(format!("Don't send {name}")).clicked() {
                        remove = Some(i);
                    }
                }
            });
            ui.label(RichText::new(format!("{} ready — press Enter to send (add a message if you like) · Esc removes them", if self.pending.len() == 1 { "1 file".to_string() } else { format!("{} files", self.pending.len()) })).size(11.5).color(th().faint));
        });
        if let Some(i) = remove {
            self.pending.remove(i);
        }
    }

    // ---------------- right member list ----------------

    fn member_list(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let mut users: Vec<UserInfo> = ss.users.values().cloned().collect();
        let channels = ss.channels.clone();
        let roles = ss.server.roles.clone();
        let server_name = ss.server_name();
        let my_rank = ss.me().map(|m| m.rank()).unwrap_or(0);
        let my_id = ss.my_id;
        drop(ss);
        users.sort_by_key(|u| u.name.to_lowercase());
        let shared = c.audio.as_ref().map(|a| a.shared.clone());
        // people met here before who aren't connected now
        let online_uids: HashSet<String> = users.iter().map(|u| u.uid.clone()).collect();
        let mut offline: Vec<crate::peer::Contact> = self.peer.contacts.lock().values().filter(|k| k.servers.contains(&server_name) && !online_uids.contains(&k.profile.uid)).cloned().collect();
        offline.sort_by_key(|k| k.profile.name.to_lowercase());
        // groups: custom roles first (a member shows under their first role), then rank tiers
        let mut groups: Vec<(String, Color32, Vec<&UserInfo>)> = Vec::new();
        let mut placed: HashSet<u16> = HashSet::new();
        for r in &roles {
            let g: Vec<&UserInfo> = users.iter().filter(|u| !placed.contains(&u.id) && u.roles.first() == Some(&r.id)).collect();
            if !g.is_empty() {
                g.iter().for_each(|u| {
                    placed.insert(u.id);
                });
                groups.push((r.name.clone(), rgb(r.color), g));
            }
        }
        for (title, rank) in [("Host", 3u8), ("Admins", 2), ("Moderators", 1), ("Online", 0)] {
            let g: Vec<&UserInfo> = users.iter().filter(|u| !placed.contains(&u.id) && u.rank() == rank).collect();
            if !g.is_empty() {
                groups.push((title.to_string(), th().faint, g));
            }
        }
        let mut acts: Vec<Act> = Vec::new();
        egui::SidePanel::right("members").exact_width(SIDEBAR_W).resizable(false).frame(egui::Frame::new().fill(th().panel).inner_margin(egui::Margin { left: 8, right: 8, top: 0, bottom: 8 })).show_separator_line(false).show(ctx, |ui| {
            egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (title, tcol, group) in &groups {
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(semibold(format!("{title} — {}", group.len()), 12.5).color(if *tcol == th().faint { th().faint } else { tcol.lerp_to_gamma(th().faint, 0.2) }));
                    });
                    ui.add_space(2.0);
                    for u in group {
                        let speaking = shared.as_ref().map(|s| s.is_speaking(u.id)).unwrap_or(false);
                        let role_col = u.roles.iter().filter_map(|r| roles.iter().find(|x| x.id == *r)).next().map(|r| rgb(r.color));
                        let name_col = role_col.unwrap_or_else(|| user_color(u.id, u.color).lerp_to_gamma(Color32::WHITE, 0.35));
                        let (sub, sub_icon, sub_col) = if u.stream.is_some() {
                            ("Streaming".to_string(), Some(ic::MONITOR_UP), RED)
                        } else if let Some(v) = u.voice {
                            (channels.iter().find(|c| c.id == v).map(|c| c.name.clone()).unwrap_or_else(|| "In voice".into()), Some(ic::VOLUME), GREEN)
                        } else {
                            (u.status.clone(), None, th().faint)
                        };
                        let sel = self.profile_card.map(|p| p.0) == Some(u.id);
                        let resp = member_row(ui, u.id, u.color, &u.name, u.presence, name_col, &sub, sub_icon, sub_col, speaking, u.host, false, sel);
                        if resp.clicked() {
                            self.profile_card = Some((u.id, egui::pos2(resp.rect.left() - 316.0, resp.rect.top())));
                        }
                        let u2 = (*u).clone();
                        resp.context_menu(|ui| self.user_menu(ui, &u2, my_id, my_rank, false, &mut acts));
                    }
                }
                if !offline.is_empty() {
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(semibold(format!("Offline — {}", offline.len()), 12.5).color(th().faint));
                    });
                    ui.add_space(2.0);
                    for k in &offline {
                        let id = (media::id_of(&k.profile.uid) % 997) as u16 + 2000;
                        register_avatar(ctx, id, &k.profile.name, k.profile.avatar.as_deref());
                        let resp = member_row(ui, id, k.profile.color, &k.profile.name, 0, th().faint, "", None, th().faint, false, false, true, false);
                        if resp.on_hover_text("Offline · click to message").clicked() {
                            self.mode = home::Mode::Home;
                            self.dm_open = Some(k.profile.uid.clone());
                        }
                    }
                }
                ui.add_space(8.0);
            });
        });
        self.apply(acts);
    }

    /// Right-click menu for a person (member list, voice channel, chat avatar).
    fn user_menu(&mut self, ui: &mut egui::Ui, u: &UserInfo, my_id: u16, my_rank: u8, from_card: bool, acts: &mut Vec<Act>) {
        ui.set_min_width(220.0);
        if !from_card && menu_item(ui, ic::USER, "Profile", th().text) {
            self.profile_card = Some((u.id, ui.ctx().pointer_hover_pos().unwrap_or_default()));
            ui.close_menu();
        }
        if u.id != my_id {
            if menu_item(ui, ic::AT, "Mention", th().text) {
                self.chat_input.push_str(&format!("@{} ", u.name));
                self.focus_composer = true;
                ui.close_menu();
            }
            if !u.uid.is_empty() && menu_item(ui, ic::MESSAGE, "Message", th().text) {
                self.mode = home::Mode::Home;
                self.dm_open = Some(u.uid.clone());
                ui.close_menu();
            }
            if u.stream.is_some() && menu_item(ui, ic::MONITOR, "Watch Stream", th().text) {
                acts.push(Act::Watch(u.id, true));
                if let Some(v) = u.voice {
                    self.view = View::Voice(v);
                }
                ui.close_menu();
            }
            menu_sep(ui);
            let muted_me = self.s.local_mutes.contains(&u.name);
            if menu_item(ui, if muted_me { ic::CHECK } else { "" }, "Mute", th().text) {
                if muted_me {
                    self.s.local_mutes.retain(|n| n != &u.name);
                } else {
                    self.s.local_mutes.push(u.name.clone());
                }
            }
            if my_rank >= 1 && u.rank() < my_rank {
                if menu_item(ui, if u.server_muted { ic::CHECK } else { "" }, "Server Mute", RED) {
                    acts.push(Act::Send(C2S::ServerMute { user: u.id, mute: !u.server_muted, deafen: u.server_deafened }));
                }
                if menu_item(ui, if u.server_deafened { ic::CHECK } else { "" }, "Server Deafen", RED) {
                    acts.push(Act::Send(C2S::ServerMute { user: u.id, mute: u.server_muted, deafen: !u.server_deafened }));
                }
            }
            menu_sep(ui);
            ui.label(semibold("User Volume", 12.0).color(th().muted));
            let v = self.s.user_volumes.entry(u.name.clone()).or_insert(1.0);
            ui.add(egui::Slider::new(v, 0.0..=4.0).show_value(true).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
            if u.stream.is_some() {
                ui.label(semibold("Stream Volume", 12.0).color(th().muted));
                let v = self.s.stream_volumes.entry(u.name.clone()).or_insert(1.0);
                ui.add(egui::Slider::new(v, 0.0..=8.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
            }
            if my_rank >= 2 && u.rank() < my_rank {
                menu_sep(ui);
                ui.label(semibold("Role", 12.0).color(th().muted));
                for (r, label) in [(0u8, "Member"), (1, "Moderator"), (2, "Admin")] {
                    if r < my_rank && menu_item(ui, if u.role == r { ic::CHECK } else { "" }, label, th().text) {
                        acts.push(Act::Send(C2S::SetRole { user: u.id, role: r }));
                        ui.close_menu();
                    }
                }
            }
            if my_rank >= 1 && u.rank() < my_rank {
                menu_sep(ui);
                if menu_item(ui, ic::LOG_OUT, &format!("Kick {}", u.name), RED) {
                    acts.push(Act::Send(C2S::Kick(u.id)));
                    ui.close_menu();
                }
            }
        }
        menu_sep(ui);
        if menu_item(ui, ic::COPY, "Copy Username", th().text) {
            ui.ctx().copy_text(u.name.clone());
            ui.close_menu();
        }
    }

    fn profile_popup(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let Some((uid, pos)) = self.profile_card else { return };
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let Some(u) = ss.users.get(&uid).cloned() else {
            drop(ss);
            self.profile_card = None;
            return;
        };
        let my_id = ss.my_id;
        let my_rank = ss.me().map(|m| m.rank()).unwrap_or(0);
        let roles: Vec<crate::proto::Role> = ss.server.roles.iter().filter(|r| u.roles.contains(&r.id)).cloned().collect();
        drop(ss);
        let screen = ctx.screen_rect();
        let pos = egui::pos2(pos.x.clamp(8.0, screen.right() - 316.0), pos.y.clamp(8.0, (screen.bottom() - 470.0).max(8.0)));
        let key = egui::Id::new("profile-dm");
        let area = egui::Area::new(egui::Id::new("profile-card")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
            profile_card_ext(ui, &u, &roles, |ui| {
                if u.id != my_id && !u.uid.is_empty() {
                    ui.add_space(10.0);
                    let mut text: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
                    let r = egui::Frame::new().fill(th().dock.to_opaque()).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
                        ui.add(egui::TextEdit::singleline(&mut text).hint_text(format!("Message @{}", u.name)).frame(false).desired_width(f32::INFINITY))
                    });
                    let r = r.inner;
                    ui.data_mut(|d| d.insert_temp(key, text.clone()));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !text.trim().is_empty() {
                        match self.peer.send(&u.uid, text.trim().to_string(), None) {
                            Ok(()) => self.toast("Message sent", &format!("to {}", u.name), th().accent),
                            Err(e) => self.toast("Couldn't send", &e, RED),
                        }
                        ui.data_mut(|d| d.remove::<String>(key));
                        self.profile_card = None;
                    }
                }
            });
            if u.id != my_id {
                // "…" menu: the same actions as right-clicking them
                let r = Rect::from_min_size(pos + Vec2::new(300.0 - 40.0, 10.0), Vec2::splat(30.0));
                let resp = ui.interact(r, egui::Id::new("profile-more"), Sense::click());
                ui.painter().circle_filled(r.center(), 15.0, Color32::from_black_alpha(if resp.hovered() { 200 } else { 140 }));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, ic::MORE, icon_font(16.0), Color32::WHITE);
                resp.context_menu(|ui| self.user_menu(ui, &u, my_id, my_rank, true, acts));
                if resp.clicked() {
                    // left click opens the same menu
                    ui.ctx().memory_mut(|m| m.open_popup(egui::Id::new("profile-more-menu")));
                }
                egui::popup_below_widget(ui, egui::Id::new("profile-more-menu"), &resp, egui::PopupCloseBehavior::CloseOnClick, |ui| self.user_menu(ui, &u, my_id, my_rank, true, acts));
            }
        });
        // ignore the click that opened the card (same pass), close on any later click outside or Esc
        let okey = egui::Id::new("profile-card-opened");
        let pass = ctx.cumulative_pass_nr();
        let opened: Option<(u16, u64)> = ctx.data(|d| d.get_temp(okey));
        let fresh = match opened {
            Some((u, p)) if u == uid => p == pass,
            _ => {
                ctx.data_mut(|d| d.insert_temp(okey, (uid, pass)));
                true
            }
        };
        let in_popup = ctx.memory(|m| m.any_popup_open());
        let inside = ctx.pointer_interact_pos().map(|p| area.response.rect.contains(p)).unwrap_or(false);
        let outside_click = ctx.input(|i| i.pointer.any_pressed()) && !inside && !in_popup;
        if (!fresh && outside_click) || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.profile_card = None;
            ctx.data_mut(|d| d.remove::<(u16, u64)>(okey));
        }
    }

    // ---------------- text channel ----------------

    fn text_view(&mut self, ctx: &egui::Context, cid: u32, acts: &mut Vec<Act>) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let channel = ss.channels.iter().find(|c| c.id == cid).cloned();
        let ch_name = channel.as_ref().map(|c| c.name.clone()).unwrap_or_default();
        let topic = channel.as_ref().map(|c| c.topic.clone()).unwrap_or_default();
        let msgs: Vec<Message> = ss.messages.get(&cid).cloned().unwrap_or_default();
        let my_id = ss.my_id;
        let mine_flags: Vec<bool> = msgs.iter().map(|m| ss.mine(m)).collect();
        let users: HashMap<u16, UserInfo> = ss.users.iter().map(|(k, v)| (*k, v.clone())).collect();
        let me_name = ss.me().map(|u| u.name.to_lowercase()).unwrap_or_default();
        let i_mod = ss.me().map(|u| u.can_moderate()).unwrap_or(false);
        let can_send = channel.as_ref().zip(ss.me()).map(|(ch, u)| crate::proto::channel_perms(u, ch) & crate::proto::P_SEND != 0 || ch.overwrites.is_empty()).unwrap_or(true);
        let typing: Vec<String> = ss.typing.keys().filter(|(ch, u)| *ch == cid && *u != my_id).filter_map(|(_, u)| ss.users.get(u).map(|u| u.name.clone())).collect();
        drop(ss);
        let files = c.files.clone();
        let compact = self.s.compact;
        let pins: Vec<&Message> = msgs.iter().filter(|m| m.pinned).collect();
        let (all_users, all_channels, server_name): (Vec<UserInfo>, Vec<Channel>, String) = {
            let ss = c.session.lock();
            let mut u: Vec<UserInfo> = ss.users.values().cloned().collect();
            u.sort_by_key(|x| x.name.to_lowercase());
            (u, ss.channels.clone(), ss.server_name())
        };
        let mut link_act: Option<chat::LinkAct> = None;

        egui::CentralPanel::default().frame(egui::Frame::new().fill(th().bg)).show(ctx, |ui| {
            // header: exactly 48 px like the sidebar's, so their bottom lines meet
            let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());
            ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
            let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(hr.min + Vec2::new(16.0, 0.0), hr.max - Vec2::new(8.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            {
                let ui = &mut hui;
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(icon(ic::HASH, 22.0).color(th().faint));
                ui.label(bold(&ch_name, ts::HEADER).color(th().strong));
                let right_w = 220.0 + 3.0 * 34.0;
                if !topic.is_empty() {
                    let (d, _) = ui.allocate_exact_size(Vec2::new(1.0, 24.0), Sense::hover());
                    ui.painter().rect_filled(d, 0.0, th().active);
                    let w = (ui.available_width() - right_w).max(40.0);
                    ui.add_sized([w, 20.0], egui::Label::new(RichText::new(&topic).size(14.0).color(th().muted)).truncate());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    self.search_box(ui, &all_users, &all_channels, &server_name);
                    ui.add_space(8.0);
                    if icon_btn(ui, ic::USERS, if self.s.show_members { th().strong } else { th().muted }, if self.s.show_members { "Hide Member List" } else { "Show Member List" }).clicked() {
                        self.s.show_members = !self.s.show_members;
                    }
                    let pin_col = if self.show_pins { th().strong } else { th().muted };
                    if icon_btn(ui, ic::PIN, pin_col, &format!("Pinned Messages ({})", pins.len())).clicked() {
                        self.show_pins = !self.show_pins;
                    }
                });
            }

            // pins drawer (search results have their own panel on the right)
            if self.show_pins {
                egui::Frame::new().fill(th().panel).inner_margin(egui::Margin::symmetric(16, 8)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let list: Vec<&Message> = pins.clone();
                    ui.horizontal(|ui| {
                        ui.label(semibold(format!("PINNED · {}", list.len()), 11.5).color(th().faint));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                self.msg_search = None;
                                self.show_pins = false;
                            }
                        });
                    });
                    egui::ScrollArea::vertical().drag_to_scroll(false).id_salt("results").max_height(200.0).show(ui, |ui| {
                        for m in list.iter().rev().take(100) {
                            let preview: String = if m.text.is_empty() { m.file.as_ref().map(|f| format!("📎 {}", f.name)).unwrap_or_default() } else { m.text.chars().take(140).collect() };
                            let r = ui.add(egui::Button::new(RichText::new(format!("{} · {}  —  {preview}", m.name, full_time(m.ts, self.s.clock24))).size(12.5).color(th().text)).frame(false));
                            if r.on_hover_text("Jump to message").clicked() {
                                self.jump_to = Some(m.id);
                            }
                        }
                        if list.is_empty() {
                            ui.label(RichText::new("No pinned messages yet — right-click a message to pin it.").color(th().muted));
                        }
                    });
                });
                ui.add(egui::Separator::default().spacing(0.0));
            }

            let composer_h = 64.0 + if self.reply_to.is_some() || self.editing.is_some() { 30.0 } else { 0.0 } + self.chat_input.matches('\n').count().min(6) as f32 * 19.0;
            // only the newest messages are laid out; scrolling to the top loads older ones
            let win_key = egui::Id::new(("chat-window", cid));
            // (window, grew last frame from (offset, height), offset to restore this frame)
            type Win = (usize, Option<(f32, f32)>, Option<f32>);
            let (mut window, keep, fix): Win = ctx.data(|d| d.get_temp(win_key)).unwrap_or((80, None, None));
            if let Some(j) = self.jump_to {
                if let Some(pos) = msgs.iter().position(|m| m.id == j) {
                    window = window.max(msgs.len() - pos + 20);
                }
            }
            let start = msgs.len().saturating_sub(window);
            let mut sa = egui::ScrollArea::vertical().drag_to_scroll(false).max_height(ui.available_height() - composer_h - self.pending_h()).auto_shrink([false, false]).stick_to_bottom(self.jump_to.is_none());
            if self.jump_to.is_some() {
                sa = sa.animated(true);
            }
            if let Some(o) = fix {
                // older messages were added above: stay on the same message
                sa = sa.vertical_scroll_offset(o);
            }
            let go_bottom = std::mem::take(&mut self.scroll_bottom);
            let out = sa.show(ui, |ui| {
                ui.add_space(16.0);
                if start == 0 && msgs.len() < 300 {
                    ui.horizontal(|ui| {
                        ui.add_space(20.0);
                        ui.vertical(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 32.0, th().active);
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, ic::HASH, FontId::new(32.0, FontFamily::Name("icons".into())), Color32::WHITE);
                            ui.add_space(8.0);
                            ui.label(semibold(format!("Welcome to #{ch_name}!"), 26.0).color(th().strong));
                            ui.label(RichText::new(format!("This is the start of #{ch_name}. The host keeps this chat, so it's still here next time.")).color(th().muted));
                        });
                    });
                }
                // compact (Discord's): no avatars, time in a narrow gutter, name inline with the text
                let avatar_sz = if compact { 44.0 } else { 40.0 };
                ui.spacing_mut().interact_size.y = 0.0;
                ui.spacing_mut().item_spacing.y = 1.0;
                let off = local_offset_secs();
                let new_from = self.new_line.filter(|n| n.0 == cid).map(|n| n.1);
                {
                    let hk = egui::Id::new("msg-hover");
                    let held: Option<u64> = ctx.data(|d| d.get_temp(hk));
                    if held.map(|h| !msgs.iter().any(|m| m.id == h)).unwrap_or(true) {
                        ctx.data_mut(|d| d.insert_temp(hk.with("tb"), false));
                    }
                }
                let mut toolbar_drawn = false;
                let mut prev: Option<&Message> = start.checked_sub(1).map(|i| &msgs[i]);
                let author_key = |m: &Message| if m.uid.is_empty() { format!("#{}", m.from) } else { m.uid.clone() };
                // people who aren't connected now: their last known picture from contacts
                let offline_ids: HashMap<String, u16> = {
                    let contacts = self.peer.contacts.lock();
                    let mut map = HashMap::new();
                    for m in msgs.iter().skip(start) {
                        if m.uid.is_empty() || map.contains_key(&m.uid) || users.get(&m.from).map(|u| u.uid == m.uid).unwrap_or(false) {
                            continue;
                        }
                        let id = (media::id_of(&m.uid) % 997) as u16 + 3000;
                        if let Some(c) = contacts.get(&m.uid) {
                            register_avatar(ctx, id, &m.name, c.profile.avatar.as_deref());
                        }
                        map.insert(m.uid.clone(), id);
                    }
                    map
                };
                for (mi, m) in msgs.iter().enumerate().skip(start) {
                    let mine = mine_flags[mi];
                    let day = (m.ts as i64 + off).div_euclid(86_400);
                    let new_day = prev.map(|p| (p.ts as i64 + off).div_euclid(86_400) != day).unwrap_or(true);
                    if new_day {
                        const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
                        let (y, mo, d) = days_to_ymd(day);
                        let label = format!("{d} {} {y}", MONTHS[(mo - 1) as usize]);
                        ui.add_space(14.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::hover());
                        let p = ui.painter();
                        let gal = p.layout_no_wrap(label.clone(), FontId::new(11.5, FontFamily::Name("semibold".into())), th().faint);
                        let gw = gal.size().x / 2.0 + 10.0;
                        let y_mid = r.center().y;
                        p.line_segment([egui::pos2(r.left() + 16.0, y_mid), egui::pos2(r.center().x - gw, y_mid)], Stroke::new(1.0_f32, th().border));
                        p.line_segment([egui::pos2(r.center().x + gw, y_mid), egui::pos2(r.right() - 16.0, y_mid)], Stroke::new(1.0_f32, th().border));
                        p.galley(r.center() - gal.size() / 2.0, gal, th().faint);
                    }
                    if new_from == Some(m.id) {
                        ui.add_space(8.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::hover());
                        let p = ui.painter();
                        p.line_segment([egui::pos2(r.left() + 16.0, r.center().y), egui::pos2(r.right() - 56.0, r.center().y)], Stroke::new(1.0_f32, RED));
                        let tag = Rect::from_min_size(egui::pos2(r.right() - 52.0, r.center().y - 8.0), Vec2::new(40.0, 16.0));
                        p.rect_filled(tag, 4.0, RED);
                        p.text(tag.center(), Align2::CENTER_CENTER, "NEW", FontId::new(10.0, FontFamily::Name("semibold".into())), Color32::WHITE);
                    }
                    let grouped = !compact && !new_day && new_from != Some(m.id) && prev.map(|p| author_key(p) == author_key(m) && m.ts.saturating_sub(p.ts) < 420 && m.reply_to.is_none()).unwrap_or(false);
                    prev = Some(m);
                    let author = users.get(&m.from).filter(|u| m.uid.is_empty() || u.uid == m.uid);
                    let color = author.map(|u| u.color).unwrap_or(m.color);
                    let cid_for_color = match (author, offline_ids.get(&m.uid)) {
                        (Some(_), _) => m.from,
                        (None, Some(id)) => *id,
                        (None, None) => if m.from == 0 { (media::id_of(&m.uid) % 997) as u16 } else { m.from },
                    };
                    let name_col = user_color(cid_for_color, color).lerp_to_gamma(Color32::WHITE, 0.25);
                    let mentioned = !me_name.is_empty() && !mine && (m.text.to_lowercase().contains(&format!("@{me_name}")) || m.text.contains("@everyone") || m.text.contains("@here"));
                    // the gap between groups stays outside the hover / mention background
                    if !grouped {
                        ui.add_space(if compact { 2.0 } else { 14.0 });
                    }
                    let top = ui.cursor().top() - 3.0;
                    let full = ui.max_rect();
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    if let Some(rid) = m.reply_to {
                        let r = msgs.iter().find(|x| x.id == rid);
                        let line = ui.horizontal(|ui| {
                            ui.add_space(16.0 + avatar_sz / 2.0);
                            ui.label(icon(ic::REPLY, 12.0).color(th().faint));
                            match r {
                                Some(r) => {
                                    ui.label(semibold(format!("@{}", r.name), 12.0).color(th().muted));
                                    let t: String = r.text.replace('\n', " ").chars().take(90).collect();
                                    if chat::one_line(ui, &t, 13.0, th().muted).on_hover_text("Jump to message").clicked() {
                                        self.jump_to = Some(rid);
                                    }
                                }
                                None => {
                                    ui.label(RichText::new("original message isn't loaded or was deleted").size(12.0).italics().color(th().faint));
                                }
                            }
                        });
                        // the whole line (arrow, name, text) jumps to the original
                        if r.is_some() {
                            let hit = Rect::from_min_max(line.response.rect.min + Vec2::new(16.0 + avatar_sz / 2.0 - 4.0, -2.0), egui::pos2(line.response.rect.right().min(line.response.rect.left() + 760.0), line.response.rect.bottom() + 2.0));
                            let jr = ui.interact(hit, egui::Id::new(("reply-jump", m.id)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Jump to message");
                            if jr.hovered() {
                                ui.painter().rect_filled(hit, 4.0, th().hover.gamma_multiply(0.6));
                            }
                            if jr.clicked() {
                                self.jump_to = Some(rid);
                            }
                        }
                    }
                    ui.horizontal_top(|ui| {
                        ui.add_space(16.0);
                        if compact {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(avatar_sz, 20.0), Sense::hover());
                            ui.painter().text(r.right_center() - Vec2::new(2.0, 0.0), Align2::RIGHT_CENTER, clock(m.ts, self.s.clock24), FontId::proportional(11.0), th().faint);
                            ui.add_space(6.0);
                            let (ar, aresp) = ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::click());
                            draw_avatar(ui.painter(), ar.center(), 20.0, cid_for_color, color, &m.name, false, None, th().bg);
                            if aresp.clicked() && author.is_some() {
                                self.profile_card = Some((m.from, ar.right_top() + Vec2::new(8.0, 0.0)));
                            }
                        } else if grouped {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(avatar_sz, 18.0), Sense::hover());
                            if ui.rect_contains_pointer(Rect::from_x_y_ranges(full.x_range(), r.y_range())) {
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, clock(m.ts, self.s.clock24), FontId::proportional(10.0), th().faint);
                            }
                        } else {
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(avatar_sz), Sense::click());
                            draw_avatar(ui.painter(), r.center(), avatar_sz, cid_for_color, color, &m.name, false, None, th().bg);
                            if resp.clicked() && author.is_some() {
                                self.profile_card = Some((m.from, r.right_top() + Vec2::new(8.0, 0.0)));
                            }
                        }
                        ui.add_space(if compact { 8.0 } else { 12.0 });
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 20.0).min(900.0));
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if !grouped && !compact {
                                ui.horizontal(|ui| {
                                    let n = ui.add(egui::Label::new(semibold(&m.name, 15.5).color(name_col)).selectable(false).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if n.clicked() && author.is_some() {
                                        self.profile_card = Some((m.from, n.rect.right_top() + Vec2::new(8.0, 0.0)));
                                    }
                                    ui.label(RichText::new(when(m.ts, &self.s)).size(11.5).color(th().faint)).on_hover_text(full_time(m.ts, self.s.clock24));
                                    if m.pinned {
                                        ui.label(RichText::new("📌").size(11.0)).on_hover_text("Pinned");
                                    }
                                });
                            }
                            if let Some(f) = &m.file {
                                if compact {
                                    ui.label(semibold(&m.name, ts::BODY).color(name_col));
                                }
                                self.attachment(ui, f, mine, &files, acts);
                            } else {
                                if compact {
                                    chat::rich_text_named(ui, Some((&m.name, name_col)), &m.text, &me_name, m.edited);
                                } else {
                                    chat::rich_text(ui, &m.text, &me_name, m.edited);
                                }
                                if self.s.link_previews {
                                    let w = (ui.available_width() - 20.0).min(560.0);
                                    for url in crate::preview::links(&m.text) {
                                        if let Some(a) = chat::link_preview(ui, &url, &mut self.media, w) {
                                            link_act = Some(a);
                                        }
                                    }
                                }
                            }
                            if !m.reactions.is_empty() {
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                                    for (e, us) in &m.reactions {
                                        let who: Vec<String> = us.iter().filter_map(|u| users.get(u).map(|u| u.name.clone())).collect();
                                        if reaction_pill(ui, e, us.len(), us.contains(&my_id)).on_hover_text(who.join(", ")).clicked() {
                                            acts.push(Act::Send(C2S::React { id: m.id, emoji: e.clone() }));
                                            emoji::remember(&mut self.s.emoji_recent, e);
                                        }
                                    }
                                    // Discord's trailing "add reaction" pill, shown while the message is hovered
                                    let hot = ctx.data(|d| d.get_temp::<u64>(egui::Id::new("msg-hover"))) == Some(m.id);
                                    let (r, resp) = ui.allocate_exact_size(Vec2::new(32.0, 26.0), Sense::click());
                                    if hot || resp.hovered() {
                                    ui.painter().rect_filled(r, 8.0, if resp.hovered() { th().active.to_opaque() } else { th().panel.to_opaque() });
                                    ui.painter().text(r.center(), Align2::CENTER_CENTER, ic::SMILE_PLUS, icon_font(15.0), if resp.hovered() { th().text } else { th().faint });
                                    if resp.on_hover_text("Add Reaction").clicked() {
                                        self.emoji_open = Some(emoji::Target::React(m.id));
                                    }
                                    }
                                });
                            }
                        });
                    });
                    ui.add_space(3.0);
                    let rect = Rect::from_x_y_ranges(full.x_range(), top..=ui.cursor().top());
                    if self.jump_to == Some(m.id) {
                        ui.scroll_to_rect(rect, Some(egui::Align::Center));
                        self.jump_to = None;
                        ctx.data_mut(|d| d.insert_temp(egui::Id::new("flash-msg"), (m.id, Instant::now())));
                    }
                    let flash = ctx.data(|d| d.get_temp::<(u64, Instant)>(egui::Id::new("flash-msg"))).filter(|(id, t)| *id == m.id && t.elapsed().as_secs_f32() < 1.6).is_some();
                    // hover: the toolbar floats above the message, so once the pointer is on it keep
                    // the message it belongs to (it overlaps the one above)
                    let hover_key = egui::Id::new("msg-hover");
                    let (held, on_toolbar): (Option<u64>, bool) = ctx.data(|d| (d.get_temp(hover_key), d.get_temp(hover_key.with("tb")).unwrap_or(false)));
                    let over = ui.rect_contains_pointer(rect) && self.profile_card.is_none() && self.msg_menu.is_none();
                    if over && !on_toolbar {
                        ctx.data_mut(|d| d.insert_temp(hover_key, m.id));
                    }
                    let forced = self.ui_state_hover == Some(m.id);
                    let menu_for_me = self.msg_menu.map(|x| x.0) == Some(m.id);
                    let hovered = (over && !on_toolbar) || (on_toolbar && held == Some(m.id)) || forced || menu_for_me;
                    // tints are mixed into the background colour itself: egui blends faint
                    // translucent fills much brighter than they look on paper
                    let amber = Color32::from_rgb(0xf0, 0xb2, 0x32);
                    let base = th().bg;
                    let hover_bg = base.lerp_to_gamma(if th().dark { Color32::BLACK } else { Color32::from_gray(120) }, if th().dark { 0.07 } else { 0.05 });
                    let bg = if flash { base.lerp_to_gamma(th().accent, 0.18) } else if mentioned { base.lerp_to_gamma(amber, if hovered { 0.11 } else { 0.08 }) } else if hovered { hover_bg } else { Color32::TRANSPARENT };
                    if flash {
                        ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    }
                    ui.painter().set(bg_idx, egui::Shape::rect_filled(rect, 0.0, bg));
                    if mentioned {
                        ui.painter().rect_filled(Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())), 0.0, amber);
                    }
                    // right-click anywhere on a message: its menu
                    if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect) {
                        self.msg_menu = ctx.pointer_interact_pos().map(|p| (m.id, p));
                    }
                    let picker_open = self.emoji_open == Some(emoji::Target::React(m.id));
                    if (hovered && !menu_for_me) || picker_open {
                        // Discord's hover bar: 3 quick reactions | react, reply, forward, more
                        let quick = emoji::quick(&self.s.emoji_recent, 3);
                        let n = quick.len() as f32 + 4.0;
                        let size = Vec2::new(n * 32.0 + 8.0 + 9.0, 36.0);
                        let clip = ui.clip_rect();
                        let y = (rect.top() - 18.0).max(clip.top() + 4.0);
                        let tb_pos = egui::pos2(rect.right() - 20.0 - size.x, y);
                        let mut react_btn: Option<Rect> = None;
                        toolbar_drawn = true;
                        let area = egui::Area::new(egui::Id::new("msg-toolbar")).fixed_pos(tb_pos).order(egui::Order::Foreground).fade_in(false).show(ctx, |ui| {
                            egui::Frame::new().fill(th().card.to_opaque()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).inner_margin(2.0).shadow(egui::epaint::Shadow { offset: [0, 2], blur: 8, spread: 0, color: Color32::from_black_alpha(60) }).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    for e in &quick {
                                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
                                        if resp.hovered() {
                                            ui.painter().rect_filled(r, 6.0, th().active.to_opaque());
                                        }
                                        emoji::paint(ui, Rect::from_center_size(r.center(), Vec2::splat(if resp.hovered() { 22.0 } else { 20.0 })), e);
                                        if resp.on_hover_text(emoji::def(e).map(|d| format!(":{}:", d.names[0])).unwrap_or_default()).clicked() {
                                            acts.push(Act::Send(C2S::React { id: m.id, emoji: e.clone() }));
                                            emoji::remember(&mut self.s.emoji_recent, e);
                                        }
                                    }
                                    ui.add_space(4.0);
                                    let (sep, _) = ui.allocate_exact_size(Vec2::new(1.0, 22.0), Sense::hover());
                                    ui.painter().rect_filled(sep, 0.0, th().border.to_opaque());
                                    ui.add_space(4.0);
                                    let r = icon_btn(ui, ic::SMILE_PLUS, th().muted, "Add Reaction");
                                    if r.clicked() {
                                        self.emoji_open = if picker_open { None } else { Some(emoji::Target::React(m.id)) };
                                    }
                                    react_btn = Some(r.rect);
                                    if icon_btn(ui, ic::REPLY, th().muted, "Reply").clicked() {
                                        self.reply_to = Some(m.id);
                                        self.editing = None;
                                        self.focus_composer = true;
                                    }
                                    if icon_btn(ui, ic::FORWARD, th().muted, "Forward").clicked() {
                                        let path = m.file.as_ref().and_then(|f| files.downloads.lock().get(&f.id).filter(|t| t.finished.load(Ordering::Relaxed)).and_then(|t| t.path.clone()));
                                        self.forward = Some((m.text.clone(), path));
                                    }
                                    let more = icon_btn(ui, ic::MORE, th().muted, "More");
                                    if more.clicked() {
                                        self.msg_menu = Some((m.id, more.rect.left_bottom() + Vec2::new(-200.0, 4.0)));
                                    }
                                });
                            });
                        });
                        let on_tb = ctx.pointer_hover_pos().map(|p| area.response.rect.expand(2.0).contains(p)).unwrap_or(false);
                        ctx.data_mut(|d| d.insert_temp(hover_key.with("tb"), on_tb));
                        if picker_open {
                            if let Some(rb) = react_btn {
                                if let Some(e) = self.emoji_picker(ctx, rb.left_bottom() + Vec2::new(-380.0, 6.0)) {
                                    acts.push(Act::Send(C2S::React { id: m.id, emoji: e }));
                                }
                            }
                        }
                    } else if held == Some(m.id) && !over {
                        // pointer left this message and isn't on its toolbar
                        let on_tb = ctx.data(|d| d.get_temp::<bool>(hover_key.with("tb")).unwrap_or(false));
                        if !on_tb {
                            ctx.data_mut(|d| d.remove::<u64>(hover_key));
                        }
                    }
                }
                if !toolbar_drawn {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("msg-hover").with("tb"), false));
                }
                ui.add_space(14.0);
                if go_bottom {
                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                }
            });
            if let Some((mid, pos)) = self.msg_menu {
                if let Some(m) = msgs.iter().find(|x| x.id == mid).cloned() {
                    let mine = mine_flags[msgs.iter().position(|x| x.id == mid).unwrap_or(0)];
                    self.message_menu(ctx, &m, pos, mine, i_mod, &files, acts);
                } else {
                    self.msg_menu = None;
                }
            }
            let next: Win = if let Some((old_off, old_h)) = keep {
                (window, None, Some(old_off + (out.content_size.y - old_h).max(0.0)))
            } else if fix.is_none() && start > 0 && out.state.offset.y < 60.0 && out.content_size.y > out.inner_rect.height() {
                (window + 60, Some((out.state.offset.y, out.content_size.y)), None)
            } else {
                (window, None, None)
            };
            ctx.data_mut(|d| d.insert_temp(win_key, next));
            let at_bottom = out.state.offset.y + out.inner_rect.height() >= out.content_size.y - 40.0;
            if at_bottom || self.seen_count > msgs.len() {
                self.seen_count = msgs.len();
            }
            let unseen = msgs.len().saturating_sub(self.seen_count);
            let from_bottom = out.content_size.y - (out.state.offset.y + out.inner_rect.height());
            if !at_bottom && (from_bottom > out.inner_rect.height() * 1.5 || unseen > 0) {
                let text = if unseen > 0 { format!("{unseen} new message{}", if unseen == 1 { "" } else { "s" }) } else { "You're Viewing Older Messages".to_string() };
                let tg = ui.painter().layout_no_wrap(text, semibold_font(14.0), th().strong);
                let w = tg.size().x + 24.0 + 150.0;
                let bar = Rect::from_center_size(egui::pos2(out.inner_rect.center().x, out.inner_rect.bottom() - 30.0), Vec2::new(w, 44.0));
                ui.painter().rect(bar, 10.0, th().card.to_opaque().lerp_to_gamma(Color32::BLACK, 0.15), Stroke::new(1.0_f32, th().border.to_opaque()), egui::StrokeKind::Inside);
                ui.painter().galley(bar.left_center() + Vec2::new(14.0, -tg.size().y / 2.0), tg, th().strong);
                let br = Rect::from_min_max(egui::pos2(bar.right() - 140.0, bar.top() + 6.0), bar.right_bottom() - Vec2::new(6.0, 6.0));
                if ui.put(br, egui::Button::new(semibold("Jump to Present", 14.0).color(Color32::WHITE)).fill(th().accent).corner_radius(6.0)).clicked() {
                    self.scroll_bottom = true;
                    ctx.data_mut(|d| d.insert_temp::<Win>(win_key, (80, None, None)));
                }
            }

            if can_send {
                self.composer(ui, cid, &ch_name, &msgs, my_id, &typing, acts);
            } else {
                egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 4, bottom: 12 }).show(ui, |ui| {
                    egui::Frame::new().fill(th().panel).corner_radius(8.0).inner_margin(12.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("You don't have permission to send messages in this channel.").color(th().faint));
                    });
                });
            }
        });
        match link_act {
            Some(chat::LinkAct::ViewImage(p, n)) => self.viewer = Some((media::id_of(&p.to_string_lossy()), p, n)),
            Some(chat::LinkAct::PlayVideo(u)) => self.play_url(ctx, u),
            None => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn composer(&mut self, ui: &mut egui::Ui, cid: u32, ch_name: &str, msgs: &[Message], my_id: u16, typing: &[String], acts: &mut Vec<Act>) {
        egui::Frame::new().inner_margin(egui::Margin { left: 40, right: 40, top: 2, bottom: 10 }).show(ui, |ui| {
            let ctx_line = if let Some(rid) = self.reply_to {
                msgs.iter().find(|m| m.id == rid).map(|m| format!("Replying to {}", m.name))
            } else {
                self.editing.map(|_| "Editing message — Esc to cancel".to_string())
            };
            if let Some(t) = ctx_line {
                egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }).inner_margin(egui::Margin::symmetric(12, 4)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t).size(12.5).color(th().muted));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(egui::Label::new(icon(ic::X, 13.0).color(th().muted)).sense(Sense::click())).clicked() {
                                self.reply_to = None;
                                if self.editing.take().is_some() {
                                    self.chat_input.clear();
                                }
                            }
                        });
                    });
                });
            }
            let ups: Vec<Arc<crate::files::Transfer>> = self.client.as_ref().map(|c| c.files.uploads.lock().values().cloned().collect()).unwrap_or_default();
            for up in ups {
                egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("Uploading {}", up.name)).size(12.5).color(th().muted));
                    transfer_row(ui, &up);
                });
            }
            for pk in self.packs.iter().filter(|p| p.to == PackTarget::Channel(cid)) {
                egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.add(egui::ProgressBar::new(pk.prog.frac()).desired_width(ui.available_width() - 70.0).text(format!("Packing folder \"{}\" · {}", pk.name, human(pk.prog.done.load(Ordering::Relaxed)))));
                        if ui.small_button("Cancel").clicked() {
                            pk.prog.cancel.store(true, Ordering::Relaxed);
                        }
                    });
                });
            }
            if let Some(gif) = self.gif_send.take() {
                if let Some(c) = &self.client {
                    c.share_file(cid, gif, &self.s);
                }
            }
            if let Some(url) = self.gif_url.take() {
                acts.push(Act::Send(C2S::Send { channel: cid, text: url, reply_to: self.reply_to.take() }));
            }
            // autocomplete for the word being typed: @members, :emoji:, #channels
            let last_word = self.chat_input.rsplit([' ', '\n']).next().unwrap_or("").to_string();
            let (title, items) = self.suggestions(&last_word);
            let ac_key = egui::Id::new("autocomplete");
            let mut ac_sel: usize = ui.ctx().data(|d| d.get_temp(ac_key)).unwrap_or(0);
            if ac_sel >= items.len() {
                ac_sel = 0;
            }
            let composer_focused = ui.ctx().memory(|m| m.has_focus(egui::Id::new("composer")));
            let mut ac_pick: Option<String> = None;
            if !items.is_empty() && composer_focused {
                let (up, down, accept) = ui.input_mut(|i| {
                    (
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                        i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                        i.consume_key(egui::Modifiers::NONE, egui::Key::Tab) || i.consume_key(egui::Modifiers::NONE, egui::Key::Enter),
                    )
                });
                if up {
                    ac_sel = if ac_sel == 0 { items.len() - 1 } else { ac_sel - 1 };
                }
                if down {
                    ac_sel = (ac_sel + 1) % items.len();
                }
                if accept {
                    ac_pick = Some(items[ac_sel].insert.clone());
                }
            }
            ui.ctx().data_mut(|d| d.insert_temp(ac_key, ac_sel));
            let mut send_now = false;
            self.pending_tray(ui);
            let bar = egui::Frame::new().fill(th().card.to_opaque().lerp_to_gamma(th().bg.to_opaque(), 0.25)).corner_radius(8.0).inner_margin(egui::Margin { left: 6, right: 8, top: 5, bottom: 5 }).show(ui, |ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    // "+": upload menu
                    let plus = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click()).1.on_hover_text("Upload");
                    let pc = plus.rect.center();
                    ui.painter().circle_filled(pc, 11.0, if plus.hovered() { th().strong } else { th().muted });
                    ui.painter().text(pc, Align2::CENTER_CENTER, ic::PLUS, icon_font(15.0), th().card.to_opaque());
                    let pid = egui::Id::new("composer-plus");
                    if plus.clicked() {
                        ui.memory_mut(|m| m.toggle_popup(pid));
                    }
                    egui::popup_above_or_below_widget(ui, pid, &plus, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                        ui.set_min_width(220.0);
                        if menu_item(ui, ic::FILE, "Upload a File", th().text) {
                            acts.push(Act::Attach);
                        }
                        if menu_item(ui, ic::FOLDER, "Upload a Folder", th().text) {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.pending.push(dir);
                            }
                        }
                    });
                    let edit_w = ui.available_width() - 76.0;
                    let id = egui::Id::new("composer");
                    let (r, enter) = chat::composer_edit(ui, id, &mut self.chat_input, &format!("Message #{ch_name}"), edit_w);
                    if self.focus_composer {
                        r.request_focus();
                        self.focus_composer = false;
                    }
                    send_now |= enter;
                    if r.changed() && !self.chat_input.is_empty() && self.last_typing.elapsed().as_secs() >= 3 {
                        self.last_typing = Instant::now();
                        acts.push(Act::Send(C2S::Typing { channel: cid }));
                    }
                    if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.pending.clear();
                        self.reply_to = None;
                        if self.editing.take().is_some() {
                            self.chat_input.clear();
                        }
                    }
                    if r.has_focus() && self.chat_input.is_empty() && ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        if let Some(m) = msgs.iter().rev().find(|m| m.file.is_none() && (m.from == my_id || m.uid == self.s.uid)) {
                            self.editing = Some(m.id);
                            self.chat_input = m.text.clone();
                        }
                    }
                    let open = self.emoji_open == Some(emoji::Target::Composer);
                    let gif_on = open && ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::new("gif-tab")).unwrap_or(false));
                    let gr = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click()).1.on_hover_text("GIFs");
                    if gr.hovered() {
                        ui.painter().rect_filled(gr.rect, 6.0, th().active);
                    }
                    ui.painter().rect_stroke(Rect::from_center_size(gr.rect.center(), Vec2::new(20.0, 14.0)), 3.0, Stroke::new(1.6_f32, if gr.hovered() || gif_on { th().text } else { th().muted }), egui::StrokeKind::Inside);
                    ui.painter().text(gr.rect.center(), Align2::CENTER_CENTER, "GIF", bold_font(8.5), if gr.hovered() || gif_on { th().text } else { th().muted });
                    if gr.clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("gif-tab"), true));
                        self.emoji_open = if gif_on { None } else { Some(emoji::Target::Composer) };
                        if self.gif_search.lock().results.is_empty() && !self.s.klipy_key.is_empty() {
                            crate::gifs::run(&self.s.klipy_key, "", self.gif_search.clone(), ui.ctx().clone());
                        }
                    }
                    let er = icon_btn(ui, ic::SMILE, if open && !gif_on { th().text } else { th().muted }, "Emoji");
                    if er.clicked() {
                        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("gif-tab"), false));
                        self.emoji_open = if open && !gif_on { None } else { Some(emoji::Target::Composer) };
                    }
                    if open {
                        if let Some(e) = self.emoji_picker(ui.ctx(), er.rect.right_top() + Vec2::new(-440.0, -460.0)) {
                            self.chat_input.push_str(&e);
                            self.focus_composer = true;
                            chat::cursor_to_end(ui.ctx(), egui::Id::new("composer"), &self.chat_input);
                        }
                    }
                });
            });
            if !items.is_empty() && composer_focused {
                let bar_rect = bar.response.rect;
                if let Some(ins) = autocomplete_popup(ui.ctx(), bar_rect, title, &items, ac_sel) {
                    ac_pick = Some(ins);
                }
            }
            if let Some(ins) = ac_pick {
                let cut = self.chat_input.len() - last_word.len();
                self.chat_input.truncate(cut);
                self.chat_input.push_str(&ins);
                self.chat_input.push(' ');
                self.focus_composer = true;
                send_now = false;
                // keep typing after the completed name, not where the cursor was
                chat::cursor_to_end(ui.ctx(), egui::Id::new("composer"), &self.chat_input);
            }
            if send_now {
                for p in std::mem::take(&mut self.pending) {
                    self.share_path(cid, p);
                }
                let t = emoji::replace_shortcodes(std::mem::take(&mut self.chat_input).trim());
                if !t.is_empty() {
                    match self.editing.take() {
                        Some(id) => acts.push(Act::Send(C2S::Edit { id, text: t })),
                        None => acts.push(Act::Send(C2S::Send { channel: cid, text: t, reply_to: self.reply_to.take() })),
                    }
                }
                self.emoji_open = None;
                self.focus_composer = true;
            }
            let t = match typing.len() {
                0 => String::new(),
                1 => format!("{} is typing…", typing[0]),
                2 => format!("{} and {} are typing…", typing[0], typing[1]),
                _ => "Several people are typing…".into(),
            };
            ui.horizontal(|ui| {
                ui.set_height(16.0);
                if !typing.is_empty() {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(24.0, 14.0), Sense::hover());
                    let tt = ui.input(|i| i.time) as f32;
                    for k in 0..3 {
                        let ph = (tt * 6.0 - k as f32 * 0.9).sin().max(0.0);
                        ui.painter().circle_filled(egui::pos2(r.left() + 4.0 + k as f32 * 7.0, r.center().y + 2.0 - ph * 3.0), 2.4, th().text.gamma_multiply(0.5 + ph * 0.5));
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(40));
                }
                ui.label(RichText::new(t).size(11.5).strong().color(th().muted));
            });
        });
    }

    /// Right-click / "more" menu for a message.
    #[allow(clippy::too_many_arguments)]
    fn message_menu(&mut self, ctx: &egui::Context, m: &Message, pos: Pos2, mine: bool, i_mod: bool, files: &Arc<crate::files::FileService>, acts: &mut Vec<Act>) {
        let path = m.file.as_ref().and_then(|f| files.downloads.lock().get(&f.id).filter(|t| t.finished.load(Ordering::Relaxed) && t.error.lock().is_none()).and_then(|t| t.path.clone()));
        let is_image = m.file.as_ref().map(|f| crate::files::kind(&f.name) == "image").unwrap_or(false);
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let quick = emoji::quick(&self.s.emoji_recent, 4);
        let area = egui::Area::new(egui::Id::new("msg-menu")).fixed_pos(pos).constrain(true).order(egui::Order::Foreground).show(ctx, |ui| {
            menu_frame(ui, |ui| {
                ui.set_width(204.0);
                // quick reactions
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for e in &quick {
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(47.0, 44.0), Sense::click());
                        ui.painter().rect_filled(r, 8.0, if resp.hovered() { th().active.to_opaque() } else { th().panel.to_opaque() });
                        emoji::paint(ui, Rect::from_center_size(r.center(), Vec2::splat(if resp.hovered() { 26.0 } else { 24.0 })), e);
                        if resp.clicked() {
                            acts.push(Act::Send(C2S::React { id: m.id, emoji: e.clone() }));
                            emoji::remember(&mut self.s.emoji_recent, e);
                            close = true;
                        }
                    }
                });
                menu_sep(ui);
                if menu_item(ui, ic::CHEVRON_RIGHT, "Add Reaction", th().text) {
                    self.emoji_open = Some(emoji::Target::React(m.id));
                    close = true;
                }
                menu_sep(ui);
                if mine && m.file.is_none() && menu_item(ui, ic::PENCIL, "Edit Message", th().text) {
                    self.editing = Some(m.id);
                    self.reply_to = None;
                    self.chat_input = m.text.clone();
                    self.focus_composer = true;
                    close = true;
                }
                if menu_item(ui, ic::REPLY, "Reply", th().text) {
                    self.reply_to = Some(m.id);
                    self.editing = None;
                    self.focus_composer = true;
                    close = true;
                }
                if menu_item(ui, ic::FORWARD, "Forward", th().text) {
                    self.forward = Some((m.text.clone(), path.clone()));
                    close = true;
                }
                menu_sep(ui);
                if !m.text.is_empty() && menu_item(ui, ic::COPY, "Copy Text", th().text) {
                    ctx.copy_text(m.text.clone());
                    self.toast("Copied", "", th().accent);
                    close = true;
                }
                if let (true, Some(p)) = (is_image, &path) {
                    if menu_item(ui, ic::IMAGE, "Copy Image", th().text) {
                        let ok = crate::clipboard::copy_image(p);
                        self.toast(if ok { "Image copied" } else { "Couldn't copy the image" }, "", if ok { th().accent } else { RED });
                        close = true;
                    }
                }
                for url in crate::preview::links(&m.text).into_iter().take(1) {
                    if menu_item(ui, ic::EXTERNAL, "Copy Link", th().text) {
                        ctx.copy_text(url);
                        close = true;
                    }
                }
                if (mine || i_mod) && menu_item(ui, ic::PIN, if m.pinned { "Unpin Message" } else { "Pin Message" }, th().text) {
                    acts.push(Act::Send(C2S::Pin { id: m.id, on: !m.pinned }));
                    close = true;
                }
                if menu_item(ui, ic::BELL, "Mark Unread", th().text) {
                    // the red "NEW" line moves to this message
                    self.new_line = Some((m.channel, m.id));
                    close = true;
                }
                if let (Some(p), Some(f)) = (&path, &m.file) {
                    menu_sep(ui);
                    if menu_item(ui, ic::DOWNLOAD, "Save As…", th().text) {
                        if let Some(dst) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                            let _ = std::fs::copy(p, dst);
                        }
                        close = true;
                    }
                    if menu_item(ui, ic::EXTERNAL, "Open", th().text) {
                        media::open_with_default(p);
                        close = true;
                    }
                    if menu_item(ui, ic::FOLDER, "Show in Folder", th().text) {
                        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
                        close = true;
                    }
                }
                if mine || i_mod {
                    menu_sep(ui);
                    if menu_item(ui, ic::TRASH, "Delete Message", RED) {
                        acts.push(Act::Send(C2S::Delete { id: m.id }));
                        close = true;
                    }
                }
                menu_sep(ui);
                if menu_item(ui, ic::HASH, "Copy Message ID", th().text) {
                    ctx.copy_text(m.id.to_string());
                    close = true;
                }
            });
        });
        let clicked_out = ctx.input(|i| i.pointer.any_pressed()) && !ctx.pointer_interact_pos().map(|p| area.response.rect.contains(p)).unwrap_or(false);
        let fresh = ctx.input(|i| i.pointer.secondary_clicked());
        if close || (clicked_out && !fresh) {
            self.msg_menu = None;
        }
    }

    /// Floating emoji / GIF picker. Returns the picked emoji.
    pub(super) fn emoji_picker(&mut self, ctx: &egui::Context, pos: Pos2) -> Option<String> {
        let mut picked: Option<String> = None;
        let screen = ctx.screen_rect();
        const CELL: f32 = 40.0;
        const COLS: usize = 9;
        const SIDE: f32 = 48.0;
        let (w, h) = (SIDE + CELL * COLS as f32 + 40.0, 448.0);
        let pos = egui::pos2(pos.x.clamp(8.0, screen.right() - w - 20.0), pos.y.clamp(8.0, screen.bottom() - h - 20.0));
        let can_gif = matches!(self.emoji_open, Some(emoji::Target::Composer) | Some(emoji::Target::Dm));
        let mut close = false;
        let recent = self.s.emoji_recent.clone();
        let area = egui::Area::new(egui::Id::new("emoji-picker")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new().fill(th().card.to_opaque()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                ui.set_width(w);
                ui.set_height(h);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let gif_tab = can_gif && ctx.data(|d| d.get_temp::<bool>(egui::Id::new("gif-tab")).unwrap_or(false));
                // header: tabs + search
                egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 14, top: 12, bottom: 10 }).show(ui, |ui| {
                    ui.set_width(w - 28.0);
                    if can_gif {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            for (gif, label) in [(true, "GIFs"), (false, "Emoji")] {
                                let on = gif_tab == gif;
                                let b = egui::Button::new(semibold(label, 14.0).color(if on { th().strong } else { th().muted })).fill(if on { th().active } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(4.0).min_size(Vec2::new(0.0, 28.0));
                                if ui.add(b).clicked() {
                                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("gif-tab"), gif));
                                    if gif && self.gif_search.lock().results.is_empty() && !self.s.klipy_key.is_empty() {
                                        crate::gifs::run(&self.s.klipy_key, "", self.gif_search.clone(), ctx.clone());
                                    }
                                }
                            }
                        });
                        ui.add_space(10.0);
                    }
                    if !gif_tab {
                        let r = chat::search_box(ui, &mut self.emoji_query, "Find the perfect emoji", w - 28.0);
                        if ui.memory(|m| m.focused().is_none()) {
                            r.request_focus();
                        }
                    }
                });
                if gif_tab {
                    egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 0, bottom: 10 }).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        self.gif_panel(ui, &mut close);
                    });
                    return;
                }
                ui.painter().line_segment([ui.cursor().left_top(), ui.cursor().left_top() + Vec2::new(w, 0.0)], Stroke::new(1.0_f32, th().border.to_opaque()));
                let body_h = ui.available_height() - 48.0;
                let mut hovered: Option<&'static emoji::Def> = None;
                let query = self.emoji_query.trim().to_string();
                // sections: frequently used, then the Unicode categories
                let recent_defs: Vec<&'static emoji::Def> = recent.iter().filter_map(|e| emoji::def(e)).take(COLS * 2).collect();
                let mut sections: Vec<(usize, &str, Vec<&'static emoji::Def>)> = Vec::new();
                if query.is_empty() {
                    if !recent_defs.is_empty() {
                        sections.push((usize::MAX, "Frequently Used", recent_defs));
                    }
                    for (i, (_, name)) in emoji::CATEGORIES.iter().enumerate() {
                        sections.push((i, name, emoji::in_category(i).collect()));
                    }
                } else {
                    sections.push((usize::MAX - 1, "Search results", emoji::search(&query)));
                }
                // flatten into rows: a header row then the emoji rows of each section
                enum Row<'a> {
                    Head(usize, &'a str),
                    Grid(usize, &'a [&'static emoji::Def]),
                }
                let mut rows: Vec<Row> = Vec::new();
                for (cat, name, list) in &sections {
                    if query.is_empty() {
                        rows.push(Row::Head(*cat, name));
                    }
                    for chunk in list.chunks(COLS) {
                        rows.push(Row::Grid(*cat, chunk));
                    }
                }
                let scroll_id = egui::Id::new("emoji-scroll");
                let jump: Option<f32> = ctx.data_mut(|d| d.remove_temp::<f32>(scroll_id.with("jump")));
                ui.horizontal_top(|ui| {
                    // category rail
                    let (side, _) = ui.allocate_exact_size(Vec2::new(SIDE, body_h), Sense::hover());
                    ui.painter().rect_filled(side, egui::CornerRadius::ZERO, th().panel.to_opaque());
                    let mut y = side.top() + 6.0;
                    let mut targets: Vec<(usize, &str, Rect)> = Vec::new();
                    let n_icons = emoji::CATEGORIES.len() + usize::from(!recent.is_empty() && query.is_empty());
                    let step = ((body_h - 12.0) / n_icons as f32).min(36.0);
                    let cell = (step - 4.0).max(22.0);
                    if !recent.is_empty() && query.is_empty() {
                        targets.push((usize::MAX, "\u{1f552}", Rect::from_center_size(egui::pos2(side.center().x, y + step / 2.0), Vec2::splat(cell))));
                        y += step;
                    }
                    for (i, (ic_e, _)) in emoji::CATEGORIES.iter().enumerate() {
                        targets.push((i, ic_e, Rect::from_center_size(egui::pos2(side.center().x, y + step / 2.0), Vec2::splat(cell))));
                        y += step;
                    }
                    let sel_cat: usize = ctx.data(|d| d.get_temp(scroll_id.with("cat"))).unwrap_or(usize::MAX);
                    for (cat, ic_e, r) in &targets {
                        let resp = ui.interact(*r, egui::Id::new(("emoji-cat", *cat)), Sense::click());
                        let sel = *cat == sel_cat && query.is_empty();
                        if sel || resp.hovered() {
                            ui.painter().rect_filled(*r, 6.0, if sel { th().active.to_opaque() } else { th().hover.to_opaque() });
                        }
                        let tint = if sel || resp.hovered() { Color32::WHITE } else { Color32::from_gray(150) };
                        emoji::paint_tinted(ui, Rect::from_center_size(r.center(), Vec2::splat((r.width() - 10.0).clamp(16.0, 22.0))), ic_e, tint);
                        if resp.clicked() {
                            self.emoji_query.clear();
                            // scroll to that section's header
                            let mut off = 0.0;
                            for row in &rows {
                                match row {
                                    Row::Head(c, _) if c == cat => break,
                                    _ => off += CELL,
                                }
                            }
                            ctx.data_mut(|d| d.insert_temp(scroll_id.with("jump"), off));
                        }
                    }
                    // grid
                    ui.add_space(8.0);
                    let mut sa = egui::ScrollArea::vertical().id_salt(scroll_id).drag_to_scroll(false).max_height(body_h).auto_shrink([false, false]);
                    if let Some(off) = jump {
                        sa = sa.vertical_scroll_offset(off);
                    }
                    let out = sa.max_width(CELL * COLS as f32 + 10.0).show_rows(ui, CELL, rows.len(), |ui, range| {
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        for row in &rows[range] {
                            match row {
                                Row::Head(_, name) => {
                                    let (r, _) = ui.allocate_exact_size(Vec2::new(CELL * COLS as f32, CELL), Sense::hover());
                                    ui.painter().text(r.left_bottom() + Vec2::new(2.0, -10.0), Align2::LEFT_BOTTOM, name.to_uppercase(), semibold_font(12.0), th().muted);
                                }
                                Row::Grid(_, list) => {
                                    ui.horizontal(|ui| {
                                        for d in list.iter() {
                                            let (rr, resp) = ui.allocate_exact_size(Vec2::splat(CELL), Sense::click());
                                            if resp.hovered() {
                                                ui.painter().rect_filled(rr.shrink(1.0), 6.0, th().active.to_opaque());
                                                hovered = Some(d);
                                            }
                                            if !emoji::paint(ui, Rect::from_center_size(rr.center(), Vec2::splat(32.0)), &d.ch) {
                                                ui.painter().text(rr.center(), Align2::CENTER_CENTER, &d.ch, FontId::proportional(24.0), th().text);
                                            }
                                            if resp.clicked() {
                                                picked = Some(d.ch.clone());
                                            }
                                        }
                                    });
                                }
                            }
                        }
                        });
                    });
                    // sticky header: the section at the top of the view
                    if query.is_empty() {
                        let top_row = (out.state.offset.y / CELL).floor() as usize;
                        let cat = rows.get(top_row).map(|r| match r {
                            Row::Head(c, _) | Row::Grid(c, _) => *c,
                        });
                        if let Some(c) = cat {
                            ctx.data_mut(|d| d.insert_temp(scroll_id.with("cat"), c));
                            let name = sections.iter().find(|s| s.0 == c).map(|s| s.1).unwrap_or("");
                            // reaches a few px above the list: egui lets content draw a little past
                            // the scroll area's edge (clip margin), which showed emoji slivers
                            let bar = Rect::from_min_max(out.inner_rect.min - Vec2::new(0.0, 6.0), egui::pos2(out.inner_rect.right() + 4.0, out.inner_rect.top() + 30.0));
                            if out.state.offset.y > 1.0 {
                                ui.painter().rect_filled(bar, 0.0, th().card.to_opaque());
                                ui.painter().text(bar.left_center() + Vec2::new(2.0, 0.0), Align2::LEFT_CENTER, name.to_uppercase(), semibold_font(12.0), th().muted);
                            }
                        }
                    }
                    if rows.is_empty() {
                        ui.label(RichText::new("No emoji match that").color(th().muted));
                    }
                });
                // footer: the hovered emoji, big, with its name
                let (foot, _) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::hover());
                ui.painter().rect_filled(foot, egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }, th().panel.to_opaque());
                let show = hovered.or_else(|| ctx.data(|d| d.get_temp::<usize>(egui::Id::new("emoji-last-hover"))).and_then(emoji::def_at));
                if let Some(d) = hovered {
                    if let Some(i) = emoji::index_of(d) {
                        ctx.data_mut(|dd| dd.insert_temp(egui::Id::new("emoji-last-hover"), i));
                    }
                }
                if let Some(d) = show {
                    emoji::paint(ui, Rect::from_center_size(foot.left_center() + Vec2::new(30.0, 0.0), Vec2::splat(28.0)), &d.ch);
                    ui.painter().text(foot.left_center() + Vec2::new(54.0, 0.0), Align2::LEFT_CENTER, format!(":{}:", d.names[0]), semibold_font(15.0), th().strong);
                }
            });
        });
        if let Some(e) = &picked {
            emoji::remember(&mut self.s.emoji_recent, e);
        }
        let outside = ctx.input(|i| i.pointer.any_pressed()) && !ctx.pointer_hover_pos().map(|p| area.response.rect.contains(p)).unwrap_or(true);
        if picked.is_some() || close || self.gif_send.is_some() || self.gif_url.is_some() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.emoji_open = None;
            self.emoji_query.clear();
        } else if outside && area.response.rect.area() > 0.0 {
            // the toolbar button toggles on its own; give it this frame
            let near_button = ctx.pointer_hover_pos().map(|p| p.y > area.response.rect.bottom() - 4.0 || p.y < area.response.rect.top()).unwrap_or(false);
            if !near_button {
                self.emoji_open = None;
            }
        }
        picked
    }

    fn gif_panel(&mut self, ui: &mut egui::Ui, close: &mut bool) {
        let ctx = ui.ctx().clone();
        let online = !self.s.klipy_key.trim().is_empty();
        let mut library = ctx.data(|d| d.get_temp::<bool>(egui::Id::new("gif-lib")).unwrap_or(!online));
        ui.horizontal(|ui| {
            if ui.selectable_label(!library, "Search online").clicked() {
                library = false;
            }
            if ui.selectable_label(library, "My library").clicked() {
                library = true;
            }
        });
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("gif-lib"), library));
        if !library {
            if !online {
                ui.add_space(6.0);
                ui.label(RichText::new("Online GIF search needs a free KLIPY key. Add it in Settings → Chat & Media.").color(th().muted));
                if ui.button("Open settings").clicked() {
                    self.tab = Tab::Chat;
                    self.show_settings = true;
                    *close = true;
                }
                return;
            }
            let r = ui.add(egui::TextEdit::singleline(&mut self.gif_query).hint_text("Search KLIPY").desired_width(f32::INFINITY));
            if r.changed() {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("gif-typed"), Instant::now()));
            }
            // search after a short pause in typing
            if let Some(t) = ctx.data(|d| d.get_temp::<Instant>(egui::Id::new("gif-typed"))) {
                if t.elapsed().as_millis() > 400 {
                    ctx.data_mut(|d| d.remove::<Instant>(egui::Id::new("gif-typed")));
                    crate::gifs::run(&self.s.klipy_key, &self.gif_query, self.gif_search.clone(), ctx.clone());
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
            }
            let (results, loading, error) = {
                let s = self.gif_search.lock();
                (s.results.clone(), s.loading, s.error.clone())
            };
            if loading {
                ui.add(egui::Spinner::new());
            }
            if let Some(e) = error {
                ui.label(RichText::new(e).color(th().muted));
            }
            egui::ScrollArea::vertical().drag_to_scroll(false).id_salt("gif-grid").max_height(320.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    for g in results {
                        let cell = Vec2::new(170.0, (170.0 * g.h / g.w).clamp(70.0, 200.0));
                        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
                        ui.painter().rect_filled(r, 6.0, th().dock);
                        if ui.is_rect_visible(r) {
                            if let Some(media::Media::Image { frames, start, total_ms, .. }) = self.media.remote(&ctx, &g.preview) {
                                let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                                ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                            }
                        }
                        if resp.hovered() {
                            ui.painter().rect_stroke(r, 6.0, Stroke::new(2.0_f32, th().accent), egui::StrokeKind::Inside);
                        }
                        if resp.clicked() {
                            self.gif_url = Some(g.url.clone());
                        }
                    }
                });
            });
            ui.label(RichText::new("Powered by KLIPY").size(10.5).color(th().faint));
            return;
        }
        let dir = crate::settings::sub_dir("gifs");
        let mut gifs: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("gif")).unwrap_or(false)).collect()).unwrap_or_default();
        gifs.sort();
        ui.horizontal(|ui| {
            if ui.button("+ Add GIFs…").clicked() {
                if let Some(list) = rfd::FileDialog::new().add_filter("GIF", &["gif"]).pick_files() {
                    for p in list {
                        if let Some(n) = p.file_name() {
                            let _ = std::fs::copy(&p, dir.join(n));
                        }
                    }
                }
            }
            if ui.button("Open folder").clicked() {
                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
            }
        });
        egui::ScrollArea::vertical().drag_to_scroll(false).id_salt("gif-lib").max_height(320.0).show(ui, |ui| {
            if gifs.is_empty() {
                ui.label(RichText::new("Your GIF library is empty. Add GIFs you like and they're one click away.").color(th().muted));
            }
            ui.horizontal_wrapped(|ui| {
                for g in gifs {
                    let id = media::id_of(&g.to_string_lossy());
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(170.0, 110.0), Sense::click());
                    ui.painter().rect_filled(r, 6.0, th().dock);
                    if ui.is_rect_visible(r) {
                        if let media::Media::Image { frames, size, start, total_ms } = self.media.get(&ctx, id, &g, "image") {
                            let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                            let s = Vec2::new(size[0] as f32, size[1] as f32);
                            let k = (r.width() / s.x).min(r.height() / s.y);
                            ui.painter().image(tex.id(), Rect::from_center_size(r.center(), s * k), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                        }
                    }
                    if resp.hovered() {
                        ui.painter().rect_stroke(r, 6.0, Stroke::new(2.0_f32, th().accent), egui::StrokeKind::Inside);
                    }
                    if resp.clicked() {
                        self.gif_send = Some(g.clone());
                    }
                }
            });
        });
    }

    // ---------------- attachments ----------------

    fn attachment(&mut self, ui: &mut egui::Ui, f: &crate::proto::FileMeta, mine: bool, files: &Arc<crate::files::FileService>, acts: &mut Vec<Act>) {
        let kind = crate::files::kind(&f.name);
        let t = files.downloads.lock().get(&f.id).cloned();
        let ready = t.as_ref().filter(|t| t.finished.load(Ordering::Relaxed) && t.error.lock().is_none()).and_then(|t| t.path.clone());
        let max_w = (ui.available_width() - 20.0).min(560.0);
        let ctx = ui.ctx().clone();
        // pictures, short videos and code files load by themselves (also ones from saved history)
        if t.is_none() && f.hosted && matches!(kind, "image" | "video" | "text") && f.size <= 25 * 1024 * 1024 {
            acts.push(Act::Fetch(f.clone()));
        }
        if f.folder {
            self.folder_card(ui, f, mine, t.as_ref(), ready.as_ref(), acts);
            return;
        }
        // pictures: shown big, click to open the viewer
        if let (Some(path), "image") = (&ready, kind) {
            match self.media.get(&ctx, f.id, path, kind) {
                media::Media::Image { frames, size, start, total_ms } => {
                    let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                    let (w, h) = (size[0] as f32, size[1] as f32);
                    let k = (max_w.min(420.0) / w).min(300.0 / h).min(1.0);
                    let resp = ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::new(w * k, h * k)).corner_radius(8.0).sense(Sense::click()));
                    if resp.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                        self.viewer = Some((f.id, path.clone(), f.name.clone()));
                    }
                    return;
                }
                media::Media::Loading(_) => {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(320.0, 180.0), Sense::hover());
                    ui.painter().rect_filled(r, 8.0, th().panel);
                    ui.put(Rect::from_center_size(r.center(), Vec2::splat(20.0)), egui::Spinner::new());
                    return;
                }
                _ => {}
            }
        }
        // videos: thumbnail with a play button; plays right in the message
        if kind == "video" {
            if self.player.as_ref().map(|p| p.inline == Some(f.id)).unwrap_or(false) {
                self.inline_player(ui, max_w.min(560.0));
                return;
            }
            let thumb = f.preview.as_ref().and_then(|b| self.media.thumb(&ctx, f.id, b));
            let s = thumb.as_ref().map(|t| t.size_vec2()).unwrap_or(Vec2::new(16.0, 9.0));
            let k = (max_w.min(420.0) / s.x).min(260.0 / s.y);
            let (r, resp) = ui.allocate_exact_size(s * k, Sense::click());
            ui.painter().rect_filled(r, 8.0, Color32::BLACK);
            if let Some(t) = &thumb {
                paint_tex(ui.painter(), r, t.id(), egui::CornerRadius::same(8));
            }
            let c = r.center();
            let hot = resp.hovered();
            ui.painter().circle_filled(c, if hot { 28.0 } else { 26.0 }, Color32::from_black_alpha(if hot { 200 } else { 160 }));
            ui.painter().text(c + Vec2::new(2.0, 0.0), Align2::CENTER_CENTER, ic::PLAY, FontId::new(22.0, FontFamily::Name("icons".into())), Color32::WHITE);
            // name + size in a soft strip at the bottom
            let strip = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 26.0), r.max);
            ui.painter().rect_filled(strip, egui::CornerRadius { nw: 0, ne: 0, sw: 8, se: 8 }, Color32::from_black_alpha(140));
            ui.painter().text(strip.left_center() + Vec2::new(10.0, 0.0), Align2::LEFT_CENTER, format!("{}  ·  {}", f.name, human(f.size)), FontId::proportional(12.0), Color32::from_white_alpha(220));
            if let Some(t) = t.as_ref().filter(|t| !t.finished.load(Ordering::Relaxed)) {
                let frac = t.done.load(Ordering::Relaxed) as f32 / t.size.max(1) as f32;
                let mut b = Rect::from_min_size(egui::pos2(r.left(), r.bottom() - 3.0), Vec2::new(r.width(), 3.0));
                ui.painter().rect_filled(b, 0.0, Color32::from_white_alpha(40));
                b.set_width(r.width() * frac);
                ui.painter().rect_filled(b, 0.0, th().accent);
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                match &ready {
                    Some(p) => self.play_inline(&ctx, p.clone(), f.name.clone(), f.id),
                    None if f.hosted && t.is_none() => acts.push(Act::Fetch(f.clone())),
                    None if !f.hosted && !mine && t.is_none() => acts.push(Act::Download(f.clone())),
                    None => {}
                }
            }
            return;
        }
        // code / text files: highlighted preview like Discord
        if let (Some(path), "text") = (&ready, kind) {
            if let media::Media::Text(s, cut) = self.media.get(&ctx, f.id, path, kind) {
                let (s, cut) = (s.clone(), *cut);
                match chat::code_file(ui, f.id, &f.name, f.size, &s, cut) {
                    Some("save") => {
                        if let Some(dst) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                            let _ = std::fs::copy(path, dst);
                        }
                    }
                    Some("open") => media::open_with_default(path),
                    _ => {}
                }
                return;
            }
        }
        // any other file: a compact card
        egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
            ui.set_width(max_w.min(420.0));
            ui.horizontal(|ui| {
                let glyph = match kind {
                    "zip" | "archive" => ic::FOLDER,
                    "audio" => ic::VOLUME,
                    "text" => ic::FILE_TEXT,
                    _ => ic::FILE,
                };
                let (ir, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                ui.painter().rect_filled(ir, 8.0, th().accent.gamma_multiply(0.18));
                ui.painter().text(ir.center(), Align2::CENTER_CENTER, glyph, FontId::new(18.0, FontFamily::Name("icons".into())), th().accent);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(semibold(&f.name, 14.0).color(link_blue())).truncate());
                    ui.label(RichText::new(format!("{} · {}", human(f.size), if f.hosted { "shared with everyone" } else { "direct from sender" })).size(11.5).color(th().faint));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    match (&ready, &t) {
                        (Some(p), _) => {
                            if icon_btn(ui, ic::DOWNLOAD, th().muted, "Save as…").clicked() {
                                if let Some(dst) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                                    let _ = std::fs::copy(p, dst);
                                }
                            }
                            if icon_btn(ui, ic::EXTERNAL, th().muted, "Open").clicked() {
                                media::open_with_default(p);
                            }
                        }
                        (None, None) if f.hosted || !mine => {
                            if icon_btn(ui, ic::DOWNLOAD, th().accent, "Download").clicked() {
                                acts.push(if f.hosted { Act::Fetch(f.clone()) } else { Act::Download(f.clone()) });
                            }
                        }
                        _ => {}
                    }
                });
            });
            // zip contents
            if let (Some(path), "zip") = (&ready, kind) {
                if let media::Media::Zip(names, n) = self.media.get(&ctx, f.id, path, kind) {
                    ui.add_space(4.0);
                    for nm in names.iter().take(6) {
                        ui.label(RichText::new(nm.as_str()).monospace().size(11.5).color(th().muted));
                    }
                    if *n > 6 {
                        ui.label(RichText::new(format!("… and {} more", n - 6)).size(11.0).color(th().faint));
                    }
                }
            }
            match &t {
                Some(t) if !t.finished.load(Ordering::Relaxed) => {
                    ui.add_space(4.0);
                    transfer_row(ui, t);
                }
                Some(t) if t.error.lock().is_some() => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t.error.lock().clone().unwrap_or_default()).small().color(RED));
                        if ui.small_button("Retry").clicked() {
                            acts.push(if f.hosted { Act::Fetch(f.clone()) } else { Act::Download(f.clone()) });
                        }
                    });
                }
                None if mine && !f.hosted => {
                    // the sender sees how far each receiver got
                    let ups: Vec<Arc<crate::files::Transfer>> = files.transfers.lock().iter().filter(|x| x.upload && x.name == f.name && x.size == f.size).cloned().collect();
                    match ups.iter().find(|x| !x.finished.load(Ordering::Relaxed)) {
                        Some(u) => {
                            ui.add_space(4.0);
                            transfer_row(ui, u);
                        }
                        None if ups.iter().any(|x| x.error.lock().is_none()) => {
                            ui.label(RichText::new("✓ delivered").small().color(GREEN));
                        }
                        None => {
                            ui.label(RichText::new("Sent directly from your PC — keep diskurt open until they've downloaded it").small().color(th().faint));
                        }
                    }
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                }
                _ => {}
            }
        });
    }

    /// A shared folder (.7z on the wire): download, then save as a normal .zip.
    fn folder_card(&mut self, ui: &mut egui::Ui, f: &crate::proto::FileMeta, mine: bool, t: Option<&Arc<crate::files::Transfer>>, ready: Option<&std::path::PathBuf>, acts: &mut Vec<Act>) {
        let name = f.name.trim_end_matches(".7z").to_string();
        egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_max_width(460.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("📁").size(26.0));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(semibold(&name, 14.0).color(Color32::from_rgb(0x93, 0xc5, 0xfd)));
                    ui.label(RichText::new(format!("folder · {} packed · saved as .zip", human(f.size))).small().color(th().faint));
                });
            });
            if let Some((p, _)) = self.unzips.iter().find(|u| u.1 == f.name) {
                ui.add(egui::ProgressBar::new(p.frac()).text("Unpacking to .zip…").desired_width(300.0));
                return;
            }
            match (t, ready) {
                (Some(t), None) if !t.finished.load(Ordering::Relaxed) => transfer_row(ui, t),
                (Some(t), None) if t.error.lock().is_some() => {
                    ui.label(RichText::new(t.error.lock().clone().unwrap_or_default()).small().color(RED));
                }
                (_, Some(p)) => {
                    if ui.add(egui::Button::new(semibold("Save to Downloads as .zip", 13.0).color(Color32::WHITE)).fill(th().accent)).clicked() {
                        self.unzips.push((crate::folder::to_zip(p.clone(), crate::settings::downloads_dir(), name.clone()), f.name.clone()));
                    }
                }
                _ if mine && !f.hosted => {
                    ui.label(RichText::new("big folder — sent directly; keep diskurt open until they've downloaded it").small().color(th().faint));
                }
                _ => {
                    if ui.add(egui::Button::new(RichText::new(format!("{}  Download folder", ic::DOWNLOAD)).family(FontFamily::Name("icons".into())).size(13.0)).fill(th().accent.gamma_multiply(0.85))).clicked() {
                        acts.push(if f.hosted { Act::Fetch(f.clone()) } else { Act::FetchFolder(f.clone()) });
                    }
                }
            }
        });
    }

    // ---------------- voice stage ----------------

    fn voice_view(&mut self, ctx: &egui::Context, cid: u32, acts: &mut Vec<Act>) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let ch_name = ss.channels.iter().find(|c| c.id == cid).map(|c| c.name.clone()).unwrap_or_default();
        let members: Vec<UserInfo> = ss.users.values().filter(|u| u.voice == Some(cid)).cloned().collect();
        let all: HashMap<u16, UserInfo> = ss.users.iter().map(|(k, v)| (*k, v.clone())).collect();
        let my_id = ss.my_id;
        let in_room = ss.me().and_then(|u| u.voice) == Some(cid);
        let controllers = ss.controllers.clone();
        drop(ss);
        let shared = c.audio.as_ref().map(|a| a.shared.clone());
        let streaming = c.streamer.is_some();
        let mut watched: Vec<u16> = all.values().filter(|u| (c.is_watching(u.id) || (u.id == my_id && self.self_paused)) && u.stream.is_some()).map(|u| u.id).collect();
        watched.extend(all.values().filter(|u| u.camera.is_some() && c.is_watching(u.id | crate::proto::CAM_BIT)).map(|u| u.id | crate::proto::CAM_BIT));
        let camming = c.cam_streamer.is_some();
        watched.sort();
        // the stream I'm remotely controlling, if any
        let controlling = controllers.iter().find(|(_, v)| **v == my_id).map(|(k, _)| *k);
        if let Some(sid) = controlling {
            if !watched.contains(&sid) {
                c.stop_control(sid);
            } else if self.focused != Some(sid) {
                self.focused = Some(sid);
            }
        }
        let stats: HashMap<u16, String> = c
            .viewers
            .lock()
            .iter()
            .map(|(id, v)| {
                let secs = v.started.elapsed().as_secs_f64().max(0.5);
                (
                    *id,
                    format!(
                        "{} · {}x{} · {:.0} fps · {:.1} Mbps",
                        v.info.codec,
                        v.info.width,
                        v.info.height,
                        v.decoded.load(Ordering::Relaxed) as f64 / secs,
                        v.bytes.load(Ordering::Relaxed) as f64 * 8.0 / secs / 1e6,
                    ),
                )
            })
            .collect();
        if self.focused.map(|f| !watched.contains(&f)).unwrap_or(false) {
            self.focused = None;
        }

        let mut control_rect: Option<(u16, Rect)> = None;
        // fullscreen: everything but the picture fades out after a moment without mouse movement
        let move_key = egui::Id::new("stage-last-move");
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO || i.pointer.any_pressed() || i.raw_scroll_delta != Vec2::ZERO) {
            ctx.data_mut(|d| d.insert_temp(move_key, Instant::now()));
        }
        let idle = self.fullscreen && ctx.data(|d| d.get_temp::<Instant>(move_key)).map(|t| t.elapsed().as_secs_f32() > 2.5).unwrap_or(true);
        if self.fullscreen {
            if idle && controlling.is_none() {
                ctx.set_cursor_icon(egui::CursorIcon::None);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            }
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ctx, |ui| {
            if !self.fullscreen {
                let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());
                ui.painter().rect_filled(hr, 0.0, th().bg);
                ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
                let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(hr.min + Vec2::new(16.0, 0.0), hr.max - Vec2::new(12.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
                hui.spacing_mut().item_spacing.x = 8.0;
                hui.label(icon(ic::VOLUME, 20.0).color(th().faint));
                hui.label(bold(&ch_name, ts::HEADER).color(th().strong));
                hui.label(RichText::new(format!("{} connected", members.len())).size(13.0).color(th().faint));
                hui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !in_room && ui.add(egui::Button::new(semibold("Join Voice", 14.0).color(Color32::WHITE)).fill(GREEN.gamma_multiply(0.85)).corner_radius(4.0).min_size(Vec2::new(0.0, 30.0))).clicked() {
                        acts.push(Act::JoinVoice(Some(cid)));
                    }
                });
            }
            let mut tiles: Vec<(u16, bool)> = Vec::new();
            match self.focused {
                Some(f) => tiles.push((f, true)),
                None => {
                    tiles.extend(watched.iter().map(|id| (*id, true)));
                    tiles.extend(members.iter().map(|m| (m.id, false)));
                }
            }
            let avail = if self.fullscreen { ui.available_rect_before_wrap() } else { ui.available_rect_before_wrap().shrink(10.0) };
            let avail = Rect::from_min_max(avail.min, egui::pos2(avail.max.x, avail.max.y - if self.fullscreen { 0.0 } else { 64.0 }));
            if tiles.is_empty() {
                ui.painter().text(avail.center(), Align2::CENTER_CENTER, "No one's here yet", FontId::proportional(18.0), th().faint);
            }
            let n = tiles.len().max(1);
            let (mut best, mut cols) = (0.0f32, 1usize);
            for c in 1..=n {
                let rows = n.div_ceil(c);
                let w = (avail.width() / c as f32).min(avail.height() / rows as f32 * 16.0 / 9.0);
                if w > best {
                    best = w;
                    cols = c;
                }
            }
            let rows = n.div_ceil(cols);
            let cell = Vec2::new(best, best * 9.0 / 16.0);
            let origin = avail.center() - Vec2::new(cell.x * cols as f32, cell.y * rows as f32) / 2.0;
            let solo = tiles.len() == 1 && self.fullscreen;
            for (i, (id, is_stream)) in tiles.iter().enumerate() {
                // a single fullscreen stream uses every pixel of the screen
                let r = if solo { avail } else { Rect::from_min_size(origin + Vec2::new((i % cols) as f32 * cell.x, (i / cols) as f32 * cell.y), cell).shrink(5.0) };
                let Some(user) = all.get(&(id & !crate::proto::CAM_BIT)) else { continue };
                let is_cam = id & crate::proto::CAM_BIT != 0;
                let resp = ui.interact(r, ui.id().with(("tile", *id, *is_stream)), Sense::click());
                let p = ui.painter();
                if *is_stream {
                    p.rect_filled(r, if solo { 0.0 } else { 10.0 }, Color32::from_rgb(0x08, 0x08, 0x0a));
                    let popped = self.popped.contains(id);
                    if popped {
                        p.text(r.center(), Align2::CENTER_CENTER, "Playing in its own window — close that window to bring it back", FontId::proportional(14.0), th().muted);
                    } else if *id == my_id && self.self_paused {
                        p.text(r.center(), Align2::CENTER_CENTER, "Your preview is paused while diskurt is in the background — viewers still see your stream", FontId::proportional(14.0), th().muted);
                    } else if let Some((t, _)) = self.textures.get(id) {
                        let ts = t.size_vec2();
                        let scale = (r.width() / ts.x).min(r.height() / ts.y);
                        let img_r = Rect::from_center_size(r.center(), ts * scale);
                        p.image(t.id(), img_r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                        if controlling == Some(*id) {
                            control_rect = Some((*id, img_r));
                        }
                    } else {
                        p.text(r.center(), Align2::CENTER_CENTER, "Connecting to stream…", FontId::proportional(15.0), th().muted);
                        ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    if let Some(ctl) = controllers.get(id).filter(|_| !idle) {
                        let who = all.get(ctl).map(|u| u.name.clone()).unwrap_or_default();
                        let mine = *ctl == my_id;
                        // small pill; in fullscreen it sits top-centre and fades with the rest
                        let txt = if mine { "Controlling · Esc to stop".to_string() } else { format!("{who} is controlling") };
                        let gal = p.layout_no_wrap(txt, semibold_font(12.0), Color32::WHITE);
                        let size = gal.size() + Vec2::new(26.0, 8.0);
                        let tag = if self.fullscreen { Rect::from_center_size(egui::pos2(r.center().x, r.top() + 18.0), size) } else { Rect::from_min_size(r.left_top() + Vec2::new(10.0, 10.0), size) };
                        p.rect_filled(tag, size.y / 2.0, if mine { th().accent.gamma_multiply(0.85) } else { Color32::from_black_alpha(170) });
                        p.circle_filled(tag.left_center() + Vec2::new(10.0, 0.0), 3.5, if mine { Color32::WHITE } else { RED });
                        p.galley(tag.min + Vec2::new(18.0, 4.0), gal, Color32::WHITE);
                    }
                    // name tag (hidden while a fullscreen stream is idle)
                    if !idle {
                    let font = FontId::new(12.5, FontFamily::Name("semibold".into()));
                    let gal = p.layout_no_wrap(user.name.clone(), font.clone(), Color32::WHITE);
                    let tag = Rect::from_min_size(r.left_bottom() + Vec2::new(10.0, -32.0), Vec2::new(gal.size().x + 56.0, 22.0));
                    p.rect_filled(tag, 6.0, Color32::from_black_alpha(170));
                    let live = Rect::from_min_size(tag.min + Vec2::new(4.0, 4.0), Vec2::new(36.0, 14.0));
                    p.rect_filled(live, 3.0, RED);
                    p.text(live.center(), Align2::CENTER_CENTER, "LIVE", FontId::new(9.5, FontFamily::Name("semibold".into())), Color32::WHITE);
                    p.text(tag.min + Vec2::new(46.0, 11.0), Align2::LEFT_CENTER, &user.name, font, Color32::WHITE);
                    let fresh = self.watch_started.get(id).map(|t| t.elapsed().as_secs_f32() < 5.0).unwrap_or(false);
                    if self.s.show_stats || ui.rect_contains_pointer(r) || fresh {
                        if let Some(v) = c.viewers.lock().get(id) {
                            let secs = v.started.elapsed().as_secs_f64().max(0.5);
                            let fps = v.decoded.load(Ordering::Relaxed) as f64 / secs;
                            let txt = if self.s.show_stats { stats.get(id).cloned().unwrap_or_default() } else { format!("{}p · {:.0} fps · {}", v.info.height, fps.min(v.info.fps as f64 + 1.0), v.info.codec) };
                            let gal = p.layout_no_wrap(txt, semibold_font(12.0), Color32::WHITE);
                            let pill = Rect::from_min_size(egui::pos2(r.right() - gal.size().x - 26.0, r.top() + 10.0), gal.size() + Vec2::new(16.0, 8.0));
                            p.rect_filled(pill, pill.height() / 2.0, Color32::from_black_alpha(160));
                            p.galley(pill.min + Vec2::new(8.0, 4.0), gal, Color32::WHITE);
                            if fresh {
                                ctx.request_repaint_after(std::time::Duration::from_millis(250));
                            }
                        }
                    }
                    }
                    // hover controls: volume, fullscreen, pop out, remote control, stop watching
                    if ui.rect_contains_pointer(r) && controlling != Some(*id) && !idle {
                        let bar = Rect::from_min_size(egui::pos2(r.right() - 440.0, r.bottom() - 40.0), Vec2::new(430.0, 32.0));
                        let mut bu = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center)));
                        egui::Frame::new().fill(Color32::from_black_alpha(190)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(6, 1)).show(&mut bu, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if icon_btn(ui, ic::X, th().text, "Stop watching").clicked() {
                                acts.push(Act::Watch(*id, false));
                            }
                            if !is_cam && *id != my_id && !controllers.contains_key(id) && ui.add(egui::Button::new(RichText::new("Request control").size(12.5).color(Color32::WHITE)).fill(th().accent.gamma_multiply(0.8))).on_hover_text("Ask to use their mouse and keyboard (they have to allow it)").clicked() {
                                if let Some(c) = &self.client {
                                    c.request_control(*id);
                                }
                                self.toasts.push(("Remote control".into(), format!("Asked {} — waiting for them to allow it", user.name), Instant::now(), th().accent));
                            }
                            if icon_btn(ui, ic::PIP, th().text, if popped { "Bring back into diskurt" } else { "Pop out — stays on top of other apps" }).clicked() {
                                if popped {
                                    self.popped.remove(id);
                                } else {
                                    self.popped.insert(*id);
                                    if self.fullscreen {
                                        self.fullscreen = false;
                                        super::win_fullscreen(false);
                                    }
                                }
                            }
                            let (g, tip) = if self.fullscreen { (ic::MINIMIZE, "Exit fullscreen (Esc)") } else { (ic::MAXIMIZE, "Fullscreen") };
                            if icon_btn(ui, g, th().text, tip).clicked() {
                                self.fullscreen = !self.fullscreen;
                                super::win_fullscreen(self.fullscreen);
                                self.focused = Some(*id);
                            }
                            if user.stream.as_ref().map(|s| s.has_audio).unwrap_or(false) || true {
                                let v = self.s.stream_volumes.entry(user.name.clone()).or_insert(1.0);
                                ui.add(egui::Slider::new(v, 0.0..=8.0).show_value(false)).on_hover_text(format!("Stream volume {:.0}%", *v * 100.0));
                                ui.label(icon(if *v <= 0.001 { ic::VOLUME_X } else { ic::VOLUME }, 15.0).color(th().text));
                            }
                        });
                    }
                    if resp.double_clicked() {
                        self.fullscreen = !self.fullscreen;
                        super::win_fullscreen(self.fullscreen);
                        self.focused = Some(*id);
                    } else if resp.clicked() && !self.fullscreen {
                        self.focused = if self.focused.is_some() { None } else { Some(*id) };
                    }
                } else {
                    let speaking = shared.as_ref().map(|s| if *id == my_id { s.transmitting.load(Ordering::Relaxed) } else { s.is_speaking(*id) }).unwrap_or(false);
                    let col = user_color(*id, user.color);
                    p.rect_filled(r, 10.0, Color32::from_rgb(0x15, 0x15, 0x18));
                    p.rect_filled(r.shrink(1.0), 10.0, col.gamma_multiply(0.12));
                    if speaking {
                        p.rect_stroke(r, 10.0, Stroke::new(2.5_f32, GREEN), egui::StrokeKind::Inside);
                    }
                    let rad = (r.height() * 0.2).clamp(22.0, 52.0);
                    draw_avatar(p, r.center(), rad * 2.0, *id, user.color, &user.name, false, None, th().bg);
                    let mut label = user.name.clone();
                    if *id == my_id {
                        label.push_str(" (you)");
                    }
                    let font = FontId::new(13.0, FontFamily::Name("semibold".into()));
                    let gal = p.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE);
                    let icons_w = (user.muted as u8 + user.deafened as u8) as f32 * 18.0;
                    let tag = Rect::from_min_size(r.left_bottom() + Vec2::new(10.0, -32.0), Vec2::new(gal.size().x + 16.0 + icons_w, 22.0));
                    p.rect_filled(tag, 6.0, Color32::from_black_alpha(150));
                    p.text(tag.left_center() + Vec2::new(8.0, 0.0), Align2::LEFT_CENTER, label, font, Color32::WHITE);
                    let mut x = tag.left() + 8.0 + gal.size().x + 6.0;
                    let ic_font = FontId::new(12.0, FontFamily::Name("icons".into()));
                    if user.muted {
                        p.text(egui::pos2(x, tag.center().y), Align2::LEFT_CENTER, ic::MIC_OFF, ic_font.clone(), RED);
                        x += 18.0;
                    }
                    if user.deafened {
                        p.text(egui::pos2(x, tag.center().y), Align2::LEFT_CENTER, ic::HEADPHONE_OFF, ic_font, RED);
                    }
                    let mut by = rad + 28.0;
                    if user.stream.is_some() && !watched.contains(id) {
                        let br = Rect::from_center_size(r.center() + Vec2::new(0.0, by), Vec2::new(150.0, 32.0));
                        let label = if in_room { "Watch Stream" } else { "Join to Watch" };
                        if ui.put(br, egui::Button::new(semibold(label, 13.5).color(Color32::WHITE)).fill(th().accent).corner_radius(8.0)).clicked() {
                            if !in_room {
                                acts.push(Act::JoinVoice(Some(cid)));
                            }
                            acts.push(Act::Watch(*id, true));
                        }
                        by += 40.0;
                    }
                    let cam_id = *id | crate::proto::CAM_BIT;
                    if user.camera.is_some() && !watched.contains(&cam_id) {
                        let br = Rect::from_center_size(r.center() + Vec2::new(0.0, by), Vec2::new(150.0, 32.0));
                        if ui.put(br, egui::Button::new(semibold("Watch Camera", 13.5).color(Color32::WHITE)).fill(th().active).corner_radius(8.0)).clicked() {
                            acts.push(Act::Watch(cam_id, true));
                        }
                    } else if resp.clicked() {
                        self.profile_card = Some((*id, r.center()));
                    }
                }
            }
            // control bar
            if !self.fullscreen && in_room {
                let bar = Rect::from_center_size(egui::pos2(avail.center().x, avail.bottom() + 34.0), Vec2::new(284.0, 48.0));
                let mut bu = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
                egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(24.0).inner_margin(egui::Margin::symmetric(10, 5)).show(&mut bu, |ui| {
                    let round = |ui: &mut egui::Ui, g: &str, fill: Color32, tip: &str| {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                        ui.painter().circle_filled(rect.center(), 19.0, if resp.hovered() { fill.gamma_multiply(1.3) } else { fill });
                        ui.painter().text(rect.center(), Align2::CENTER_CENTER, g, FontId::new(17.0, FontFamily::Name("icons".into())), Color32::WHITE);
                        resp.on_hover_text(tip)
                    };
                    if round(ui, if self.muted { ic::MIC_OFF } else { ic::MIC }, if self.muted { RED } else { th().active }, "Mute").clicked() {
                        acts.push(Act::ToggleMute);
                    }
                    if round(ui, if self.deafened { ic::HEADPHONE_OFF } else { ic::HEADPHONES }, if self.deafened { RED } else { th().active }, "Deafen").clicked() {
                        acts.push(Act::ToggleDeafen);
                    }
                    let enabled = self.ffmpeg_ok;
                    if ui.add_enabled_ui(enabled, |ui| round(ui, if streaming { ic::SCREEN_SHARE_OFF } else { ic::SCREEN_SHARE }, if streaming { GREEN } else { th().active }, if streaming { "Stop streaming" } else { "Share your screen" })).inner.on_disabled_hover_text("Screen share needs ffmpeg — restart diskurt from its shortcut and it downloads it").clicked() {
                        acts.push(Act::Stream);
                    }
                    let cam_off = self.s.camera_disabled && !camming;
                    let cr = round(ui, if camming { ic::VIDEO } else { ic::VIDEO_OFF }, if camming { GREEN } else if cam_off { RED.gamma_multiply(0.6) } else { th().active }, if camming { "Turn camera off" } else if cam_off { "Camera disabled · right-click to enable" } else { "Turn camera on" });
                    if cr.clicked() {
                        acts.push(Act::Camera);
                    }
                    cr.context_menu(|ui| {
                        if menu_item(ui, ic::VIDEO_OFF, if self.s.camera_disabled { "Enable Camera" } else { "Disable Camera" }, th().text) {
                            self.s.camera_disabled = !self.s.camera_disabled;
                            if self.s.camera_disabled && camming {
                                acts.push(Act::Camera);
                            }
                            ui.close_menu();
                        }
                        if menu_item(ui, ic::SETTINGS, "Camera Settings", th().text) {
                            acts.push(Act::Settings(Tab::Camera));
                            ui.close_menu();
                        }
                    });
                    if round(ui, ic::PHONE_OFF, RED, "Disconnect").clicked() {
                        acts.push(Act::JoinVoice(None));
                        if streaming {
                            acts.push(Act::Stream);
                        }
                    }
                });
            }
        });
        if let Some((sid, rect)) = control_rect {
            self.control_input(ctx, sid, rect);
        } else {
            release_clip();
        }
        if control_rect.is_some() {
        } else if self.fullscreen && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.fullscreen = false;
            super::win_fullscreen(false);
        }
    }

    /// While I control someone's screen: forward mouse and keyboard over their picture.
    /// Esc leaves remote control.
    fn control_input(&mut self, ctx: &egui::Context, sid: u16, img: Rect) {
        use crate::proto::InputEv;
        let Some(c) = &self.client else { return };
        let mut out: Vec<InputEv> = Vec::new();
        let mut stop = false;
        let (pos, events, mods) = ctx.input(|i| (i.pointer.hover_pos(), i.events.clone(), i.modifiers));
        if let Some(p) = pos.filter(|p| img.contains(*p)) {
            let n = ((p.x - img.left()) / img.width(), (p.y - img.top()) / img.height());
            if self.control_last.1 != Some(n) && self.control_last.0.elapsed().as_millis() >= 12 {
                out.push(InputEv::Move { x: n.0, y: n.1 });
                self.control_last.1 = Some(n);
                self.control_last.0 = Instant::now();
            }
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        // modifier keys don't arrive as key events; send their changes
        let last = self.control_last.2;
        for (was, now, vk) in [(last.ctrl, mods.ctrl, 0x11u16), (last.shift, mods.shift, 0x10), (last.alt, mods.alt, 0x12)] {
            if was != now {
                out.push(InputEv::Key { vk, down: now });
            }
        }
        self.control_last.2 = mods;
        for e in &events {
            match e {
                egui::Event::PointerButton { pos, button, pressed, .. } if img.contains(*pos) => {
                    let b = match button {
                        egui::PointerButton::Primary => 0,
                        egui::PointerButton::Secondary => 1,
                        egui::PointerButton::Middle => 2,
                        _ => continue,
                    };
                    out.push(InputEv::Button { b, down: *pressed });
                }
                egui::Event::MouseWheel { delta, unit, .. } if pos.map(|p| img.contains(p)).unwrap_or(false) => {
                    let k = match unit {
                        egui::MouseWheelUnit::Line => 1.0,
                        egui::MouseWheelUnit::Page => 3.0,
                        egui::MouseWheelUnit::Point => 1.0 / 40.0,
                    };
                    out.push(InputEv::Wheel { dx: delta.x * k, dy: delta.y * k });
                }
                egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => stop = true,
                egui::Event::Key { key, pressed, modifiers, .. } => {
                    let vk = crate::remote::vk_of(*key);
                    // real key presses (scan codes) so games see WASD etc.
                    let _ = modifiers;
                    if vk != 0 {
                        out.push(InputEv::Key { vk, down: *pressed });
                    }
                }
                // characters without a key of their own (ç, ğ, emoji…) go as text
                egui::Event::Text(t) if !mods.ctrl && !mods.alt && !t.is_ascii() => out.push(InputEv::Text(t.clone())),
                egui::Event::Copy => out.extend([InputEv::Key { vk: 0x43, down: true }, InputEv::Key { vk: 0x43, down: false }]),
                egui::Event::Cut => out.extend([InputEv::Key { vk: 0x58, down: true }, InputEv::Key { vk: 0x58, down: false }]),
                egui::Event::Paste(t) => out.push(InputEv::Text(t.clone())),
                _ => {}
            }
        }
        // keep diskurt's own shortcuts from reacting while controlling
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_))));
        for ev in out {
            c.send_input(sid, ev);
        }
        // keep the mouse inside the stream while controlling
        let (ppp, origin, focused) = ctx.input(|i| (i.pixels_per_point, i.viewport().inner_rect.map(|r| r.min).unwrap_or_default(), i.viewport().focused.unwrap_or(true)));
        if focused && !stop {
            let r = windows_sys::Win32::Foundation::RECT {
                left: ((origin.x + img.left()) * ppp) as i32 + 1,
                top: ((origin.y + img.top()) * ppp) as i32 + 1,
                right: ((origin.x + img.right()) * ppp) as i32 - 1,
                bottom: ((origin.y + img.bottom()) * ppp) as i32 - 1,
            };
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::ClipCursor(&r);
            }
            CLIPPED.store(true, Ordering::SeqCst);
        } else {
            release_clip();
        }
        if stop {
            release_clip();
            for vk in [0x11u16, 0x10, 0x12] {
                c.send_input(sid, InputEv::Key { vk, down: false });
            }
            c.stop_control(sid);
            self.control_last = (Instant::now(), None, egui::Modifiers::NONE);
        }
        ctx.request_repaint();
    }

    /// Picture-in-picture: a watched stream floats over chat; drag it anywhere, click to open the stage.
    pub(super) fn mini_player(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let me = c.my_id();
        let Some((id, tex)) = self.textures.iter().map(|(k, v)| (*k, v.0.clone())).find(|(k, _)| *k & !crate::proto::CAM_BIT != me && c.is_watching(*k) && !self.popped.contains(k)) else { return };
        let (name, voice) = c.session.lock().users.get(&id).map(|u| (u.name.clone(), u.voice)).unwrap_or_default();
        let screen = ctx.screen_rect();
        let right = if self.s.show_members && self.mode == super::home::Mode::Server { SIDEBAR_W } else { 0.0 };
        let pw = self.s.pip_size.clamp(240.0, 960.0);
        let size = Vec2::new(pw, pw * 9.0 / 16.0);
        let default = egui::pos2(screen.right() - right - size.x - 24.0, screen.bottom() - size.y - 90.0);
        let area = egui::Area::new(egui::Id::new("pip")).default_pos(self.s.pip_pos.map(|p| egui::pos2(p.0, p.1)).unwrap_or(default)).movable(true).constrain(true).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new().fill(Color32::BLACK).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                let (r, resp) = ui.allocate_exact_size(size, Sense::click());
                let ts = tex.size_vec2();
                let scale = (r.width() / ts.x).min(r.height() / ts.y);
                ui.painter().image(tex.id(), Rect::from_center_size(r.center(), ts * scale), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                if ui.rect_contains_pointer(r) {
                    ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), 30.0)), egui::CornerRadius { nw: 10, ne: 10, ..Default::default() }, Color32::from_black_alpha(150));
                    ui.painter().text(r.left_top() + Vec2::new(10.0, 15.0), Align2::LEFT_CENTER, format!("● {name}"), FontId::new(12.0, FontFamily::Name("semibold".into())), Color32::WHITE);
                    // pop out into its own always-on-top window (stays over games and other apps)
                    let po = Rect::from_center_size(r.right_top() + Vec2::new(-44.0, 15.0), Vec2::splat(22.0));
                    let por = ui.interact(po, egui::Id::new("pip-pop"), Sense::click());
                    ui.painter().text(po.center(), Align2::CENTER_CENTER, ic::PIP, icon_font(14.0), if por.hovered() { th().accent } else { Color32::WHITE });
                    if por.on_hover_text("Pop out — stays on top of other apps").clicked() {
                        self.popped.insert(id);
                        return;
                    }
                    // resize handle
                    let rh = Rect::from_min_size(r.right_bottom() - Vec2::splat(18.0), Vec2::splat(18.0));
                    let rr = ui.interact(rh, egui::Id::new("pip-resize"), Sense::drag());
                    ui.painter().line_segment([rh.right_top() + Vec2::new(-3.0, 4.0), rh.left_bottom() + Vec2::new(4.0, -3.0)], Stroke::new(1.5_f32, Color32::WHITE));
                    ui.painter().line_segment([rh.right_top() + Vec2::new(-3.0, 10.0), rh.left_bottom() + Vec2::new(10.0, -3.0)], Stroke::new(1.5_f32, Color32::WHITE));
                    if rr.hovered() || rr.dragged() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                    }
                    if rr.dragged() {
                        self.s.pip_size = (self.s.pip_size + rr.drag_delta().x).clamp(240.0, 960.0);
                    }
                    let x = Rect::from_center_size(r.right_top() + Vec2::new(-16.0, 15.0), Vec2::splat(22.0));
                    let xr = ui.interact(x, egui::Id::new("pip-close"), Sense::click());
                    ui.painter().text(x.center(), Align2::CENTER_CENTER, ic::X, FontId::new(14.0, FontFamily::Name("icons".into())), if xr.hovered() { RED } else { Color32::WHITE });
                    if xr.on_hover_text("Stop watching").clicked() {
                        if let Some(c) = &self.client {
                            c.watch(id, false);
                        }
                        return;
                    }
                }
                if resp.clicked() {
                    if let Some(v) = voice {
                        self.view = View::Voice(v);
                    }
                    self.mode = super::home::Mode::Server;
                    self.focused = Some(id);
                }
            });
        });
        let p = area.response.rect.min;
        if self.s.pip_pos.map(|q| (q.0 - p.x).abs() > 1.0 || (q.1 - p.y).abs() > 1.0).unwrap_or(true) && area.response.rect.area() > 0.0 {
            self.s.pip_pos = Some((p.x, p.y));
        }
    }
    fn new_channel_dialog(&mut self, ctx: &egui::Context) {
        let Some((mut name, voice)) = self.new_channel.take() else { return };
        let mut open = true;
        let mut done = false;
        egui::Window::new(if voice { "Create voice channel" } else { "Create text channel" })
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .open(&mut open)
            .show(ctx, |ui| {
                section(ui, "CHANNEL NAME");
                let r = ui.add(egui::TextEdit::singleline(&mut name).hint_text(if voice { "Chill Zone" } else { "new-channel" }).desired_width(300.0).margin(Vec2::new(10.0, 8.0)));
                r.request_focus();
                ui.add_space(6.0);
                if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.add(egui::Button::new(semibold("Create", 14.0).color(Color32::WHITE)).fill(th().accent)).clicked() {
                    done = true;
                }
            });
        if done {
            if let Some(c) = &self.client {
                c.send(C2S::CreateChannel { name, voice });
            }
        } else if open {
            self.new_channel = Some((name, voice));
        }
    }
}
static CLIPPED: AtomicBool = AtomicBool::new(false);

/// Let the mouse leave the stream again.
pub fn release_clip() {
    if CLIPPED.swap(false, Ordering::SeqCst) {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::ClipCursor(std::ptr::null());
        }
    }
}

fn link_blue() -> Color32 {
    if th().dark { Color32::from_rgb(0x93, 0xc5, 0xfd) } else { th().accent }
}

/// One autocomplete row.
pub(super) struct Suggestion {
    pub lead: SugLead,
    pub label: String,
    pub sub: String,
    pub insert: String,
}

pub(super) enum SugLead {
    Avatar(u16, u32, String, u8),
    Emoji(String),
    Icon(&'static str),
}

impl App {
    /// Candidates for the word being typed: "@na" → members, ":fi" → emoji, "#ge" → channels.
    pub(super) fn suggestions(&self, word: &str) -> (&'static str, Vec<Suggestion>) {
        let mut out = Vec::new();
        if let Some(q) = word.strip_prefix('@') {
            let q = q.to_lowercase();
            if let Some(c) = &self.client {
                let ss = c.session.lock();
                let mut users: Vec<&UserInfo> = ss.users.values().filter(|u| u.name.to_lowercase().contains(&q)).collect();
                users.sort_by_key(|u| (!u.name.to_lowercase().starts_with(&q), u.name.to_lowercase()));
                for u in users.into_iter().take(8) {
                    out.push(Suggestion { lead: SugLead::Avatar(u.id, u.color, u.name.clone(), u.presence), label: u.name.clone(), sub: if u.status.is_empty() { String::new() } else { u.status.clone() }, insert: format!("@{}", u.name) });
                }
            }
            for (k, d) in [("everyone", "Notify everyone who has access to this channel"), ("here", "Notify everyone online in this channel")] {
                if k.starts_with(&q) {
                    out.push(Suggestion { lead: SugLead::Icon(ic::USERS), label: format!("@{k}"), sub: d.into(), insert: format!("@{k}") });
                }
            }
            return ("Members", out);
        }
        if word.len() >= 3 && word.starts_with(':') && !word[1..].contains(':') {
            for (k, v) in emoji::suggest(word).into_iter().take(8) {
                out.push(Suggestion { lead: SugLead::Emoji(v.to_string()), label: k, sub: String::new(), insert: v.to_string() });
            }
            return ("Emoji matching", out);
        }
        if let Some(q) = word.strip_prefix('#') {
            let q = q.to_lowercase();
            if let Some(c) = &self.client {
                for ch in c.session.lock().channels.iter().filter(|c| !c.voice && c.name.to_lowercase().contains(&q)).take(8) {
                    out.push(Suggestion { lead: SugLead::Icon(ic::HASH), label: ch.name.clone(), sub: String::new(), insert: format!("#{}", ch.name) });
                }
            }
            return ("Text Channels", out);
        }
        ("", out)
    }
}

/// The popup above the composer (Discord's): a title, then rows with avatar/emoji, name and a
/// faint hint on the right. Returns the clicked row's insert text.
pub(super) fn autocomplete_popup(ctx: &egui::Context, composer: Rect, title: &str, items: &[Suggestion], sel: usize) -> Option<String> {
    let mut picked = None;
    let row_h = 40.0;
    let h = 36.0 + items.len() as f32 * row_h + 8.0;
    let pos = composer.left_top() - Vec2::new(0.0, h + 6.0);
    egui::Area::new(egui::Id::new("autocomplete-popup")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
        egui::Frame::new().fill(th().card.to_opaque().lerp_to_gamma(Color32::BLACK, if th().dark { 0.12 } else { 0.0 })).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).inner_margin(egui::Margin { left: 8, right: 8, top: 8, bottom: 8 }).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
            ui.set_width(composer.width() - 16.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(semibold(title, 12.0).color(th().muted));
            });
            ui.add_space(8.0);
            for (i, it) in items.iter().enumerate() {
                let w = ui.available_width();
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, row_h), Sense::click());
                let on = i == sel || resp.hovered();
                if on {
                    ui.painter().rect_filled(r, 4.0, th().active.to_opaque());
                }
                let p = ui.painter();
                let lc = r.left_center() + Vec2::new(22.0, 0.0);
                match &it.lead {
                    SugLead::Avatar(id, color, name, pres) => draw_avatar(p, lc, 24.0, *id, *color, name, false, Some(presence_color(*pres)), if on { th().active.to_opaque() } else { th().card.to_opaque() }),
                    SugLead::Emoji(e) => {
                        emoji::paint(ui, Rect::from_center_size(lc, Vec2::splat(22.0)), e);
                    }
                    SugLead::Icon(g) => {
                        p.text(lc, Align2::CENTER_CENTER, *g, icon_font(18.0), th().muted);
                    }
                }
                let p = ui.painter();
                p.text(r.left_center() + Vec2::new(44.0, 0.0), Align2::LEFT_CENTER, &it.label, FontId::new(15.0, FontFamily::Name("semibold".into())), if on { th().strong } else { th().text });
                if !it.sub.is_empty() {
                    let sub: String = it.sub.chars().take(60).collect();
                    p.text(r.right_center() - Vec2::new(10.0, 0.0), Align2::RIGHT_CENTER, sub, FontId::proportional(13.0), th().faint);
                }
                if resp.clicked() {
                    picked = Some(it.insert.clone());
                }
            }
        });
    });
    picked
}

/// A reaction chip: emoji + count, accent-tinted when I've reacted (Discord's look).
pub(super) fn reaction_pill(ui: &mut egui::Ui, e: &str, n: usize, mine: bool) -> egui::Response {
    let count = n.to_string();
    let gal = ui.painter().layout_no_wrap(count.clone(), FontId::new(14.0, FontFamily::Name("semibold".into())), Color32::WHITE);
    let w = 8.0 + 18.0 + 6.0 + gal.size().x + 9.0;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
    let (fill, stroke) = if mine { (th().accent.gamma_multiply(0.18), th().accent) } else if resp.hovered() { (th().active.to_opaque(), th().border.to_opaque().lerp_to_gamma(th().faint, 0.5)) } else { (th().panel.to_opaque(), Color32::TRANSPARENT) };
    ui.painter().rect(r, 8.0, fill, Stroke::new(1.0_f32, stroke), egui::StrokeKind::Inside);
    let ec = r.left_center() + Vec2::new(8.0 + 9.0, 0.0);
    if !emoji::paint(ui, Rect::from_center_size(ec, Vec2::splat(18.0)), e) {
        ui.painter().text(ec, Align2::CENTER_CENTER, e, FontId::proportional(15.0), th().text);
    }
    ui.painter().text(r.left_center() + Vec2::new(8.0 + 18.0 + 6.0, 0.0), Align2::LEFT_CENTER, count, FontId::new(14.0, FontFamily::Name("semibold".into())), if mine { th().strong } else { th().muted });
    resp
}
