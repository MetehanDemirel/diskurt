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
    Send(C2S),
    JoinVoice(Option<u32>),
    Watch(u16, bool),
    Download(crate::proto::FileMeta),
    Attach(u32),
    ToggleMute,
    ToggleDeafen,
    Stream,
    Leave,
    Settings(Tab),
    Fetch(crate::proto::FileMeta),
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

fn full_time(ts: u64, h24: bool) -> String {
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
fn flash_taskbar() {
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

pub fn draw_avatar(p: &egui::Painter, center: Pos2, size: f32, id: u16, color: u32, name: &str, speaking: bool, dot: Option<Color32>, ring_bg: Color32) {
    let col = user_color(id, color);
    p.circle_filled(center, size / 2.0, col);
    if speaking {
        p.circle_stroke(center, size / 2.0 + 1.5, Stroke::new(2.5_f32, GREEN));
    }
    let init = name.chars().next().unwrap_or('?').to_uppercase().to_string();
    p.text(center, Align2::CENTER_CENTER, init, FontId::new(size * 0.44, FontFamily::Name("semibold".into())), Color32::WHITE);
    if let Some(d) = dot {
        let c = center + Vec2::splat(size * 0.36);
        p.circle_filled(c, size * 0.17 + 2.0, ring_bg);
        p.circle_filled(c, size * 0.17, d);
    }
}

fn avatar(ui: &mut egui::Ui, u: &UserInfo, size: f32, speaking: bool, dot: bool, ring_bg: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    draw_avatar(ui.painter(), rect.center(), size, u.id, u.color, &u.name, speaking, dot.then_some(presence_color(u.presence)), ring_bg);
    resp
}

/// Profile card contents (also used as the live preview in settings).
pub fn profile_card_body(ui: &mut egui::Ui, u: &UserInfo) {
    let w = 300.0;
    let col = user_color(u.id, u.color);
    egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).show(ui, |ui| {
        ui.set_width(w);
        let (banner, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
        ui.painter().rect_filled(banner, egui::CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 }, col.gamma_multiply(0.55));
        draw_avatar(ui.painter(), banner.left_bottom() + Vec2::new(46.0, 4.0), 64.0, u.id, u.color, &u.name, false, Some(presence_color(u.presence)), th().card);
        ui.add_space(40.0);
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 14 }).show(ui, |ui| {
            ui.set_width(w - 32.0);
            ui.label(semibold(&u.name, 18.0).color(th().strong));
            ui.horizontal(|ui| {
                ui.label(RichText::new("●").small().color(presence_color(u.presence)));
                let p = ["Online", "Idle", "Do Not Disturb"][u.presence.min(2) as usize];
                ui.label(RichText::new(if u.status.is_empty() { p.to_string() } else { format!("{p} · {}", u.status) }).small().color(th().muted));
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                let badge = |ui: &mut egui::Ui, t: &str, c: Color32| {
                    egui::Frame::new().stroke(Stroke::new(1.0_f32, c)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 1)).show(ui, |ui| {
                        ui.label(RichText::new(t).small().color(c));
                    });
                };
                match u.rank() {
                    3 => badge(ui, "Host", GREEN),
                    2 => badge(ui, "Admin", Color32::from_rgb(0xf9, 0x73, 0x16)),
                    1 => badge(ui, "Moderator", Color32::from_rgb(0x38, 0xbd, 0xf8)),
                    _ => badge(ui, "Member", th().muted),
                }
                if u.stream.is_some() {
                    badge(ui, "Live", RED);
                }
            });
            if !u.about.is_empty() {
                ui.add_space(8.0);
                ui.label(semibold("ABOUT ME", 11.0).color(th().faint));
                ui.label(RichText::new(&u.about).color(th().text));
            }
            if u.joined > 0 {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("In this session since {}", full_time(u.joined, true))).small().color(th().faint));
            }
        });
    });
}

/// Twemoji button for pickers; returns true when clicked.
fn emoji_button(ui: &mut egui::Ui, e: &str, size: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size + 8.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6.0, th().active);
    }
    match emoji::texture(ui.ctx(), e) {
        Some(tx) => {
            let s = if resp.hovered() { size + 2.0 } else { size };
            ui.painter().image(tx.id(), Rect::from_center_size(r.center(), Vec2::splat(s)), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            ui.painter().text(r.center(), Align2::CENTER_CENTER, e, FontId::proportional(size * 0.8), th().text);
        }
    }
    resp.clicked()
}

fn row(ui: &mut egui::Ui, selected: bool, h: f32) -> (Rect, egui::Response) {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if selected || resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, if selected { th().active } else { th().hover });
    }
    (rect, resp)
}

impl App {
    pub(super) fn session(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let disc = c.session.lock().disconnected.clone();
        if let Some(r) = disc {
            self.leave();
            self.error = Some(format!("Disconnected — {r}"));
            return;
        }
        {
            let mut ss = c.session.lock();
            let valid = match self.view {
                View::Text(id) | View::Voice(id) => ss.channels.iter().any(|ch| ch.id == id),
            };
            if !valid {
                self.view = View::Text(ss.channels.iter().find(|c| !c.voice).map(|c| c.id).unwrap_or(0));
            }
            if let View::Text(id) = self.view {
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
        self.upload_frames(ctx);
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
            if self.s.show_members && matches!(self.view, View::Text(_)) {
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
        self.profile_popup(ctx, &mut acts);
        self.new_channel_dialog(ctx);
        self.go_live_dialog(ctx);
        self.image_viewer(ctx);
        if let View::Text(cid) = self.view {
            let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
            if let Some(c) = &self.client {
                for p in dropped {
                    c.share_file(cid, p, &self.s);
                }
            }
        }
        self.apply(acts);
        self.draw_toasts(ctx);
    }

    pub(super) fn toast(&mut self, title: &str, body: &str, color: Color32) {
        self.toasts.push((title.to_string(), body.chars().take(220).collect(), Instant::now(), color));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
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
                egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).inner_margin(12.0).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_width(306.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(4.0, 34.0), Sense::hover());
                        ui.painter().rect_filled(r, 2.0, *col);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(semibold(title.as_str(), 13.5).color(th().strong));
                            ui.label(RichText::new(body.as_str()).size(12.5).color(th().muted));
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
    fn go_live_dialog(&mut self, ctx: &egui::Context) {
        let Some(mons) = self.go_live.clone() else { return };
        let mut open = true;
        let mut go = false;
        let radmin = self.over_radmin();
        egui::Window::new("Go Live").collapsible(false).resizable(false).anchor(Align2::CENTER_CENTER, Vec2::ZERO).open(&mut open).show(ctx, |ui| {
            ui.set_width(440.0);
            section(ui, "SCREEN");
            if mons.is_empty() {
                ui.label(RichText::new("Couldn't list screens — using screen #1.").color(th().muted));
            }
            ui.horizontal_wrapped(|ui| {
                for (i, label) in &mons {
                    let sel = self.s.monitor == *i;
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(136.0, 84.0), Sense::click());
                    let p = ui.painter();
                    p.rect_filled(r, 8.0, if sel { th().accent.gamma_multiply(0.25) } else { th().panel });
                    p.rect_stroke(r, 8.0, Stroke::new(if sel { 2.0_f32 } else { 1.0_f32 }, if sel { th().accent } else { th().border }), egui::StrokeKind::Inside);
                    p.text(r.center() - Vec2::new(0.0, 10.0), Align2::CENTER_CENTER, ic::MONITOR, FontId::new(26.0, FontFamily::Name("icons".into())), if sel { th().strong } else { th().muted });
                    p.text(r.center() + Vec2::new(0.0, 22.0), Align2::CENTER_CENTER, label, FontId::proportional(11.5), th().text);
                    if resp.clicked() {
                        self.s.monitor = *i;
                    }
                }
            });
            ui.add_space(8.0);
            section(ui, "QUALITY");
            ui.horizontal_wrapped(|ui| {
                let s = &mut self.s;
                let mut opt = |ui: &mut egui::Ui, label: &str, h: u32, fps: u32, kbps: u32| {
                    let on = s.out_height == h && s.fps == fps && s.bitrate_kbps == kbps;
                    if ui.add(egui::Button::new(label).fill(if on { th().accent } else { th().active })).clicked() {
                        (s.out_height, s.fps, s.bitrate_kbps) = (h, fps, kbps);
                    }
                };
                opt(ui, "1080p 45 · Radmin", 1080, 45, 2_500);
                opt(ui, "1080p 60 · Radmin", 1080, 60, 2_800);
                opt(ui, "1080p 60 · fast", 1080, 60, 8_000);
                opt(ui, "1440p 60 · LAN", 1440, 60, 25_000);
            });
            ui.label(RichText::new(format!("{}p · {} fps · {:.1} Mbps · {}", if self.s.out_height == 0 { "native".into() } else { self.s.out_height.to_string() }, self.s.fps, self.s.bitrate_kbps as f32 / 1000.0, video::codec_name(&self.s.encoder))).small().color(th().faint));
            if radmin && self.s.bitrate_kbps > RADMIN_SAFE_KBPS {
                warn(ui, "This is more than Radmin usually carries (~2.5–3 Mbps) — viewers may stutter.");
            }
            ui.add_space(6.0);
            ui.checkbox(&mut self.s.share_audio, "Share sound (everything except diskurt)");
            ui.add_space(8.0);
            if ui.add(egui::Button::new(semibold("Go Live", 15.0).color(Color32::WHITE)).fill(th().accent).corner_radius(8.0).min_size(Vec2::new(440.0, 38.0))).clicked() {
                go = true;
            }
        });
        if go {
            self.go_live = None;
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
                    t.0.set(img, egui::TextureOptions::LINEAR);
                    t.1 = f.seq;
                }
                None => {
                    let t = ctx.load_texture(format!("s{id}"), img, egui::TextureOptions::LINEAR);
                    self.textures.insert(*id, (t, f.seq));
                }
            }
        }
    }

