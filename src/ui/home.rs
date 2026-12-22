//! Left server rail (Home · your server · add), and Home: everyone you've met over Radmin
//! (online or not, with their saved profile) and peer-to-peer direct messages.

use super::*;
use crate::peer::{Contact, Dm};
use egui::{Align2, Rect};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Home,
    Server,
    Lobby,
}

fn ago(ts: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let d = now.saturating_sub(ts);
    match d {
        0..=119 => "just now".into(),
        120..=3599 => format!("{} min ago", d / 60),
        3600..=86_399 => format!("{} h ago", d / 3600),
        _ => format!("{} days ago", d / 86_400),
    }
}

fn contact_info(c: &Contact) -> crate::proto::UserInfo {
    crate::proto::UserInfo {
        avatar: c.profile.avatar.clone(),
        banner: c.profile.banner.clone(),
        id: (media::id_of(&c.profile.uid) % 997) as u16,
        name: c.profile.name.clone(),
        color: c.profile.color,
        status: c.profile.status.clone(),
        about: c.profile.about.clone(),
        presence: c.profile.presence,
        uid: c.profile.uid.clone(),
        ..Default::default()
    }
}

/// Server icon from its base64 PNG, cached per content.
pub fn server_icon(ctx: &egui::Context, b64: &str) -> Option<egui::TextureHandle> {
    let key = egui::Id::new(("server-icon", media::id_of(b64)));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return Some(t);
    }
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let t = ctx.load_texture("server-icon", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img), egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(key, t.clone()));
    Some(t)
}

impl App {
    pub(super) fn rail(&mut self, ctx: &egui::Context) {
        let unread = self.peer.total_unread();
        let current = self.client.as_ref().map(|c| {
            let ss = c.session.lock();
            (ss.server_name(), ss.server.icon.clone(), ss.unread.values().sum::<u32>(), ss.mentions.values().sum::<u32>(), c.host)
        });
        // other servers hosted on your Radmin network / LAN
        let found = self.browser.as_ref().map(|b| b.list()).unwrap_or_default();
        let my_host = current.as_ref().map(|c| c.4);
        let others: Vec<crate::discovery::Found> = found.into_iter().filter(|f| Some(f.addr.port()) != my_host.map(|h| h.port()) || Some(f.addr.ip()) != my_host.map(|h| h.ip())).filter(|f| self.server.is_none() || f.beacon.host != self.s.nickname).collect();
        egui::SidePanel::left("rail").exact_width(RAIL_W).resizable(false).frame(egui::Frame::new().fill(th().dock)).show_separator_line(false).show(ctx, |ui| {
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            // one rail slot: selection pill + 48 px icon; returns (response, icon rect)
            let slot = |ui: &mut egui::Ui, sel: bool| -> (egui::Response, Rect) {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(RAIL_W, 56.0), Sense::click());
                if sel || resp.hovered() {
                    let h = if sel { 40.0 } else { 20.0 };
                    ui.painter().rect_filled(Rect::from_min_size(egui::pos2(r.left() - 4.0, r.center().y - h / 2.0), Vec2::new(8.0, h)), 4.0, th().strong);
                }
                (resp, Rect::from_center_size(r.center(), Vec2::splat(48.0)))
            };
            let round = |hot: bool| if hot { 16u8 } else { 24u8 };
            // home
            let (r, ir) = slot(ui, self.mode == home::Mode::Home);
            let hot = r.hovered() || self.mode == home::Mode::Home;
            ui.painter().rect_filled(ir, round(hot), if hot { th().accent } else { th().active });
            if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(egui::Id::new("app-icon"))) {
                ui.painter().image(t.id(), ir.shrink(9.0), Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
            if unread > 0 {
                badge(ui.painter(), ir.right_bottom() - Vec2::splat(4.0), unread, RED);
            }
            if r.on_hover_text("Direct messages & people").clicked() {
                self.mode = home::Mode::Home;
            }
            let (sep, _) = ui.allocate_exact_size(Vec2::new(RAIL_W, 10.0), Sense::hover());
            ui.painter().line_segment([sep.center() - Vec2::new(16.0, 0.0), sep.center() + Vec2::new(16.0, 0.0)], Stroke::new(2.0_f32, th().active.to_opaque()));
            let icon_of = |ui: &egui::Ui, ir: Rect, hot: bool, name: &str, b64: Option<&str>, fill: Color32| {
                let rad = round(hot);
                match b64.and_then(|b| server_icon(ui.ctx(), b)) {
                    Some(t) => session_ui::paint_cover(ui.painter(), ir, &t, egui::CornerRadius::same(rad)),
                    None => {
                        let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase();
                        ui.painter().rect_filled(ir, rad, fill);
                        ui.painter().text(ir.center(), Align2::CENTER_CENTER, initials, FontId::new(15.0, FontFamily::Name("semibold".into())), th().strong);
                    }
                }
            };
            if let Some((name, icon_b64, un, mn, _)) = &current {
                let sel = self.mode == home::Mode::Server;
                let (r, ir) = slot(ui, sel);
                let hot = sel || r.hovered();
                icon_of(ui, ir, hot, name, icon_b64.as_deref(), if hot { th().accent } else { th().active });
                if *mn > 0 {
                    badge(ui.painter(), ir.right_bottom() - Vec2::splat(4.0), *mn, RED);
                } else if *un > 0 && !sel {
                    ui.painter().circle_filled(egui::pos2(ir.left() - 8.0, ir.center().y), 4.0, th().strong);
                }
                if r.on_hover_text(format!("{name} — you're here")).clicked() {
                    self.mode = home::Mode::Server;
                }
            }
            for f in &others {
                let b = &f.beacon;
                let name = if b.name.is_empty() { format!("{}'s server", b.host) } else { b.name.clone() };
                let (r, ir) = slot(ui, false);
                icon_of(ui, ir, r.hovered(), &name, None, th().active);
                // green dot = people online there
                if b.users > 0 {
                    ui.painter().circle_filled(ir.right_bottom() - Vec2::splat(5.0), 6.0, th().dock);
                    ui.painter().circle_filled(ir.right_bottom() - Vec2::splat(5.0), 4.0, GREEN);
                }
                let tip = format!("{name}\n{} online{}\nClick to join", b.users, if b.password { " · password" } else { "" });
                if r.on_hover_text(tip).clicked() {
                    if b.version != crate::proto::VERSION {
                        self.toast("Can't join yet", "One of you needs to restart diskurt to update.", YELLOW);
                    } else if self.client.is_some() {
                        self.confirm = Some(Confirm::Switch(f.addr, name.clone()));
                    } else {
                        self.s.host_addr = f.addr.ip().to_string();
                        self.join_addr(ctx, f.addr);
                    }
                }
            }
            let (r, ir) = slot(ui, self.mode == home::Mode::Lobby);
            let hot = r.hovered() || self.mode == home::Mode::Lobby;
            ui.painter().rect_filled(ir, round(hot), if hot { GREEN } else { th().active });
            ui.painter().text(ir.center(), Align2::CENTER_CENTER, ic::PLUS, FontId::new(20.0, FontFamily::Name("icons".into())), if hot { Color32::WHITE } else { GREEN });
            if r.on_hover_text(if self.client.is_some() { "Join or host another server" } else { "Host or join a server" }).clicked() {
                self.mode = home::Mode::Lobby;
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }

    /// What people are doing on the servers around you (from their servers' LAN beacons).
    pub(super) fn activity(&mut self, ui: &mut egui::Ui) {
        let found = self.browser.as_ref().map(|b| b.list()).unwrap_or_default();
        let items: Vec<(String, String, String)> = found
            .iter()
            .flat_map(|f| {
                let server = if f.beacon.name.is_empty() { format!("{}'s server", f.beacon.host) } else { f.beacon.name.clone() };
                f.beacon.activity.iter().map(move |(who, what)| (who.clone(), what.clone(), server.clone()))
            })
            .collect();
        ui.label(semibold(format!("ACTIVITY — {}", items.len()), 11.5).color(th().faint));
        if items.is_empty() {
            ui.label(RichText::new("When someone on your Radmin network is in voice or streaming, it shows up here.").small().color(th().faint));
        }
        for (who, what, server) in items {
            egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    session_ui::draw_avatar(ui.painter(), r.center(), 30.0, (media::id_of(&who) % 997) as u16, 0, &who, false, None, th().panel);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(semibold(&who, 13.5).color(th().strong));
                        let live = what.starts_with("streaming");
                        ui.label(RichText::new(format!("{}{what}", if live { "● " } else { "" })).size(12.0).color(if live { RED } else { GREEN }));
                        ui.label(RichText::new(server).size(11.5).color(th().faint));
                    });
                });
            });
        }
    }

    // ---------------- Home ----------------

    pub(super) fn home(&mut self, ctx: &egui::Context) {
        let contacts: Vec<Contact> = {
            let mut v: Vec<Contact> = self.peer.contacts.lock().values().cloned().collect();
            v.sort_by(|a, b| (b.unread > 0).cmp(&(a.unread > 0)).then(b.online.cmp(&a.online)).then(b.last_seen.cmp(&a.last_seen)));
            v
        };
        let q = self.people_query.to_lowercase();
        for c in &contacts {
            let i = contact_info(c);
            session_ui::register_avatar(ctx, i.id, &i.name, i.avatar.as_deref());
        }
        session_ui::register_avatar(ctx, 1, &self.s.nickname, self.s.avatar.as_deref());
        let panel_h = self.user_panel_height();
        egui::SidePanel::left("dm-list").exact_width(SIDEBAR_W).resizable(false).frame(egui::Frame::new().fill(th().panel)).show_separator_line(false).show(ctx, |ui| {
            // header: Discord's "Find or start a conversation" box
            let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());
            ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
            let mut box_ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(hr.center(), Vec2::new(hr.width() - 20.0, 28.0))));
            egui::Frame::new().fill(th().dock.to_opaque()).corner_radius(4.0).inner_margin(egui::Margin::symmetric(6, 2)).show(&mut box_ui, |ui| {
                ui.add(egui::TextEdit::singleline(&mut self.people_query).hint_text(RichText::new("Find or start a conversation").size(13.5)).frame(false).desired_width(f32::INFINITY));
            });
            egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).max_height(ui.available_height() - panel_h - 8.0).show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 8, right: 8, top: 8, bottom: 8 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let (r, resp) = session_ui::row(ui, self.dm_open.is_none(), 42.0);
                    let col = if self.dm_open.is_none() || resp.hovered() { th().strong } else { th().muted };
                    ui.painter().text(r.left_center() + Vec2::new(22.0, 0.0), Align2::CENTER_CENTER, ic::USERS, icon_font(20.0), col);
                    ui.painter().text(r.left_center() + Vec2::new(46.0, 0.0), Align2::LEFT_CENTER, "People", semibold_font(16.0), col);
                    let online = contacts.iter().filter(|c| c.online).count();
                    if online > 0 {
                        ui.painter().text(r.right_center() - Vec2::new(12.0, 0.0), Align2::RIGHT_CENTER, format!("{online} online"), FontId::proportional(12.0), th().faint);
                    }
                    if resp.clicked() {
                        self.dm_open = None;
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        ui.label(semibold("Direct Messages", 12.5).color(th().faint));
                    });
                    ui.add_space(4.0);
                    let mut forget = None;
                    for c in contacts.iter().filter(|c| q.is_empty() || c.profile.name.to_lowercase().contains(&q)) {
                        let sel = self.dm_open.as_deref() == Some(c.profile.uid.as_str());
                        let (r, resp) = session_ui::row(ui, sel, 42.0);
                        let hov = resp.hovered();
                        let p = ui.painter();
                        let info = contact_info(c);
                        let ring = if sel { th().active } else if hov { th().hover } else { th().panel };
                        session_ui::draw_avatar(p, r.left_center() + Vec2::new(24.0, 0.0), 32.0, info.id, info.color, &info.name, false, Some(if c.online { session_ui::presence_color(c.profile.presence) } else { Color32::from_gray(110) }), ring.to_opaque());
                        let strong = sel || hov || c.unread > 0;
                        let col = if strong { th().strong } else if c.online { th().muted } else { th().faint };
                        let right = if c.unread > 0 { 30.0 } else if hov { 26.0 } else { 6.0 };
                        let sub = if c.online { c.profile.status.clone() } else { String::new() };
                        let name_g = p.layout_no_wrap(c.profile.name.clone(), semibold_font(15.5), col);
                        let max_w = r.width() - 48.0 - right;
                        let name_g = if name_g.size().x > max_w { p.layout(c.profile.name.clone(), semibold_font(15.5), col, max_w) } else { name_g };
                        if sub.is_empty() {
                            p.galley(r.left_center() + Vec2::new(48.0, -name_g.size().y / 2.0), name_g, col);
                        } else {
                            p.galley(r.left_center() + Vec2::new(48.0, -name_g.size().y + 1.0), name_g, col);
                            let sg = p.layout_no_wrap(sub.chars().take(40).collect(), FontId::proportional(12.0), th().faint);
                            p.galley(r.left_center() + Vec2::new(48.0, 2.0), sg, th().faint);
                        }
                        if c.unread > 0 {
                            badge(p, r.right_center() - Vec2::new(16.0, 0.0), c.unread, RED);
                        } else if hov {
                            let xr = Rect::from_center_size(r.right_center() - Vec2::new(16.0, 0.0), Vec2::splat(18.0));
                            let xresp = ui.interact(xr, egui::Id::new(("dm-x", &c.profile.uid)), Sense::click());
                            ui.painter().text(xr.center(), Align2::CENTER_CENTER, ic::X, icon_font(14.0), if xresp.hovered() { th().strong } else { th().faint });
                            if xresp.on_hover_text("Remove from list").clicked() {
                                forget = Some(c.profile.uid.clone());
                            }
                        }
                        if resp.clicked() {
                            self.dm_open = Some(c.profile.uid.clone());
                        }
                        resp.context_menu(|ui| {
                            if menu_item(ui, ic::MESSAGE, "Message", th().text) {
                                self.dm_open = Some(c.profile.uid.clone());
                                ui.close_menu();
                            }
                            if menu_item(ui, ic::COPY, "Copy Username", th().text) {
                                ui.ctx().copy_text(c.profile.name.clone());
                                ui.close_menu();
                            }
                            menu_sep(ui);
                            if menu_item(ui, ic::X, "Remove From List", RED) {
                                forget = Some(c.profile.uid.clone());
                                ui.close_menu();
                            }
                        });
                    }
                    if contacts.is_empty() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("People you meet in servers show up here, so you can message them any time.").size(12.5).color(th().faint));
                    }
                    if let Some(f) = forget {
                        self.confirm = Some(Confirm::Forget(f));
                    }
                });
            });
        });
        match self.dm_open.clone() {
            Some(uid) => self.dm_view(ctx, &uid),
            None => self.people_page(ctx, &contacts),
        }
    }

    fn people_page(&mut self, ctx: &egui::Context, contacts: &[Contact]) {
        let tab_key = egui::Id::new("people-tab");
        let all: bool = ctx.data(|d| d.get_temp(tab_key)).unwrap_or(false);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(th().bg)).show(ctx, |ui| {
            // header: People · Online / All (Discord's friends bar)
            let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());
            ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
            let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(hr.min + Vec2::new(16.0, 0.0), hr.max - Vec2::new(8.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            hui.spacing_mut().item_spacing.x = 10.0;
            hui.label(icon(ic::USERS, 20.0).color(th().faint));
            hui.label(bold("People", ts::HEADER).color(th().strong));
            let (d, _) = hui.allocate_exact_size(Vec2::new(1.0, 24.0), Sense::hover());
            hui.painter().rect_filled(d, 0.0, th().active);
            for (is_all, label) in [(false, "Online"), (true, "All")] {
                let on = all == is_all;
                let b = egui::Button::new(semibold(label, 15.0).color(if on { th().strong } else { th().muted })).fill(if on { th().active } else { Color32::TRANSPARENT }).stroke(Stroke::NONE).corner_radius(4.0).min_size(Vec2::new(0.0, 28.0));
                if hui.add(b).clicked() {
                    ctx.data_mut(|d| d.insert_temp(tab_key, is_all));
                }
            }
            egui::SidePanel::right("activity").exact_width(340.0).resizable(false).frame(egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 16, bottom: 0 })).show_separator_line(true).show_inside(ui, |ui| {
                egui::ScrollArea::vertical().drag_to_scroll(false).id_salt("act").show(ui, |ui| self.activity(ui));
            });
            let shown: Vec<&Contact> = contacts.iter().filter(|c| all || c.online).collect();
            egui::Frame::new().inner_margin(egui::Margin { left: 24, right: 16, top: 16, bottom: 0 }).show(ui, |ui| {
                ui.label(semibold(format!("{} — {}", if all { "All" } else { "Online" }, shown.len()), 12.5).color(th().faint));
                ui.add_space(8.0);
                egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for c in shown {
                        let info = contact_info(c);
                        let w = ui.available_width();
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 62.0), Sense::click());
                        let hov = resp.hovered();
                        let p = ui.painter();
                        if hov {
                            p.rect_filled(r.shrink2(Vec2::new(0.0, 1.0)), 8.0, th().hover);
                        } else {
                            p.line_segment([r.left_top() + Vec2::new(8.0, 0.0), r.right_top() - Vec2::new(8.0, 0.0)], Stroke::new(1.0_f32, th().border));
                        }
                        let ring = if hov { th().hover } else { th().bg };
                        session_ui::draw_avatar(p, r.left_center() + Vec2::new(26.0, 0.0), 32.0, info.id, info.color, &info.name, false, Some(if c.online { session_ui::presence_color(c.profile.presence) } else { Color32::from_gray(110) }), ring.to_opaque());
                        let ng = p.layout_no_wrap(c.profile.name.clone(), semibold_font(16.0), th().strong);
                        p.galley(r.left_center() + Vec2::new(52.0, -ng.size().y + 1.0), ng, th().strong);
                        let sub = if c.online {
                            if c.profile.status.is_empty() { ["Online", "Idle", "Do Not Disturb"][c.profile.presence.min(2) as usize].to_string() } else { c.profile.status.clone() }
                        } else {
                            format!("Offline · last seen {}", ago(c.last_seen))
                        };
                        let sg = p.layout_no_wrap(sub.chars().take(60).collect(), FontId::proportional(13.0), th().muted);
                        p.galley(r.left_center() + Vec2::new(52.0, 2.0), sg, th().muted);
                        // round "message" button on the right
                        let mr = Rect::from_center_size(r.right_center() - Vec2::new(30.0, 0.0), Vec2::splat(36.0));
                        let mresp = ui.interact(mr, egui::Id::new(("ppl-msg", &c.profile.uid)), Sense::click());
                        ui.painter().circle_filled(mr.center(), 18.0, if mresp.hovered() { th().dock.to_opaque() } else { th().panel.to_opaque() });
                        ui.painter().text(mr.center(), Align2::CENTER_CENTER, ic::MESSAGE, icon_font(17.0), if mresp.hovered() { th().strong } else { th().muted });
                        if mresp.on_hover_text("Message").clicked() || resp.clicked() {
                            self.dm_open = Some(c.profile.uid.clone());
                        }
                    }
                    if contacts.is_empty() {
                        ui.add_space(30.0);
                        ui.label(RichText::new("Nobody yet — join or host a server and the people there will show up here.").color(th().muted));
                    } else if !all && contacts.iter().all(|c| !c.online) {
                        ui.add_space(30.0);
                        ui.label(RichText::new("No one's online right now.").color(th().muted));
                    }
                });
            });
        });
    }

    fn dm_view(&mut self, ctx: &egui::Context, uid: &str) {
        let Some(c) = self.peer.contacts.lock().get(uid).cloned() else {
            self.dm_open = None;
            return;
        };
        self.peer.mark_read(uid);
        let msgs: Vec<Dm> = self.peer.history(uid);
        let info = contact_info(&c);
        let mut drop_files: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        drop_files.extend(std::mem::take(&mut self.pasted_files));
        // nothing goes out until you press Send
        self.dm_pending.extend(drop_files);
        let mut act: Option<chat::LinkAct> = None;
        let mut view_img: Option<(std::path::PathBuf, String)> = None;
        let mut play: Option<(std::path::PathBuf, String)> = None;
        let mut retry = None;
        if self.s.show_members {
            // Discord's DM profile panel
            egui::SidePanel::right("dm-profile").exact_width(340.0).resizable(false).frame(egui::Frame::new().fill(th().panel)).show_separator_line(false).show(ctx, |ui| {
                let w = ui.available_width();
                ui.spacing_mut().item_spacing.y = 0.0;
                let (banner, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
                ui.painter().rect_filled(banner, 0.0, user_color(info.id, info.color).gamma_multiply(0.75));
                if let Some(b) = c.profile.banner.as_deref() {
                    if let Some(t) = session_ui::banner_texture(ctx, b) {
                        session_ui::paint_cover(ui.painter(), banner, &t, egui::CornerRadius::ZERO);
                    }
                }
                let ac = banner.left_bottom() + Vec2::new(16.0 + 46.0, 0.0);
                ui.painter().circle_filled(ac, 48.0, th().panel.to_opaque());
                session_ui::draw_avatar(ui.painter(), ac, 84.0, info.id, info.color, &info.name, false, Some(if c.online { session_ui::presence_color(c.profile.presence) } else { Color32::from_gray(110) }), th().panel.to_opaque());
                ui.add_space(52.0);
                egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 16 }).show(ui, |ui| {
                    ui.set_width(w - 32.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(bold(&c.profile.name, 20.0).color(th().strong));
                    if !c.profile.status.is_empty() {
                        ui.label(RichText::new(&c.profile.status).size(14.0).color(th().text));
                    }
                    let block = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
                        ui.add_space(12.0);
                        egui::Frame::new().fill(th().bg.to_opaque().lerp_to_gamma(th().panel.to_opaque(), 0.5)).corner_radius(8.0).inner_margin(12.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 4.0;
                            add(ui);
                        });
                    };
                    if !c.profile.about.is_empty() {
                        block(ui, &mut |ui| {
                            ui.label(bold("About Me", 12.0).color(th().strong));
                            ui.label(RichText::new(&c.profile.about).size(14.0).color(th().text));
                        });
                    }
                    block(ui, &mut |ui| {
                        ui.label(bold(if c.online { "Online" } else { "Last Seen" }, 12.0).color(th().strong));
                        ui.label(RichText::new(if c.online { "Messages go straight to their PC".to_string() } else { format!("{} — messages arrive when you're both online", ago(c.last_seen)) }).size(14.0).color(th().text));
                    });
                    if !c.servers.is_empty() {
                        block(ui, &mut |ui| {
                            ui.label(bold(format!("Mutual Servers — {}", c.servers.len()), 12.0).color(th().strong));
                            for s in &c.servers {
                                ui.horizontal(|ui| {
                                    ui.label(icon(ic::HASH, 14.0).color(th().faint));
                                    ui.label(RichText::new(s).size(14.0).color(th().text));
                                });
                            }
                        });
                    }
                });
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(th().bg)).show(ctx, |ui| {
            let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 48.0), Sense::hover());
            ui.painter().line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0_f32, th().dock));
            let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(hr.min + Vec2::new(16.0, 0.0), hr.max - Vec2::new(8.0, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            {
                let ui = &mut hui;
                ui.spacing_mut().item_spacing.x = 8.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                session_ui::draw_avatar(ui.painter(), r.center(), 24.0, info.id, info.color, &info.name, false, Some(if c.online { session_ui::presence_color(c.profile.presence) } else { Color32::from_gray(110) }), th().bg.to_opaque());
                ui.label(bold(&c.profile.name, ts::HEADER).color(th().strong));
                if !c.profile.status.is_empty() && c.online {
                    ui.label(RichText::new(&c.profile.status).size(13.5).color(th().muted));
                } else if !c.online {
                    ui.label(RichText::new(format!("offline · seen {}", ago(c.last_seen))).size(13.5).color(th().faint));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let tip = if self.s.show_members { "Hide User Profile" } else { "Show User Profile" };
                    if icon_btn(ui, ic::USER, if self.s.show_members { th().strong } else { th().muted }, tip).clicked() {
                        self.s.show_members = !self.s.show_members;
                    }
                });
            }
            let composer_h = 78.0;
            egui::ScrollArea::vertical().drag_to_scroll(false).max_height(ui.available_height() - composer_h).auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(72.0), Sense::hover());
                        session_ui::draw_avatar(ui.painter(), r.center(), 72.0, info.id, info.color, &info.name, false, None, th().bg);
                        ui.label(semibold(&c.profile.name, 24.0).color(th().strong));
                        ui.label(RichText::new(format!("This is the beginning of your direct messages with {}. They go straight to their PC over Radmin — no server in between.", c.profile.name)).color(th().muted));
                    });
                });
                let max_w = (ui.available_width() - 90.0).min(560.0);
                let mut prev: Option<&Dm> = None;
                let menu_key = egui::Id::new("dm-msg-menu");
                for m in &msgs {
                    let grouped = prev.map(|p| p.mine == m.mine && m.ts.saturating_sub(p.ts) < 420).unwrap_or(false);
                    prev = Some(m);
                    if !grouped {
                        ui.add_space(14.0);
                    }
                    let top = ui.cursor().top() - 2.0;
                    let full = ui.max_rect();
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    ui.horizontal_top(|ui| {
                        ui.add_space(16.0);
                        let (name, id, color) = if m.mine { (self.s.nickname.clone(), 1u16, self.s.color) } else { (c.profile.name.clone(), info.id, info.color) };
                        if grouped {
                            ui.allocate_exact_size(Vec2::new(40.0, 1.0), Sense::hover());
                        } else {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                            session_ui::draw_avatar(ui.painter(), r.center(), 40.0, id, color, &name, false, None, th().bg);
                        }
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.set_width((ui.available_width() - 20.0).min(900.0));
                            if !grouped {
                                ui.horizontal(|ui| {
                                    ui.label(semibold(&name, 15.5).color(user_color(id, color).lerp_to_gamma(Color32::WHITE, 0.25)));
                                    ui.label(RichText::new(session_ui::full_time(m.ts, self.s.clock24)).size(11.5).color(th().faint));
                                });
                            }
                            if !m.text.is_empty() {
                                chat::rich_text(ui, &m.text, "", false);
                                if self.s.link_previews {
                                    for url in crate::preview::links(&m.text) {
                                        if let Some(a) = chat::link_preview(ui, &url, &mut self.media, max_w) {
                                            act = Some(a);
                                        }
                                    }
                                }
                            }
                            if let Some(f) = &m.file {
                                let kind = crate::files::kind(&f.name);
                                let id = media::id_of(&f.path.to_string_lossy());
                                let mut shown = false;
                                if kind == "image" {
                                    if let media::Media::Image { frames, size, start, total_ms } = self.media.get(ctx, id, &f.path, "image") {
                                        let tex = media::frame_of(frames, *start, *total_ms, ctx);
                                        let (w, h) = (size[0] as f32, size[1] as f32);
                                        let k = (max_w / w).min(360.0 / h).min(1.0);
                                        if ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::new(w * k, h * k)).corner_radius(8.0).sense(Sense::click())).clicked() {
                                            view_img = Some((f.path.clone(), f.name.clone()));
                                        }
                                        shown = true;
                                    }
                                }
                                if !shown {
                                    egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(icon(if kind == "video" { ic::MONITOR } else { ic::FILE }, 22.0).color(th().accent));
                                            ui.vertical(|ui| {
                                                ui.label(semibold(&f.name, 13.5).color(th().text));
                                                ui.label(RichText::new(human(f.size)).small().color(th().faint));
                                            });
                                        });
                                        ui.horizontal(|ui| {
                                            if kind == "video" && ui.button(RichText::new(format!("{}  Play", ic::PLAY)).family(FontFamily::Name("icons".into()))).clicked() {
                                                play = Some((f.path.clone(), f.name.clone()));
                                            }
                                            if ui.button("Open").clicked() {
                                                media::open_with_default(&f.path);
                                            }
                                            if ui.button("Show in folder").clicked() {
                                                let _ = std::process::Command::new("explorer").arg(format!("/select,{}", f.path.display())).spawn();
                                            }
                                            if ui.button("Save as…").clicked() {
                                                if let Some(dst) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                                                    let _ = std::fs::copy(&f.path, dst);
                                                }
                                            }
                                        });
                                    });
                                }
                            }
                            if m.mine {
                                match m.state {
                                    0 => {
                                        ui.label(RichText::new("sending…").size(11.0).color(th().faint));
                                    }
                                    2 => {
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new("not delivered — they're offline or unreachable").size(11.0).color(RED));
                                            if ui.small_button("Retry").clicked() {
                                                retry = Some(m.id);
                                            }
                                        });
                                    }
                                    _ => {}
                                }
                            }
                        });
                    });
                    ui.add_space(3.0);
                    let rect = Rect::from_x_y_ranges(full.x_range(), top..=ui.cursor().top());
                    let open_here = ctx.data(|d| d.get_temp::<(u64, egui::Pos2)>(menu_key)).map(|x| x.0) == Some(m.id);
                    if ui.rect_contains_pointer(rect) || open_here {
                        let base = th().bg;
                        ui.painter().set(bg_idx, egui::Shape::rect_filled(rect, 0.0, base.lerp_to_gamma(if th().dark { Color32::BLACK } else { Color32::from_gray(120) }, 0.07)));
                    }
                    if ui.input(|i| i.pointer.secondary_clicked()) && ui.rect_contains_pointer(rect) {
                        if let Some(p) = ctx.pointer_interact_pos() {
                            ctx.data_mut(|d| d.insert_temp(menu_key, (m.id, p)));
                        }
                    }
                }
                // right-click menu for a message
                if let Some((mid, pos)) = ctx.data(|d| d.get_temp::<(u64, egui::Pos2)>(menu_key)) {
                    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
                    if let Some(m) = msgs.iter().find(|x| x.id == mid) {
                        let area = egui::Area::new(egui::Id::new("dm-menu-area")).fixed_pos(pos).constrain(true).order(egui::Order::Foreground).show(ctx, |ui| {
                            menu_frame(ui, |ui| {
                                ui.set_width(204.0);
                                if !m.text.is_empty() && menu_item(ui, ic::COPY, "Copy Text", th().text) {
                                    ctx.copy_text(m.text.clone());
                                    close = true;
                                }
                                for url in crate::preview::links(&m.text).into_iter().take(1) {
                                    if menu_item(ui, ic::EXTERNAL, "Copy Link", th().text) {
                                        ctx.copy_text(url);
                                        close = true;
                                    }
                                }
                                if let Some(f) = &m.file {
                                    if crate::files::kind(&f.name) == "image" && menu_item(ui, ic::IMAGE, "Copy Image", th().text) {
                                        crate::clipboard::copy_image(&f.path);
                                        close = true;
                                    }
                                    if menu_item(ui, ic::DOWNLOAD, "Save As…", th().text) {
                                        if let Some(dst) = rfd::FileDialog::new().set_file_name(&f.name).save_file() {
                                            let _ = std::fs::copy(&f.path, dst);
                                        }
                                        close = true;
                                    }
                                    if menu_item(ui, ic::EXTERNAL, "Open", th().text) {
                                        media::open_with_default(&f.path);
                                        close = true;
                                    }
                                    if menu_item(ui, ic::FOLDER, "Show in Folder", th().text) {
                                        let _ = std::process::Command::new("explorer").arg(format!("/select,{}", f.path.display())).spawn();
                                        close = true;
                                    }
                                }
                                if m.mine && m.state == 2 && menu_item(ui, ic::SEND, "Retry Sending", th().text) {
                                    retry = Some(m.id);
                                    close = true;
                                }
                                if !m.mine && menu_item(ui, ic::REPLY, "Quote", th().text) {
                                    let q: String = m.text.lines().map(|l| format!("> {l}\n")).collect();
                                    self.dm_input = format!("{q}{}", self.dm_input);
                                    self.focus_composer = true;
                                    close = true;
                                }
                            });
                        });
                        let out = ctx.input(|i| i.pointer.any_pressed() && !i.pointer.secondary_clicked()) && !ctx.pointer_interact_pos().map(|p| area.response.rect.contains(p)).unwrap_or(false);
                        if out {
                            close = true;
                        }
                    } else {
                        close = true;
                    }
                    if close {
                        ctx.data_mut(|d| d.remove::<(u64, egui::Pos2)>(menu_key));
                    }
                }
                ui.add_space(14.0);
            });
            // composer
            egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 0, bottom: 8 }).show(ui, |ui| {
                for pk in self.packs.iter().filter(|p| p.to == PackTarget::Dm(uid.to_string())) {
                    ui.add(egui::ProgressBar::new(pk.prog.frac()).text(format!("Packing folder {}…", pk.name)).desired_width(ui.available_width()));
                }
                let mut send = false;
                if !self.dm_pending.is_empty() {
                    let mut remove = None;
                    egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(8.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            for (i, p) in self.dm_pending.iter().enumerate() {
                                let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                if ui.button(RichText::new(format!("{}  {n}  {}", ic::PAPERCLIP, ic::X)).family(FontFamily::Name("icons".into()))).on_hover_text("Click to remove").clicked() {
                                    remove = Some(i);
                                }
                            }
                        });
                        ui.label(RichText::new("Press Enter to send · click a file to remove it").size(11.5).color(th().faint));
                    });
                    if let Some(i) = remove {
                        self.dm_pending.remove(i);
                    }
                }
                egui::Frame::new().fill(th().card.to_opaque().lerp_to_gamma(th().bg.to_opaque(), 0.25)).corner_radius(8.0).inner_margin(egui::Margin { left: 6, right: 8, top: 5, bottom: 5 }).show(ui, |ui| {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let plus = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click()).1.on_hover_text("Upload");
                        let pc = plus.rect.center();
                        ui.painter().circle_filled(pc, 11.0, if plus.hovered() { th().strong } else { th().muted });
                        ui.painter().text(pc, Align2::CENTER_CENTER, ic::PLUS, icon_font(15.0), th().card.to_opaque());
                        let pid = egui::Id::new("dm-plus");
                        if plus.clicked() {
                            ui.memory_mut(|m| m.toggle_popup(pid));
                        }
                        egui::popup_above_or_below_widget(ui, pid, &plus, egui::AboveOrBelow::Above, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                            ui.set_min_width(220.0);
                            if menu_item(ui, ic::FILE, "Upload a File", th().text) {
                                if let Some(list) = rfd::FileDialog::new().pick_files() {
                                    self.dm_pending.extend(list);
                                }
                            }
                            if menu_item(ui, ic::FOLDER, "Upload a Folder", th().text) {
                                if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                    self.dm_pending.push(dir);
                                }
                            }
                        });
                        let w = ui.available_width() - 44.0;
                        let (r, enter) = chat::composer_edit(ui, egui::Id::new("dm-composer"), &mut self.dm_input, &format!("Message @{}", c.profile.name), w);
                        if self.focus_composer {
                            r.request_focus();
                            self.focus_composer = false;
                        }
                        send |= enter;
                        let open = self.emoji_open == Some(emoji::Target::Dm);
                        let er = icon_btn(ui, ic::SMILE, if open { th().text } else { th().muted }, "Emoji & GIFs");
                        if er.clicked() {
                            self.emoji_open = if open { None } else { Some(emoji::Target::Dm) };
                        }
                        if open {
                            if let Some(e) = self.emoji_picker(ui.ctx(), er.rect.right_top() + Vec2::new(-440.0, -460.0)) {
                                self.dm_input.push_str(&e);
                                chat::cursor_to_end(ui.ctx(), egui::Id::new("dm-composer"), &self.dm_input);
                            }
                        }
                    });
                });
                if let Some(g) = self.gif_url.take() {
                    let _ = self.peer.send(uid, g, None);
                }
                if send {
                    for p in std::mem::take(&mut self.dm_pending) {
                        if p.is_dir() {
                            self.packs.push(Pack { prog: crate::folder::pack(p.clone()), to: PackTarget::Dm(uid.to_string()), name: p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default() });
                        } else if let Err(e) = self.peer.send(uid, String::new(), Some(p)) {
                            self.toasts.push(("Couldn't send".into(), e, Instant::now(), RED));
                        }
                    }
                    let t = emoji::replace_shortcodes(self.dm_input.trim());
                    self.dm_input.clear();
                    if !t.is_empty() {
                        let _ = self.peer.send(uid, t, None);
                    }
                    self.emoji_open = None;
                }
            });
        });
        if let Some(id) = retry {
            self.peer.retry(uid, id);
        }
        if let Some((p, n)) = view_img {
            self.viewer = Some((media::id_of(&p.to_string_lossy()), p, n));
        }
        if let Some((p, n)) = play {
            self.play_file(ctx, p, n);
        }
        match act {
            Some(chat::LinkAct::ViewImage(p, n)) => self.viewer = Some((media::id_of(&p.to_string_lossy()), p, n)),
            Some(chat::LinkAct::PlayVideo(u)) => self.play_url(ctx, u),
            None => {}
        }
    }
}

pub fn badge(p: &egui::Painter, c: egui::Pos2, n: u32, bg: Color32) {
    let txt = if n > 99 { "99+".to_string() } else { n.to_string() };
    let w = if txt.len() > 1 { 9.0 + txt.len() as f32 * 3.5 } else { 9.0 };
    p.rect_filled(Rect::from_center_size(c, Vec2::new(w * 2.0, 18.0)), 9.0, bg);
    p.text(c, Align2::CENTER_CENTER, txt, FontId::new(11.0, FontFamily::Name("semibold".into())), Color32::WHITE);
}