    fn apply(&mut self, acts: Vec<Act>) {
        for a in acts {
            match &a {
                Act::Leave => {
                    self.leave();
                    return;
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
                    c.watch(u, on);
                    self.focused = if on { Some(u) } else { None };
                }
                Act::Download(f) => {
                    if let Some(p) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                        c.files.download(f.addr, f.id, f.name, f.size, p);
                    }
                }
                Act::Fetch(f) => c.fetch(f.id, &f.name, f.size),
                Act::Attach(ch) => {
                    if let Some(p) = rfd::FileDialog::new().pick_file() {
                        c.share_file(ch, p, &settings);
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
        let owner = me.as_ref().map(|u| u.host).unwrap_or(false);
        let my_voice = me.as_ref().and_then(|u| u.voice);
        let channels: Vec<Channel> = ss.channels.clone();
        let users: Vec<UserInfo> = ss.users.values().cloned().collect();
        let unread = ss.unread.clone();
        let mentions = ss.mentions.clone();
        let ping = ss.ping_ms;
        drop(ss);
        let host_name = users.iter().find(|u| u.host).map(|u| u.name.clone()).unwrap_or_else(|| "host".into());
        let shared = c.audio.as_ref().map(|a| a.shared.clone());
        let streaming = c.streamer.is_some();
        let watching: Vec<u16> = users.iter().filter(|u| c.is_watching(u.id)).map(|u| u.id).collect();
        let invite = self.invite();
        let ffmpeg_ok = self.ffmpeg_ok;
        let my_id = me.as_ref().map(|u| u.id).unwrap_or(0);
        let speaking = |id: u16| shared.as_ref().map(|s| if id == my_id { s.transmitting.load(Ordering::Relaxed) && my_voice.is_some() } else { s.is_speaking(id) }).unwrap_or(false);

        egui::SidePanel::left("sidebar").exact_width(248.0).resizable(false).frame(egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border))).show(ctx, |ui| {
            // header
            egui::Frame::new().inner_margin(egui::Margin { left: 14, right: 8, top: 10, bottom: 10 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(semibold(format!("{host_name}'s server"), 15.0).color(th().strong));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button(icon(ic::MENU, 17.0).color(th().muted), |ui| {
                            ui.set_min_width(200.0);
                            if ui.button(RichText::new(format!("Copy invite  ·  {invite}"))).clicked() {
                                ui.ctx().copy_text(invite.clone());
                                ui.close_menu();
                            }
                            if is_host {
                                ui.separator();
                                if ui.button("Create text channel").clicked() {
                                    self.new_channel = Some((String::new(), false));
                                    ui.close_menu();
                                }
                                if ui.button("Create voice channel").clicked() {
                                    self.new_channel = Some((String::new(), true));
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button("Settings").clicked() {
                                acts.push(Act::Settings(Tab::Profile));
                                ui.close_menu();
                            }
                            if ui.button(RichText::new(if owner { "End session" } else { "Leave session" }).color(RED)).clicked() {
                                acts.push(Act::Leave);
                                ui.close_menu();
                            }
                        });
                    });
                });
            });
            ui.add(egui::Separator::default().spacing(0.0));
            let dock = Color32::from_rgb(0x0f, 0x0f, 0x11);
            egui::TopBottomPanel::bottom("sb-bottom").frame(egui::Frame::new().fill(dock)).show_separator_line(false).show_inside(ui, |ui| {
                ui.add(egui::Separator::default().spacing(0.0));
                if let Some(vc) = my_voice {
                    let name = channels.iter().find(|c| c.id == vc).map(|c| c.name.clone()).unwrap_or_default();
                    egui::Frame::new().inner_margin(egui::Margin { left: 10, right: 8, top: 8, bottom: 6 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(icon(ic::SIGNAL, 14.0).color(GREEN));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(semibold("Voice connected", 12.5).color(GREEN));
                                let dur = self.voice_since.map(|v| v.1.elapsed().as_secs()).unwrap_or(0);
                                let dur = if dur >= 3600 { format!("{}:{:02}:{:02}", dur / 3600, dur / 60 % 60, dur % 60) } else { format!("{:02}:{:02}", dur / 60, dur % 60) };
                                ui.label(RichText::new(format!("{name} · {dur} · {}", ping.map(|p| format!("{p} ms")).unwrap_or_else(|| "…".into()))).size(11.0).color(th().faint));
                            });
                        });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            let b = egui::Button::new(RichText::new(format!("{}  Disconnect", ic::PHONE_OFF)).family(FontFamily::Name("icons".into())).size(12.5).color(th().text)).fill(th().active).corner_radius(6.0);
                            if ui.add(b).clicked() {
                                acts.push(Act::JoinVoice(None));
                                if streaming {
                                    acts.push(Act::Stream);
                                }
                            }
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let (g, col, tip) = if streaming { (ic::SCREEN_SHARE_OFF, RED, "Stop streaming") } else { (ic::SCREEN_SHARE, th().muted, "Share your screen") };
                                if ui.add_enabled_ui(ffmpeg_ok, |ui| icon_btn(ui, g, col, tip)).inner.clicked() {
                                    acts.push(Act::Stream);
                                }
                            });
                        });
                    });
                    ui.add(egui::Separator::default().spacing(0.0));
                }
                egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 7)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        if let Some(me) = &me {
                            let r = avatar(ui, me, 32.0, speaking(me.id), true, dock).on_hover_text("Set status");
                            let pid = ui.make_persistent_id("status-popup");
                            if r.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(pid));
                            }
                            egui::popup_above_or_below_widget(ui, pid, &r, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                                ui.set_min_width(190.0);
                                for (p, label) in [(0u8, "Online"), (1, "Idle"), (2, "Do Not Disturb")] {
                                    let txt = RichText::new(format!("●  {label}")).color(if self.s.presence == p { th().strong } else { th().text });
                                    if ui.add(egui::Button::new(txt).frame(false)).clicked() {
                                        self.s.presence = p;
                                    }
                                }
                                ui.separator();
                                if ui.add(egui::Button::new("Edit profile").frame(false)).clicked() {
                                    acts.push(Act::Settings(Tab::Profile));
                                }
                            });
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(semibold(&me.name, 13.0).color(th().strong));
                                ui.label(RichText::new(if me.status.is_empty() { "Online" } else { &me.status }).size(11.0).color(th().faint));
                            });
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            if icon_btn(ui, ic::SETTINGS, th().muted, "Settings").clicked() {
                                acts.push(Act::Settings(Tab::Voice));
                            }
                            let (g, col) = if self.deafened { (ic::HEADPHONE_OFF, RED) } else { (ic::HEADPHONES, th().muted) };
                            if icon_btn(ui, g, col, if self.deafened { "Undeafen" } else { "Deafen" }).clicked() {
                                acts.push(Act::ToggleDeafen);
                            }
                            let (g, col) = if self.muted { (ic::MIC_OFF, RED) } else { (ic::MIC, th().muted) };
                            if icon_btn(ui, g, col, if self.muted { "Unmute" } else { "Mute" }).clicked() {
                                acts.push(Act::ToggleMute);
                            }
                        });
                    });
                });
            });
            egui::CentralPanel::default().frame(egui::Frame::new().fill(th().panel)).show_inside(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 10, bottom: 10 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (voice, title) in [(false, "Text Channels"), (true, "Voice Channels")] {
                        let collapsed = self.collapsed.contains(&voice);
                        ui.horizontal(|ui| {
                            let r = ui.add(egui::Label::new(RichText::new(format!("{} ", if collapsed { ic::CHEVRON_RIGHT } else { ic::CHEVRON_DOWN })).family(FontFamily::Name("icons".into())).size(12.0).color(th().faint)).sense(Sense::click()));
                            let t = ui.add(egui::Label::new(semibold(title, 12.0).color(th().faint)).sense(Sense::click()));
                            if r.clicked() || t.clicked() {
                                if collapsed {
                                    self.collapsed.remove(&voice);
                                } else {
                                    self.collapsed.insert(voice);
                                }
                            }
                            if is_host {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add(egui::Label::new(icon(ic::PLUS, 14.0).color(th().faint)).sense(Sense::click())).on_hover_text("Create channel").clicked() {
                                        self.new_channel = Some((String::new(), voice));
                                    }
                                });
                            }
                        });
                        for ch in channels.iter().filter(|c| c.voice == voice) {
                            let selected = match self.view {
                                View::Text(id) => !voice && id == ch.id,
                                View::Voice(id) => voice && id == ch.id,
                            };
                            let members: Vec<&UserInfo> = users.iter().filter(|u| u.voice == Some(ch.id)).collect();
                            if collapsed && !selected && members.is_empty() {
                                continue;
                            }
                            let un = unread.get(&ch.id).copied().unwrap_or(0);
                            let mn = mentions.get(&ch.id).copied().unwrap_or(0);
                            let (rect, resp) = row(ui, selected, 32.0);
                            let p = ui.painter();
                            let col = if selected || un > 0 { th().strong } else { th().muted };
                            p.text(rect.left_center() + Vec2::new(10.0, 0.0), Align2::LEFT_CENTER, if voice { ic::VOLUME } else { ic::HASH }, FontId::new(15.0, FontFamily::Name("icons".into())), if selected { th().text } else { th().faint });
                            let font = if un > 0 { FontId::new(15.0, FontFamily::Name("semibold".into())) } else { FontId::proportional(15.0) };
                            p.text(rect.left_center() + Vec2::new(32.0, 0.0), Align2::LEFT_CENTER, &ch.name, font, col);
                            let badge = if mn > 0 { Some((mn, RED, Color32::WHITE)) } else if un > 0 && !voice { Some((un, th().text, Color32::BLACK)) } else { None };
                            if let Some((n, bg, fg)) = badge {
                                let c = rect.right_center() - Vec2::new(16.0, 0.0);
                                p.circle_filled(c, 9.0, bg);
                                p.text(c, Align2::CENTER_CENTER, if n > 99 { "99+".into() } else { n.to_string() }, FontId::new(11.0, FontFamily::Name("semibold".into())), fg);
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
                            let resp = resp.on_hover_text(if voice { if my_voice == Some(ch.id) { "Open stage" } else { "Join voice" } } else { "" });
                            if is_host {
                                resp.context_menu(|ui| {
                                    if ui.button(RichText::new("Delete channel").color(RED)).clicked() {
                                        acts.push(Act::Send(C2S::DeleteChannel(ch.id)));
                                        ui.close_menu();
                                    }
                                });
                            }
                            for u in members {
                                let (r, resp) = row(ui, false, 26.0);
                                let p = ui.painter();
                                draw_avatar(p, r.left_center() + Vec2::new(36.0, 0.0), 20.0, u.id, u.color, &u.name, speaking(u.id), None, th().panel);
                                p.text(r.left_center() + Vec2::new(52.0, 0.0), Align2::LEFT_CENTER, &u.name, FontId::proportional(13.0), if speaking(u.id) { th().strong } else { th().muted });
                                let mut x = r.right() - 10.0;
                                let ic_font = FontId::new(13.0, FontFamily::Name("icons".into()));
                                if u.deafened {
                                    p.text(egui::pos2(x, r.center().y), Align2::RIGHT_CENTER, ic::HEADPHONE_OFF, ic_font.clone(), RED);
                                    x -= 18.0;
                                }
                                if u.muted {
                                    p.text(egui::pos2(x, r.center().y), Align2::RIGHT_CENTER, ic::MIC_OFF, ic_font.clone(), RED);
                                    x -= 18.0;
                                }
                                if u.stream.is_some() {
                                    let w = watching.contains(&u.id);
                                    let br = Rect::from_min_max(egui::pos2(x - 36.0, r.center().y - 8.0), egui::pos2(x, r.center().y + 8.0));
                                    p.rect_filled(br, 4.0, if w { th().accent } else { RED });
                                    p.text(br.center(), Align2::CENTER_CENTER, "LIVE", FontId::new(10.0, FontFamily::Name("semibold".into())), Color32::WHITE);
                                }
                                if resp.clicked() {
                                    if u.stream.is_some() {
                                        if !watching.contains(&u.id) {
                                            acts.push(Act::Watch(u.id, true));
                                        }
                                        self.focused = Some(u.id);
                                        self.view = View::Voice(ch.id);
                                    } else {
                                        self.profile_card = Some((u.id, r.right_top()));
                                    }
                                }
                                resp.on_hover_text(if u.stream.is_some() { "Watch stream" } else { "View profile" });
                            }
                        }
                        ui.add_space(12.0);
                    }
                });
            });

            });
        });
    }

    // ---------------- right member list ----------------

    fn member_list(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let mut users: Vec<UserInfo> = ss.users.values().cloned().collect();
        let channels = ss.channels.clone();
        drop(ss);
        users.sort_by_key(|u| u.name.to_lowercase());
        let shared = c.audio.as_ref().map(|a| a.shared.clone());
        egui::SidePanel::right("members").exact_width(232.0).resizable(false).frame(egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).inner_margin(egui::Margin { left: 8, right: 8, top: 14, bottom: 8 })).show(ctx, |ui| {
            ui.add_space(2.0);
            ui.add_space(6.0);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for (gtitle, grank) in [("Host", 3u8), ("Admins", 2), ("Moderators", 1), ("Online", 0)] {
                let group: Vec<&UserInfo> = users.iter().filter(|u| u.rank() == grank).collect();
                if group.is_empty() { continue; }
                ui.label(semibold(format!("  {gtitle} — {}", group.len()), 12.0).color(th().faint));
                for u in group {
                    let (r, resp) = row(ui, self.profile_card.map(|p| p.0) == Some(u.id), 44.0);
                    let p = ui.painter();
                    let speaking = shared.as_ref().map(|s| s.is_speaking(u.id)).unwrap_or(false);
                    draw_avatar(p, r.left_center() + Vec2::new(22.0, 0.0), 32.0, u.id, u.color, &u.name, speaking, Some(presence_color(u.presence)), th().panel);
                    let name_pos = r.left_center() + Vec2::new(46.0, 0.0);
                    let sub = if u.stream.is_some() {
                        "🔴 Streaming".to_string()
                    } else if let Some(v) = u.voice {
                        format!("in {}", channels.iter().find(|c| c.id == v).map(|c| c.name.as_str()).unwrap_or("voice"))
                    } else {
                        u.status.clone()
                    };
                    let name_col = user_color(u.id, u.color).lerp_to_gamma(Color32::WHITE, 0.35);
                    if sub.is_empty() {
                        p.text(name_pos, Align2::LEFT_CENTER, &u.name, FontId::proportional(14.0), name_col);
                    } else {
                        p.text(name_pos - Vec2::new(0.0, 8.0), Align2::LEFT_CENTER, &u.name, FontId::proportional(14.0), name_col);
                        p.text(name_pos + Vec2::new(0.0, 9.0), Align2::LEFT_CENTER, &sub, FontId::proportional(11.5), th().faint);
                    }
                    if u.rank() >= 1 {
                        let gal = p.layout_no_wrap(u.name.clone(), FontId::proportional(14.0), name_col);
                        p.text(name_pos + Vec2::new(gal.size().x + 6.0, if sub.is_empty() { 0.0 } else { -8.0 }), Align2::LEFT_CENTER, if u.host { ic::CROWN } else { ic::SHIELD }, FontId::new(12.0, FontFamily::Name("icons".into())), match u.rank() { 3 => YELLOW, 2 => Color32::from_rgb(0xf9, 0x73, 0x16), _ => Color32::from_rgb(0x38, 0xbd, 0xf8) });
                    }
                    if resp.clicked() {
                        self.profile_card = Some((u.id, egui::pos2(r.left() - 312.0, r.top())));
                    }
                }
                ui.add_space(10.0);
                }
            });
        });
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
        drop(ss);
        let screen = ctx.screen_rect();
        let pos = egui::pos2(pos.x.clamp(8.0, screen.right() - 310.0), pos.y.clamp(8.0, (screen.bottom() - 420.0).max(8.0)));
        let area = egui::Area::new(egui::Id::new("profile-card")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.vertical(|ui| {
                profile_card_body(ui, &u);
                if u.id != my_id {
                    ui.add_space(6.0);
                    egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
                        ui.set_width(276.0);
                        ui.label(semibold("USER VOLUME", 11.0).color(th().faint));
                        let v = self.s.user_volumes.entry(u.name.clone()).or_insert(1.0);
                        ui.add(egui::Slider::new(v, 0.0..=4.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                        if u.stream.is_some() {
                            ui.label(semibold("STREAM VOLUME", 11.0).color(th().faint));
                            let v = self.s.stream_volumes.entry(u.name.clone()).or_insert(1.0);
                            ui.add(egui::Slider::new(v, 0.0..=4.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                        }
                        if my_rank >= 2 && u.rank() < my_rank {
                            ui.label(semibold("ROLE", 11.0).color(th().faint));
                            ui.horizontal(|ui| {
                                for (r, label) in [(0u8, "Member"), (1, "Moderator"), (2, "Admin")] {
                                    if r < my_rank && ui.selectable_label(u.role == r, label).clicked() {
                                        acts.push(Act::Send(C2S::SetRole { user: u.id, role: r }));
                                    }
                                }
                            });
                            ui.label(RichText::new("Mods can kick & delete messages. Admins also manage channels and mods.").size(11.0).color(th().faint));
                        }
                        ui.horizontal(|ui| {
                            if ui.button("@ Mention").clicked() {
                                self.chat_input.push_str(&format!("@{} ", u.name));
                                self.profile_card = None;
                            }
                            if u.stream.is_some() && ui.button("Watch stream").clicked() {
                                acts.push(Act::Watch(u.id, true));
                                if let Some(v) = u.voice {
                                    self.view = View::Voice(v);
                                }
                                self.profile_card = None;
                            }
                            if my_rank >= 1 && u.rank() < my_rank && ui.add(egui::Button::new(RichText::new("Kick").color(Color32::WHITE)).fill(RED.gamma_multiply(0.8))).clicked() {
                                acts.push(Act::Send(C2S::Kick(u.id)));
                                self.profile_card = None;
                            }
                        });
                    });
                }
            });
        });
        // ignore the click that opened the card (same pass), close on any later click outside or Esc
        let key = egui::Id::new("profile-card-opened");
        let pass = ctx.cumulative_pass_nr();
        let opened: Option<(u16, u64)> = ctx.data(|d| d.get_temp(key));
        let fresh = match opened {
            Some((u, p)) if u == uid => p == pass,
            _ => {
                ctx.data_mut(|d| d.insert_temp(key, (uid, pass)));
                true
            }
        };
        let inside = ctx.pointer_interact_pos().map(|p| area.response.rect.contains(p)).unwrap_or(false);
        let outside_click = ctx.input(|i| i.pointer.any_pressed()) && !inside;
        if (!fresh && outside_click) || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.profile_card = None;
            ctx.data_mut(|d| d.remove::<(u16, u64)>(key));
        }
    }

    // ---------------- text channel ----------------

    fn text_view(&mut self, ctx: &egui::Context, cid: u32, acts: &mut Vec<Act>) {
        let Some(c) = self.client.as_ref() else { return };
        let ss = c.session.lock();
        let ch_name = ss.channels.iter().find(|c| c.id == cid).map(|c| c.name.clone()).unwrap_or_default();
        let msgs: Vec<Message> = ss.messages.get(&cid).cloned().unwrap_or_default();
        let my_id = ss.my_id;
        let users: HashMap<u16, UserInfo> = ss.users.iter().map(|(k, v)| (*k, v.clone())).collect();
        let me_name = ss.me().map(|u| u.name.to_lowercase()).unwrap_or_default();
        let i_host = ss.me().map(|u| u.can_moderate()).unwrap_or(false);
        let typing: Vec<String> = ss.typing.keys().filter(|(ch, u)| *ch == cid && *u != my_id).filter_map(|(_, u)| ss.users.get(u).map(|u| u.name.clone())).collect();
        drop(ss);
        let files = c.files.clone();
        let compact = self.s.compact;

        egui::CentralPanel::default().frame(egui::Frame::new().fill(th().bg)).show(ctx, |ui| {
            // header
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 10, top: 10, bottom: 10 }).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(icon(ic::HASH, 18.0).color(th().faint));
                    ui.label(semibold(&ch_name, 15.5).color(th().strong));
                    ui.label(RichText::new("·  chat lives only while the session is up").size(12.0).color(th().faint));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_btn(ui, ic::USERS, if self.s.show_members { th().text } else { th().faint }, "Toggle member list").clicked() {
                            self.s.show_members = !self.s.show_members;
                        }
                    });
                });
            });
            ui.add(egui::Separator::default().spacing(0.0));

            let composer_h = 74.0 + if self.reply_to.is_some() || self.editing.is_some() { 30.0 } else { 0.0 };
            egui::ScrollArea::vertical().max_height(ui.available_height() - composer_h).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.add_space(16.0);
                if msgs.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(20.0);
                        ui.vertical(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), Sense::hover());
                            ui.painter().circle_filled(r.center(), 32.0, th().active);
                            ui.painter().text(r.center(), Align2::CENTER_CENTER, ic::HASH, FontId::new(32.0, FontFamily::Name("icons".into())), Color32::WHITE);
                            ui.add_space(8.0);
                            ui.label(semibold(format!("Welcome to #{ch_name}!"), 26.0).color(th().strong));
                            ui.label(RichText::new(format!("This is the start of #{ch_name}. Messages disappear when the session ends.")).color(th().muted));
                        });
                    });
                }
                let avatar_sz = if compact { 24.0 } else { 40.0 };
                ui.spacing_mut().interact_size.y = 0.0;
                ui.spacing_mut().item_spacing.y = 1.0;
                let off = local_offset_secs();
                let mut prev: Option<&Message> = None;
                for m in &msgs {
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
                    let grouped = !new_day && prev.map(|p| p.from == m.from && m.ts.saturating_sub(p.ts) < 420 && m.reply_to.is_none()).unwrap_or(false);
                    prev = Some(m);
                    let author = users.get(&m.from);
                    let color = author.map(|u| u.color).unwrap_or(0);
                    let name_col = user_color(m.from, color).lerp_to_gamma(Color32::WHITE, 0.25);
                    let mentioned = !me_name.is_empty() && (m.text.to_lowercase().contains(&format!("@{me_name}")) || m.text.contains("@everyone"));
                    let top = ui.cursor().top();
                    let full = ui.max_rect();
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    if !grouped {
                        ui.add_space(if compact { 6.0 } else { 14.0 });
                    }
                    if let Some(rid) = m.reply_to {
                        let r = msgs.iter().find(|x| x.id == rid);
                        ui.horizontal(|ui| {
                            ui.add_space(16.0 + avatar_sz / 2.0);
                            ui.label(icon(ic::REPLY, 12.0).color(th().faint));
                            match r {
                                Some(r) => {
                                    ui.label(semibold(format!("@{}", r.name), 12.0).color(th().muted));
                                    ui.label(RichText::new(r.text.chars().take(90).collect::<String>()).size(12.0).color(th().faint));
                                }
                                None => {
                                    ui.label(RichText::new("original message was deleted").size(12.0).italics().color(th().faint));
                                }
                            }
                        });
                    }
                    ui.horizontal_top(|ui| {
                        ui.add_space(16.0);
                        if grouped {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(avatar_sz, 18.0), Sense::hover());
                            if ui.rect_contains_pointer(Rect::from_x_y_ranges(full.x_range(), r.y_range())) {
                                ui.painter().text(r.center(), Align2::CENTER_CENTER, clock(m.ts, self.s.clock24), FontId::proportional(10.0), th().faint);
                            }
                        } else {
                            let (r, resp) = ui.allocate_exact_size(Vec2::splat(avatar_sz), Sense::click());
                            draw_avatar(ui.painter(), r.center(), avatar_sz, m.from, color, &m.name, false, None, th().bg);
                            if resp.clicked() {
                                self.profile_card = Some((m.from, r.right_top() + Vec2::new(8.0, 0.0)));
                            }
                        }
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 20.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if !grouped {
                                ui.horizontal(|ui| {
                                    let n = ui.add(egui::Label::new(semibold(&m.name, 15.5).color(name_col)).sense(Sense::click()));
                                    if n.clicked() {
                                        self.profile_card = Some((m.from, n.rect.right_top() + Vec2::new(8.0, 0.0)));
                                    }
                                    ui.label(RichText::new(when(m.ts, &self.s)).size(11.5).color(th().faint)).on_hover_text(full_time(m.ts, self.s.clock24));
                                });
                            }
                            if let Some(f) = &m.file {
                                self.attachment(ui, f, m.from == my_id, &files, acts);
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
                                    for (i, word) in m.text.split(' ').enumerate() {
                                        if i > 0 {
                                            ui.label(" ");
                                        }
                                        if word.starts_with('@') && word.len() > 1 {
                                            egui::Frame::new().fill(th().accent.gamma_multiply(0.3)).corner_radius(3.0).inner_margin(egui::Margin::symmetric(2, 0)).show(ui, |ui| {
                                                ui.label(RichText::new(word).color(Color32::from_rgb(0xc7, 0xd2, 0xfe)));
                                            });
                                        } else if word.starts_with("http://") || word.starts_with("https://") {
                                            ui.hyperlink(word);
                                        } else {
                                            // emoji-only messages render big, like Discord
                                            let esz = if emoji::only_emoji(&m.text) { 44.0 } else { 20.0 };
                                            for seg in emoji::segments(word) {
                                                match seg {
                                                    emoji::Seg::Text(s) => {
                                                        ui.label(RichText::new(s).size(15.0).color(th().text));
                                                    }
                                                    emoji::Seg::Emoji(e) => match emoji::texture(ui.ctx(), e) {
                                                        Some(tx) => {
                                                            ui.add(egui::Image::new(&tx).fit_to_exact_size(Vec2::splat(esz))).on_hover_text(e);
                                                        }
                                                        None => {
                                                            ui.label(RichText::new(e).size(15.0));
                                                        }
                                                    },
                                                }
                                            }
                                        }
                                    }
                                    if m.edited {
                                        ui.label(RichText::new(" (edited)").size(11.0).color(th().faint));
                                    }
                                });
                            }
                            if !m.reactions.is_empty() {
                                ui.add_space(2.0);
                                ui.horizontal_wrapped(|ui| {
                                    for (e, us) in &m.reactions {
                                        let mine = us.contains(&my_id);
                                        let who: Vec<String> = us.iter().filter_map(|u| users.get(u).map(|u| u.name.clone())).collect();
                                        let label = RichText::new(us.len().to_string()).size(13.0).color(if mine { th().strong } else { th().muted });
                                        let b = match emoji::texture(ui.ctx(), e) {
                                            Some(tx) => egui::Button::image_and_text(egui::Image::new(&tx).fit_to_exact_size(Vec2::splat(18.0)), label),
                                            None => egui::Button::new(RichText::new(format!("{e} {}", us.len())).size(13.0)),
                                        }
                                            .fill(if mine { th().accent.gamma_multiply(0.25) } else { th().panel })
                                            .stroke(Stroke::new(1.0_f32, if mine { th().accent } else { th().border }))
                                            .corner_radius(8.0);
                                        if ui.add(b).on_hover_text(who.join(", ")).clicked() {
                                            acts.push(Act::Send(C2S::React { id: m.id, emoji: e.clone() }));
                                        }
                                    }
                                });
                            }
                        });
                    });
                    ui.add_space(3.0);
                    let rect = Rect::from_x_y_ranges(full.x_range(), top..=ui.cursor().top());
                    let hovered = ui.rect_contains_pointer(rect) && self.profile_card.is_none();
                    let bg = if mentioned { YELLOW.gamma_multiply(0.07) } else if hovered { Color32::from_rgb(0x13, 0x13, 0x16) } else { Color32::TRANSPARENT };
                    ui.painter().set(bg_idx, egui::Shape::rect_filled(rect, 0.0, bg));
                    if mentioned {
                        ui.painter().rect_filled(Rect::from_min_size(rect.min, Vec2::new(2.0, rect.height())), 0.0, YELLOW);
                    }
                    let picker_open = self.emoji_open == Some(emoji::Target::React(m.id));
                    if hovered || picker_open {
                        let tb = Rect::from_min_size(egui::pos2(rect.right() - 158.0, rect.top() - 12.0), Vec2::new(140.0, 30.0));
                        let mut tbui = ui.new_child(egui::UiBuilder::new().max_rect(tb).layout(egui::Layout::left_to_right(egui::Align::Center)));
                        egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(6.0).inner_margin(1.0).show(&mut tbui, |ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let r = icon_btn(ui, ic::SMILE, th().muted, "Add reaction");
                            if r.clicked() {
                                self.emoji_open = if picker_open { None } else { Some(emoji::Target::React(m.id)) };
                            }
                            if picker_open {
                                if let Some(e) = self.emoji_picker(ui.ctx(), r.rect.left_bottom() + Vec2::new(-300.0, 4.0)) {
                                    acts.push(Act::Send(C2S::React { id: m.id, emoji: e.into() }));
                                }
                            }
                            if icon_btn(ui, ic::REPLY, th().muted, "Reply").clicked() {
                                self.reply_to = Some(m.id);
                                self.editing = None;
                            }
                            if m.from == my_id && m.file.is_none() && icon_btn(ui, ic::PENCIL, th().muted, "Edit").clicked() {
                                self.editing = Some(m.id);
                                self.reply_to = None;
                                self.chat_input = m.text.clone();
                            }
                            if (m.from == my_id || i_host) && icon_btn(ui, ic::TRASH, RED, "Delete").clicked() {
                                acts.push(Act::Send(C2S::Delete { id: m.id }));
                            }
                        });
                    }
                }
                ui.add_space(14.0);
            });

            self.composer(ui, cid, &ch_name, &msgs, my_id, &typing, acts);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn composer(&mut self, ui: &mut egui::Ui, cid: u32, ch_name: &str, msgs: &[Message], my_id: u16, typing: &[String], acts: &mut Vec<Act>) {
        egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 2 }).show(ui, |ui| {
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
            if let Some(gif) = self.gif_send.take() {
                if let Some(c) = &self.client {
                    c.share_file(cid, gif, &self.s);
                }
            }
            // shortcode suggestions
            let last_word = self.chat_input.rsplit(' ').next().unwrap_or("").to_string();
            if last_word.starts_with('@') {
                let q = last_word[1..].to_lowercase();
                let names: Vec<String> = self.client.as_ref().map(|c| c.session.lock().users.values().map(|u| u.name.clone()).collect()).unwrap_or_default();
                let mut hits: Vec<String> = names.into_iter().filter(|n| n.to_lowercase().starts_with(&q)).take(6).collect();
                for extra in ["everyone", "here"] {
                    if extra.starts_with(&q) {
                        hits.push(extra.into());
                    }
                }
                if !hits.is_empty() {
                    egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(6.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(semibold("MEMBERS", 11.0).color(th().faint));
                        for h in hits {
                            if ui.add(egui::Button::new(RichText::new(format!("@{h}")).color(th().text)).frame(false)).clicked() {
                                let cut = self.chat_input.len() - last_word.len();
                                self.chat_input.truncate(cut);
                                self.chat_input.push_str(&format!("@{h} "));
                            }
                        }
                    });
                }
            }
            let sugg = emoji::suggest(&last_word);
            if !sugg.is_empty() {
                ui.horizontal(|ui| {
                    for (k, v) in sugg {
                        if ui.add(egui::Button::new(format!("{v} {k}")).fill(th().panel)).clicked() {
                            let cut = self.chat_input.len() - last_word.len();
                            self.chat_input.truncate(cut);
                            self.chat_input.push_str(v);
                            self.chat_input.push(' ');
                        }
                    }
                });
            }
            let mut send_now = false;
            egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 4 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if icon_btn(ui, ic::PAPERCLIP, th().muted, "Send a file (direct, any size)").clicked() {
                        acts.push(Act::Attach(cid));
                    }
                    let edit_w = ui.available_width() - 86.0;
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.chat_input)
                            .hint_text(format!("Message #{ch_name}"))
                            .frame(false)
                            .desired_width(edit_w)
                            .margin(Vec2::new(6.0, 6.0))
                            .font(FontId::proportional(14.5)),
                    );
                    if r.changed() && !self.chat_input.is_empty() && self.last_typing.elapsed().as_secs() >= 3 {
                        self.last_typing = Instant::now();
                        acts.push(Act::Send(C2S::Typing { channel: cid }));
                    }
                    if r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        self.reply_to = None;
                        if self.editing.take().is_some() {
                            self.chat_input.clear();
                        }
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        send_now = true;
                        r.request_focus();
                    }
                    if r.has_focus() && self.chat_input.is_empty() && ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                        if let Some(m) = msgs.iter().rev().find(|m| m.from == my_id && m.file.is_none()) {
                            self.editing = Some(m.id);
                            self.chat_input = m.text.clone();
                        }
                    }
                    let open = self.emoji_open == Some(emoji::Target::Composer);
                    let er = icon_btn(ui, ic::SMILE, if open { th().text } else { th().muted }, "Emoji");
                    if er.clicked() {
                        self.emoji_open = if open { None } else { Some(emoji::Target::Composer) };
                    }
                    if open {
                        if let Some(e) = self.emoji_picker(ui.ctx(), er.rect.right_top() + Vec2::new(-330.0, -330.0)) {
                            self.chat_input.push_str(e);
                            r.request_focus();
                        }
                    }
                    if icon_btn(ui, ic::SEND, if self.chat_input.trim().is_empty() { th().faint } else { th().accent }, "Send").clicked() {
                        send_now = true;
                    }
                });
            });
            if send_now {
                let t = emoji::replace_shortcodes(std::mem::take(&mut self.chat_input).trim());
                if !t.is_empty() {
                    match self.editing.take() {
                        Some(id) => acts.push(Act::Send(C2S::Edit { id, text: t })),
                        None => acts.push(Act::Send(C2S::Send { channel: cid, text: t, reply_to: self.reply_to.take() })),
                    }
                }
                self.emoji_open = None;
            }
            let t = match typing.len() {
                0 => String::new(),
                1 => format!("{} is typing…", typing[0]),
                2 => format!("{} and {} are typing…", typing[0], typing[1]),
                _ => "Several people are typing…".into(),
            };
            ui.label(RichText::new(t).size(11.5).color(th().muted));
        });
    }

    /// Floating emoji grid. Returns the picked emoji.
    fn emoji_picker(&mut self, ctx: &egui::Context, pos: Pos2) -> Option<&'static str> {
        let mut picked = None;
        let screen = ctx.screen_rect();
        let pos = egui::pos2(pos.x.clamp(8.0, screen.right() - 340.0), pos.y.clamp(8.0, screen.bottom() - 340.0));
        let area = egui::Area::new(egui::Id::new("emoji-picker")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new().fill(th().card).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).inner_margin(10.0).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                ui.set_width(318.0);
                let gif_tab = ctx.data(|d| d.get_temp::<bool>(egui::Id::new("gif-tab")).unwrap_or(false));
                let composer = self.emoji_open == Some(emoji::Target::Composer);
                if composer {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(!gif_tab, semibold("Emoji", 13.0)).clicked() {
                            ctx.data_mut(|d| d.insert_temp(egui::Id::new("gif-tab"), false));
                        }
                        if ui.selectable_label(gif_tab, semibold("GIFs", 13.0)).clicked() {
                            ctx.data_mut(|d| d.insert_temp(egui::Id::new("gif-tab"), true));
                        }
                    });
                    ui.separator();
                }
                if composer && gif_tab {
                    let dir = crate::settings::exe_dir().join("gifs");
                    let _ = std::fs::create_dir_all(&dir);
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
                    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                        if gifs.is_empty() {
                            ui.label(RichText::new("Your GIF library is empty. Add some GIFs — they're kept next to diskurt.exe.").color(th().muted));
                        }
                        ui.horizontal_wrapped(|ui| {
                            for g in gifs {
                                use std::hash::{Hash, Hasher};
                                let mut h = std::collections::hash_map::DefaultHasher::new();
                                g.hash(&mut h);
                                let id = h.finish() | (1 << 63);
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(150.0, 100.0), Sense::click());
                                ui.painter().rect_filled(r, 6.0, th().dock);
                                if let media::Media::Image { frames, size, start, total_ms } = self.media.get(ctx, id, &g, "image") {
                                    let tex = media::frame_of(frames, *start, *total_ms, ctx);
                                    let s = Vec2::new(size[0] as f32, size[1] as f32);
                                    let k = (r.width() / s.x).min(r.height() / s.y);
                                    ui.painter().image(tex.id(), Rect::from_center_size(r.center(), s * k), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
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
                    return;
                }
                ui.horizontal(|ui| {
                    for e in emoji::QUICK {
                        if emoji_button(ui, e, 24.0) {
                            picked = Some(e);
                        }
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for (cat, list) in emoji::CATEGORIES {
                        ui.label(semibold(*cat, 11.5).color(th().faint));
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
                            for e in *list {
                                if emoji_button(ui, e, 26.0) {
                                    picked = Some(*e);
                                }
                            }
                        });
                    }
                });
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed()) && !ctx.pointer_hover_pos().map(|p| area.response.rect.contains(p)).unwrap_or(true);
        if picked.is_some() || self.gif_send.is_some() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.emoji_open = None;
        } else if outside && area.response.rect.area() > 0.0 {
            // toolbar button handles its own toggle; anything else closes
            let over_button = ctx.pointer_hover_pos().map(|p| (p - pos).length() > 0.0).unwrap_or(false);
            if over_button {
                self.emoji_open = None;
            }
        }
        picked
    }

    // ---------------- attachments ----------------

    fn attachment(&mut self, ui: &mut egui::Ui, f: &crate::proto::FileMeta, mine: bool, files: &Arc<crate::files::FileService>, acts: &mut Vec<Act>) {
        let kind = crate::files::kind(&f.name);
        let t = files.downloads.lock().get(&f.id).cloned();
        let ready = t.as_ref().filter(|t| t.finished.load(Ordering::Relaxed) && t.error.lock().is_none()).and_then(|t| t.path.clone());
        let max_w = (ui.available_width() - 20.0).min(560.0);
        let ctx = ui.ctx().clone();
        // big inline image (full quality texture, scaled only for layout)
        if let (Some(path), "image") = (&ready, kind) {
            match self.media.get(&ctx, f.id, path, kind) {
                media::Media::Image { frames, size, start, total_ms } => {
                    let tex = media::frame_of(frames, *start, *total_ms, &ctx);
                    let (w, h) = (size[0] as f32, size[1] as f32);
                    let k = (max_w / w).min(380.0 / h).min(1.0);
                    let resp = ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::new(w * k, h * k)).corner_radius(8.0).sense(Sense::click()));
                    if resp.on_hover_text(format!("{} · {}×{} · click to view full size", f.name, size[0], size[1])).clicked() {
                        self.viewer = Some((f.id, path.clone(), f.name.clone()));
                    }
                    return;
                }
                media::Media::Loading(_) => {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(RichText::new(format!("loading {}", f.name)).small().color(th().faint));
                    });
                    return;
                }
                _ => {}
            }
        }
        egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_max_width(max_w);
            // video thumbnail
            if kind == "video" {
                if let Some(b64) = &f.preview {
                    if let Some(tex) = self.media.thumb(&ctx, f.id, b64) {
                        let s = tex.size_vec2();
                        let k = (max_w - 24.0) / s.x;
                        let resp = ui.add(egui::Image::new(&tex).fit_to_exact_size(s * k.min(1.2)).corner_radius(6.0).sense(Sense::click()));
                        let c = resp.rect.center();
                        ui.painter().circle_filled(c, 26.0, Color32::from_black_alpha(170));
                        ui.painter().text(c + Vec2::new(2.0, 0.0), Align2::CENTER_CENTER, "▶", FontId::proportional(24.0), Color32::WHITE);
                        if resp.on_hover_text("Play").clicked() {
                            if let Some(p) = &ready {
                                media::open_with_default(p);
                            }
                        }
                        ui.add_space(4.0);
                    }
                }
            }
            ui.horizontal(|ui| {
                let glyph = match kind {
                    "video" => ic::MONITOR,
                    "image" => ic::EYE,
                    _ => ic::FILE,
                };
                ui.label(icon(glyph, 26.0).color(th().accent));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(semibold(&f.name, 14.0).color(Color32::from_rgb(0x93, 0xc5, 0xfd)));
                    let how = if f.hosted { "shared with everyone" } else { "direct from sender" };
                    ui.label(RichText::new(format!("{} · {how}", human(f.size))).small().color(th().faint));
                });
            });
            // text / zip previews
            if let (Some(path), "text" | "zip") = (&ready, kind) {
                match self.media.get(&ctx, f.id, path, kind) {
                    media::Media::Text(s, cut) => {
                        egui::Frame::new().fill(th().dock).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            egui::ScrollArea::vertical().id_salt(("txt", f.id)).max_height(220.0).show(ui, |ui| {
                                ui.label(RichText::new(s.as_str()).monospace().size(12.0).color(th().text));
                                if *cut {
                                    ui.label(RichText::new("… (preview truncated)").small().color(th().faint));
                                }
                            });
                        });
                    }
                    media::Media::Zip(names, n) => {
                        egui::Frame::new().fill(th().dock).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            for nm in names {
                                ui.label(RichText::new(nm.as_str()).monospace().size(12.0).color(th().muted));
                            }
                            if *n > names.len() {
                                ui.label(RichText::new(format!("… and {} more", n - names.len())).small().color(th().faint));
                            }
                        });
                    }
                    _ => {}
                }
            }
            // state + actions
            match &t {
                Some(t) if !t.finished.load(Ordering::Relaxed) => transfer_row(ui, t),
                Some(t) if t.error.lock().is_some() => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t.error.lock().clone().unwrap_or_default()).small().color(RED));
                        if f.hosted && ui.small_button("Retry").clicked() {
                            acts.push(Act::Fetch(f.clone()));
                        }
                        if !f.hosted && !mine && ui.small_button("Retry").clicked() {
                            acts.push(Act::Download(f.clone()));
                        }
                    });
                }
                Some(_) => {
                    if let Some(p) = &ready {
                        ui.horizontal(|ui| {
                            if ui.button(RichText::new(format!("{}  Save as…", ic::DOWNLOAD)).family(FontFamily::Name("icons".into())).size(13.0)).clicked() {
                                if let Some(dst) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                                    let _ = std::fs::copy(p, dst);
                                }
                            }
                            if ui.button("Open").clicked() {
                                media::open_with_default(p);
                            }
                            if ui.button("Show in folder").clicked() {
                                let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
                            }
                        });
                    }
                }
                None if f.hosted => {
                    if ui.button("Download").clicked() {
                        acts.push(Act::Fetch(f.clone()));
                    }
                }
                None if !mine => {
                    if ui.add(egui::Button::new(RichText::new(format!("{}  Download", ic::DOWNLOAD)).family(FontFamily::Name("icons".into())).size(13.0)).fill(th().accent.gamma_multiply(0.85))).clicked() {
                        acts.push(Act::Download(f.clone()));
                    }
                }
                None => {
                    ui.label(RichText::new("big file — sent directly; keep diskurt open until they've downloaded it").small().color(th().faint));
                }
            }
        });
    }

    /// Full-window image viewer: fit to window, click for 1:1 pixels.
    fn image_viewer(&mut self, ctx: &egui::Context) {
        let Some((id, path, name)) = self.viewer.clone() else { return };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("viewer")).fixed_pos(screen.min).order(egui::Order::Foreground).show(ctx, |ui| {
            let (bg, bresp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(bg, 0.0, Color32::from_black_alpha(225));
            if let media::Media::Image { frames, size, start, total_ms } = self.media.get(ctx, id, &path, "image") {
                let tex = media::frame_of(frames, *start, *total_ms, ctx);
                let s = Vec2::new(size[0] as f32, size[1] as f32);
                let one = ctx.data(|d| d.get_temp::<bool>(egui::Id::new("viewer-1to1")).unwrap_or(false));
                let fit = ((screen.width() - 80.0) / s.x).min((screen.height() - 120.0) / s.y).min(1.0);
                let k = if one { 1.0 / ctx.pixels_per_point().max(0.1) * ctx.pixels_per_point() } else { fit };
                let r = Rect::from_center_size(screen.center(), s * k);
                let resp = ui.interact(r, egui::Id::new("viewer-img"), Sense::click());
                ui.painter().image(tex.id(), r, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                if resp.clicked() {
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("viewer-1to1"), !one));
                }
                ui.painter().text(egui::pos2(screen.center().x, screen.bottom() - 30.0), Align2::CENTER_CENTER, format!("{name} · {}×{} · {} · click image for {} · Esc to close", size[0], size[1], if one { "100%" } else { "fit" }, if one { "fit" } else { "100%" }), FontId::proportional(13.0), Color32::from_white_alpha(200));
            }
            if bresp.clicked() {
                close = true;
            }
            let save = Rect::from_min_size(egui::pos2(screen.right() - 220.0, screen.top() + 44.0), Vec2::new(200.0, 32.0));
            let mut su = ui.new_child(egui::UiBuilder::new().max_rect(save).layout(egui::Layout::right_to_left(egui::Align::Center)));
            if su.button("Close").clicked() {
                close = true;
            }
            if su.button("Save as…").clicked() {
                if let Some(dst) = rfd::FileDialog::new().set_file_name(&name).save_file() {
                    let _ = std::fs::copy(&path, dst);
                }
            }
        });
        if close {
            self.viewer = None;
        }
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
        drop(ss);
        let shared = c.audio.as_ref().map(|a| a.shared.clone());
        let streaming = c.streamer.is_some();
        let watched: Vec<u16> = all.values().filter(|u| c.is_watching(u.id) && u.stream.is_some()).map(|u| u.id).collect();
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

        egui::CentralPanel::default().frame(egui::Frame::new().fill(Color32::BLACK)).show(ctx, |ui| {
            if !self.fullscreen {
                egui::Frame::new().fill(th().bg).inner_margin(egui::Margin { left: 16, right: 10, top: 10, bottom: 10 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(icon(ic::VOLUME, 18.0).color(th().faint));
                        ui.label(semibold(&ch_name, 15.5).color(th().strong));
                        ui.label(RichText::new(format!("·  {} connected", members.len())).size(12.0).color(th().faint));
                        if !in_room && ui.add(egui::Button::new(semibold("Join Voice", 13.5).color(Color32::WHITE)).fill(Color32::from_rgb(0x16, 0xa3, 0x4a))).clicked() {
                            acts.push(Act::JoinVoice(Some(cid)));
                        }
                    });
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
            let avail = ui.available_rect_before_wrap().shrink(10.0);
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
            for (i, (id, is_stream)) in tiles.iter().enumerate() {
                let r = Rect::from_min_size(origin + Vec2::new((i % cols) as f32 * cell.x, (i / cols) as f32 * cell.y), cell).shrink(5.0);
                let Some(user) = all.get(id) else { continue };
                let resp = ui.interact(r, ui.id().with(("tile", *id, *is_stream)), Sense::click());
                let p = ui.painter();
                if *is_stream {
                    p.rect_filled(r, 10.0, Color32::from_rgb(0x08, 0x08, 0x0a));
                    if let Some((t, _)) = self.textures.get(id) {
                        let ts = t.size_vec2();
                        let scale = (r.width() / ts.x).min(r.height() / ts.y);
                        p.image(t.id(), Rect::from_center_size(r.center(), ts * scale), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    } else {
                        p.text(r.center(), Align2::CENTER_CENTER, "Connecting to stream…", FontId::proportional(15.0), th().muted);
                        ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    // name tag
                    let font = FontId::new(12.5, FontFamily::Name("semibold".into()));
                    let gal = p.layout_no_wrap(user.name.clone(), font.clone(), Color32::WHITE);
                    let tag = Rect::from_min_size(r.left_bottom() + Vec2::new(10.0, -32.0), Vec2::new(gal.size().x + 56.0, 22.0));
                    p.rect_filled(tag, 6.0, Color32::from_black_alpha(170));
                    let live = Rect::from_min_size(tag.min + Vec2::new(4.0, 4.0), Vec2::new(36.0, 14.0));
                    p.rect_filled(live, 3.0, RED);
                    p.text(live.center(), Align2::CENTER_CENTER, "LIVE", FontId::new(9.5, FontFamily::Name("semibold".into())), Color32::WHITE);
                    p.text(tag.min + Vec2::new(46.0, 11.0), Align2::LEFT_CENTER, &user.name, font, Color32::WHITE);
                    if self.s.show_stats {
                        if let Some(st) = stats.get(id) {
                            p.text(r.right_top() + Vec2::new(-10.0, 10.0), Align2::RIGHT_TOP, st, FontId::monospace(11.0), Color32::from_white_alpha(170));
                        }
                    }
                    // hover controls: volume + fullscreen + stop watching
                    if ui.rect_contains_pointer(r) {
                        let bar = Rect::from_min_size(egui::pos2(r.right() - 330.0, r.bottom() - 40.0), Vec2::new(320.0, 32.0));
                        let mut bu = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center)));
                        egui::Frame::new().fill(Color32::from_black_alpha(190)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(6, 1)).show(&mut bu, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            if icon_btn(ui, ic::X, th().text, "Stop watching").clicked() {
                                acts.push(Act::Watch(*id, false));
                            }
                            let (g, tip) = if self.fullscreen { (ic::MINIMIZE, "Exit fullscreen (Esc)") } else { (ic::MAXIMIZE, "Fullscreen") };
                            if icon_btn(ui, g, th().text, tip).clicked() {
                                self.fullscreen = !self.fullscreen;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.s.custom_titlebar && !self.fullscreen));
                                self.focused = Some(*id);
                            }
                            if user.stream.as_ref().map(|s| s.has_audio).unwrap_or(false) || true {
                                let v = self.s.stream_volumes.entry(user.name.clone()).or_insert(1.0);
                                ui.add(egui::Slider::new(v, 0.0..=4.0).show_value(false)).on_hover_text(format!("Stream volume {:.0}%", *v * 100.0));
                                ui.label(icon(if *v <= 0.001 { ic::VOLUME_X } else { ic::VOLUME }, 15.0).color(th().text));
                            }
                        });
                    }
                    if resp.double_clicked() {
                        self.fullscreen = !self.fullscreen;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.s.custom_titlebar && !self.fullscreen));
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
                    if user.stream.is_some() && !watched.contains(id) {
                        let br = Rect::from_center_size(r.center() + Vec2::new(0.0, rad + 28.0), Vec2::new(150.0, 32.0));
                        if ui.put(br, egui::Button::new(semibold("Watch Stream", 13.5).color(Color32::WHITE)).fill(th().accent).corner_radius(8.0)).clicked() {
                            acts.push(Act::Watch(*id, true));
                        }
                    } else if resp.clicked() {
                        self.profile_card = Some((*id, r.center()));
                    }
                }
            }
            // control bar
            if !self.fullscreen && in_room {
                let bar = Rect::from_center_size(egui::pos2(avail.center().x, avail.bottom() + 34.0), Vec2::new(236.0, 48.0));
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
                    if ui.add_enabled_ui(enabled, |ui| round(ui, if streaming { ic::SCREEN_SHARE_OFF } else { ic::SCREEN_SHARE }, if streaming { GREEN } else { th().active }, if streaming { "Stop streaming" } else { "Share your screen" })).inner.clicked() {
                        acts.push(Act::Stream);
                    }
                    if round(ui, ic::PHONE_OFF, RED, "Disconnect").clicked() {
                        acts.push(Act::JoinVoice(None));
                        if streaming {
                            acts.push(Act::Stream);
                        }
                    }
                });
            }
        });
        if self.fullscreen && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.fullscreen = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.s.custom_titlebar));
        }
    }

    /// Picture-in-picture: a watched stream floats over chat; drag it anywhere, click to open the stage.
    fn mini_player(&mut self, ctx: &egui::Context) {
        let Some(c) = self.client.as_ref() else { return };
        let Some((id, tex)) = self.textures.iter().map(|(k, v)| (*k, v.0.clone())).find(|(k, _)| c.is_watching(*k)) else { return };
        let (name, voice) = c.session.lock().users.get(&id).map(|u| (u.name.clone(), u.voice)).unwrap_or_default();
        let screen = ctx.screen_rect();
        let right = if self.s.show_members { 232.0 } else { 0.0 };
        let size = Vec2::new(400.0, 225.0);
        let default = egui::pos2(screen.right() - right - size.x - 24.0, screen.bottom() - size.y - 90.0);
        let area = egui::Area::new(egui::Id::new("pip")).default_pos(self.s.pip_pos.map(|p| egui::pos2(p.0, p.1)).unwrap_or(default)).movable(true).constrain(true).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::new().fill(Color32::BLACK).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
                let (r, resp) = ui.allocate_exact_size(size, Sense::click());
                let ts = tex.size_vec2();
                let scale = (r.width() / ts.x).min(r.height() / ts.y);
                ui.painter().image(tex.id(), Rect::from_center_size(r.center(), ts * scale), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                if ui.rect_contains_pointer(r) {
                    ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width(), 30.0)), egui::CornerRadius { nw: 10, ne: 10, ..Default::default() }, Color32::from_black_alpha(150));
                    ui.painter().text(r.left_top() + Vec2::new(10.0, 15.0), Align2::LEFT_CENTER, format!("● {name}  ·  drag to move, click to open"), FontId::new(12.0, FontFamily::Name("semibold".into())), Color32::WHITE);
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