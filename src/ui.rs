use crate::client::Client;
use crate::settings::Settings;
use crate::{audio, firewall, server, video};
use egui::{Color32, FontFamily, FontId, RichText, Sense, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

mod chat;
mod dialogs;
mod editor;
mod emoji;
mod home;
mod media;
mod search;
mod session_ui;
mod viewers;
use dialogs::Confirm;
pub use session_ui::View;

// ---------- theme ----------

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub border: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub dock: Color32,
    pub dark: bool,
}

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

#[rustfmt::skip]
pub const THEMES: &[(&str, &str, Theme)] = &[
    ("discord", "Classic Dark", Theme { bg: c(0x313338), panel: c(0x2b2d31), card: c(0x383a40), hover: c(0x35373c), active: c(0x404249), border: c(0x1f2023), text: c(0xdbdee1), strong: c(0xf2f3f5), muted: c(0xb5bac1), faint: c(0x949ba4), accent: c(0x5865f2), dock: c(0x1e1f22), dark: true }),
    ("midnight", "Midnight", Theme { bg: c(0x0c0c0e), panel: c(0x121214), card: c(0x18181b), hover: c(0x1f1f23), active: c(0x27272a), border: c(0x242428), text: c(0xe4e4e7), strong: c(0xffffff), muted: c(0xa1a1aa), faint: c(0x71717a), accent: c(0x6366f1), dock: c(0x0f0f11), dark: true }),
    ("amoled", "AMOLED Black", Theme { bg: c(0x000000), panel: c(0x000000), card: c(0x0e0e10), hover: c(0x141416), active: c(0x1c1c1f), border: c(0x1a1a1d), text: c(0xe6e6e6), strong: c(0xffffff), muted: c(0xa0a0a6), faint: c(0x6c6c72), accent: c(0x7c83ff), dock: c(0x050506), dark: true }),
    ("ash", "Ash", Theme { bg: c(0x323339), panel: c(0x2c2d32), card: c(0x3a3b41), hover: c(0x393a40), active: c(0x44454c), border: c(0x26272b), text: c(0xdfe0e2), strong: c(0xfbfbfb), muted: c(0xb8b9bf), faint: c(0x96989d), accent: c(0x5865f2), dock: c(0x202125), dark: true }),
    ("nord", "Nord", Theme { bg: c(0x2e3440), panel: c(0x3b4252), card: c(0x434c5e), hover: c(0x434c5e), active: c(0x4c566a), border: c(0x2a303b), text: c(0xe5e9f0), strong: c(0xeceff4), muted: c(0xd8dee9), faint: c(0x9aa5b8), accent: c(0x88c0d0), dock: c(0x272c36), dark: true }),
    ("rose", "Rosé", Theme { bg: c(0x191724), panel: c(0x1f1d2e), card: c(0x26233a), hover: c(0x2a2738), active: c(0x393552), border: c(0x2a273f), text: c(0xe0def4), strong: c(0xffffff), muted: c(0x908caa), faint: c(0x6e6a86), accent: c(0xc4a7e7), dock: c(0x15131f), dark: true }),
    ("forest", "Forest", Theme { bg: c(0x10150f), panel: c(0x151b14), card: c(0x1c241b), hover: c(0x212b20), active: c(0x2a3628), border: c(0x243022), text: c(0xe3eadf), strong: c(0xffffff), muted: c(0xa3b29d), faint: c(0x6f7d6a), accent: c(0x4ade80), dock: c(0x0d110c), dark: true }),
    ("mocha", "Mocha", Theme { bg: c(0x1e1e2e), panel: c(0x181825), card: c(0x313244), hover: c(0x2a2b3c), active: c(0x45475a), border: c(0x11111b), text: c(0xcdd6f4), strong: c(0xffffff), muted: c(0xbac2de), faint: c(0x7f849c), accent: c(0xcba6f7), dock: c(0x11111b), dark: true }),
    ("light", "Light", Theme { bg: c(0xffffff), panel: c(0xf2f3f5), card: c(0xffffff), hover: c(0xe8e9ec), active: c(0xdfe1e5), border: c(0xe1e2e6), text: c(0x2e3338), strong: c(0x060607), muted: c(0x4e5058), faint: c(0x80848e), accent: c(0x5865f2), dock: c(0xe3e5e8), dark: false }),
];

/// Gradient presets (Nitro-style): (id, name, stops, angle, base theme, accent).
#[rustfmt::skip]
pub const GRADIENTS: &[(&str, &str, &[u32], f32, &str, u32)] = &[
    ("aurora", "Aurora", &[0x0b3d4a, 0x16243f, 0x3b1d5a], 150.0, "midnight", 0x2dd4bf),
    ("sunset", "Sunset", &[0x4a1d3f, 0x5c2a2a, 0x2b1b3d], 135.0, "midnight", 0xfb923c),
    ("ocean", "Ocean", &[0x0b2545, 0x13315c, 0x0e1a2b], 160.0, "midnight", 0x38bdf8),
    ("mint", "Mint Apple", &[0x163a2e, 0x1d3b3a, 0x10201f], 140.0, "midnight", 0x4ade80),
    ("purple", "Midnight Purple", &[0x2a1b4d, 0x1a1033, 0x0f0a1f], 160.0, "midnight", 0xa78bfa),
    ("cotton", "Cotton Candy", &[0x4b2a52, 0x2e3a6b, 0x3a2340], 120.0, "midnight", 0xf472b6),
    ("ember", "Ember", &[0x3d1410, 0x2a1210, 0x140a09], 170.0, "midnight", 0xf97316),
];

type TokenGet = fn(&crate::settings::ThemeTokens) -> u32;
type TokenSet = fn(&mut crate::settings::ThemeTokens, u32);

/// The 12 editable theme colours, in editor order.
pub fn token_fields() -> [(&'static str, TokenGet, TokenSet); 12] {
    use crate::settings::ThemeTokens as T;
    [
        ("Background", |t: &T| t.bg, |t: &mut T, v| t.bg = v),
        ("Sidebar", |t: &T| t.panel, |t: &mut T, v| t.panel = v),
        ("Server rail & dock", |t: &T| t.dock, |t: &mut T, v| t.dock = v),
        ("Cards & popups", |t: &T| t.card, |t: &mut T, v| t.card = v),
        ("Hover", |t: &T| t.hover, |t: &mut T, v| t.hover = v),
        ("Selected", |t: &T| t.active, |t: &mut T, v| t.active = v),
        ("Borders", |t: &T| t.border, |t: &mut T, v| t.border = v),
        ("Text", |t: &T| t.text, |t: &mut T, v| t.text = v),
        ("Headings", |t: &T| t.strong, |t: &mut T, v| t.strong = v),
        ("Secondary text", |t: &T| t.muted, |t: &mut T, v| t.muted = v),
        ("Faint text", |t: &T| t.faint, |t: &mut T, v| t.faint = v),
        ("Accent", |t: &T| t.accent, |t: &mut T, v| t.accent = v),
    ]
}

pub fn hex(c: Color32) -> u32 {
    (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32
}

pub fn tokens_of(id: &str, name: &str, t: &Theme) -> crate::settings::ThemeTokens {
    crate::settings::ThemeTokens {
        id: id.into(),
        name: name.into(),
        bg: hex(t.bg),
        panel: hex(t.panel),
        card: hex(t.card),
        hover: hex(t.hover),
        active: hex(t.active),
        border: hex(t.border),
        text: hex(t.text),
        strong: hex(t.strong),
        muted: hex(t.muted),
        faint: hex(t.faint),
        accent: hex(t.accent),
        dock: hex(t.dock),
        dark: t.dark,
    }
}

pub fn theme_of(k: &crate::settings::ThemeTokens) -> Theme {
    Theme { bg: rgb(k.bg), panel: rgb(k.panel), card: rgb(k.card), hover: rgb(k.hover), active: rgb(k.active), border: rgb(k.border), text: rgb(k.text), strong: rgb(k.strong), muted: rgb(k.muted), faint: rgb(k.faint), accent: rgb(k.accent), dock: rgb(k.dock), dark: k.dark }
}

/// Share string for a theme: `diskurt-theme:` + base64 JSON.
pub fn export_theme(k: &crate::settings::ThemeTokens) -> String {
    use base64::Engine;
    format!("diskurt-theme:{}", base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(k).unwrap_or_default()))
}

pub fn import_theme(s: &str) -> Option<crate::settings::ThemeTokens> {
    use base64::Engine;
    let b = base64::engine::general_purpose::STANDARD.decode(s.trim().strip_prefix("diskurt-theme:")?).ok()?;
    serde_json::from_slice(&b).ok()
}

thread_local! {
    static THEME: std::cell::Cell<Theme> = const { std::cell::Cell::new(THEMES[0].2) };
}

/// Current theme colours (UI thread).
pub fn th() -> Theme {
    THEME.with(|t| t.get())
}

/// Palette of the selected theme (built-in or one from the colour editor), before accent/contrast/transparency.
pub fn base_theme(s: &Settings) -> Theme {
    if let Some(k) = s.custom_themes.iter().find(|k| k.id == s.theme) {
        return theme_of(k);
    }
    THEMES.iter().find(|x| x.0 == s.theme).map(|x| x.2).unwrap_or(THEMES[0].2)
}

fn resolve_theme(s: &Settings) -> Theme {
    let mut t = base_theme(s);
    if s.accent != 0 {
        t.accent = rgb(s.accent);
    }
    if s.high_contrast {
        if t.dark {
            t.text = Color32::WHITE;
            t.muted = Color32::from_gray(0xd4);
            t.faint = Color32::from_gray(0xb0);
            t.border = Color32::from_gray(0x5a);
        } else {
            t.text = Color32::BLACK;
            t.muted = Color32::from_gray(0x30);
            t.faint = Color32::from_gray(0x50);
            t.border = Color32::from_gray(0x90);
        }
    }
    if s.bg_mode != "solid" {
        // panels turn see-through over the gradient / picture
        let a = s.panel_alpha.clamp(0.0, 1.0);
        t.bg = t.bg.gamma_multiply(a * 0.7);
        t.panel = t.panel.gamma_multiply(a);
        t.dock = t.dock.gamma_multiply((a + 0.1).min(1.0));
        t.card = t.card.gamma_multiply((a + 0.12).min(1.0));
        t.border = t.border.gamma_multiply(a);
    }
    t
}

/// What the style depends on; restyle when it changes.
fn style_key(s: &Settings) -> String {
    let custom = s.custom_themes.iter().find(|k| k.id == s.theme).map(export_theme).unwrap_or_default();
    format!("{}|{}|{}|{}|{}|{}|{}|{custom}", s.theme, s.accent, s.text_scale, s.high_contrast, s.reduce_motion, s.bg_mode != "solid", s.panel_alpha)
}

pub const GREEN: Color32 = Color32::from_rgb(0x22, 0xc5, 0x5e);
pub const RED: Color32 = Color32::from_rgb(0xef, 0x44, 0x44);
pub const YELLOW: Color32 = Color32::from_rgb(0xea, 0xb3, 0x08);

pub const PALETTE: [u32; 12] = [
    0x6366f1, 0x8b5cf6, 0xec4899, 0xef4444, 0xf97316, 0xeab308, 0x22c55e, 0x14b8a6, 0x06b6d4, 0x3b82f6, 0xa1a1aa, 0xf5f5f4,
];

/// What Radmin VPN reliably carries per connection when it falls back to its relay servers.
pub const RADMIN_SAFE_KBPS: u32 = 2_800;

/// Lucide icon codepoints (embedded lucide.ttf, ISC license).
#[allow(dead_code)]
pub mod ic {
    pub const MIC: &str = "\u{e11b}";
    pub const MIC_OFF: &str = "\u{e11c}";
    pub const HEADPHONES: &str = "\u{e0f4}";
    pub const HEADPHONE_OFF: &str = "\u{e62d}";
    pub const SETTINGS: &str = "\u{e157}";
    pub const PHONE_OFF: &str = "\u{e13b}";
    pub const MONITOR_UP: &str = "\u{e426}";
    pub const MONITOR: &str = "\u{e120}";
    pub const HASH: &str = "\u{e0f2}";
    pub const VOLUME: &str = "\u{e1aa}";
    pub const VOLUME_X: &str = "\u{e1ab}";
    pub const PLUS: &str = "\u{e140}";
    pub const CHEVRON_DOWN: &str = "\u{e071}";
    pub const CHEVRON_RIGHT: &str = "\u{e073}";
    pub const SMILE: &str = "\u{e167}";
    pub const PAPERCLIP: &str = "\u{e130}";
    pub const SEND: &str = "\u{e4f6}";
    pub const REPLY: &str = "\u{e229}";
    pub const PENCIL: &str = "\u{e1f8}";
    pub const TRASH: &str = "\u{e18d}";
    pub const X: &str = "\u{e1b1}";
    pub const CROWN: &str = "\u{e1d5}";
    pub const USER: &str = "\u{e19e}";
    pub const USERS: &str = "\u{e1a3}";
    pub const LOG_OUT: &str = "\u{e111}";
    pub const COPY: &str = "\u{e0a2}";
    pub const DOWNLOAD: &str = "\u{e0b6}";
    pub const FILE: &str = "\u{e0c4}";
    pub const MAXIMIZE: &str = "\u{e115}";
    pub const MINIMIZE: &str = "\u{e11d}";
    pub const EYE: &str = "\u{e0be}";
    pub const EYE_OFF: &str = "\u{e0bf}";
    pub const SIGNAL: &str = "\u{e25e}";
    pub const BELL: &str = "\u{e05d}";
    pub const KEYBOARD: &str = "\u{e283}";
    pub const PALETTE: &str = "\u{e1dc}";
    pub const GLOBE: &str = "\u{e0eb}";
    pub const CODE: &str = "\u{e097}";
    pub const SHIELD: &str = "\u{e15b}";
    pub const CHECK: &str = "\u{e070}";
    pub const MENU: &str = "\u{e118}";
    pub const SCREEN_SHARE: &str = "\u{e152}";
    pub const SCREEN_SHARE_OFF: &str = "\u{e153}";
    pub const WIFI: &str = "\u{e1ad}";
    pub const CAMERA: &str = "\u{e068}";
    pub const VIDEO: &str = "\u{e1a4}";
    pub const VIDEO_OFF: &str = "\u{e1a5}";
    pub const SEARCH: &str = "\u{e154}";
    pub const MORE: &str = "\u{e0ba}";
    pub const PLAY: &str = "\u{e13f}";
    pub const PAUSE: &str = "\u{e131}";
    pub const EXPAND: &str = "\u{e116}";
    pub const SHRINK: &str = "\u{e11e}";
    pub const PIN: &str = "\u{e258}";
    pub const FORWARD: &str = "\u{e228}";
    pub const IMAGE: &str = "\u{e0f9}";
    pub const FOLDER: &str = "\u{e0dc}";
    pub const FILE_TEXT: &str = "\u{e0d0}";
    pub const EXTERNAL: &str = "\u{e0bd}";
    pub const SMILE_PLUS: &str = "\u{e300}";
    pub const LOCK: &str = "\u{e10e}";
    pub const PHONE: &str = "\u{e136}";
    pub const USER_PLUS: &str = "\u{e1a1}";
    pub const INBOX: &str = "\u{e0fa}";
    pub const HELP: &str = "\u{e082}";
    pub const GIFT: &str = "\u{e0e4}";
    pub const STICKER: &str = "\u{e301}";
    pub const AT: &str = "\u{e052}";
    pub const MESSAGE: &str = "\u{e11a}";
    pub const PIN_OFF: &str = "\u{e2b5}";
    pub const ARROW_DOWN: &str = "\u{e046}";
    pub const PIP: &str = "\u{e3b2}";
    pub const MOUSE: &str = "\u{e1c2}";
    pub const CIRCLE_X: &str = "\u{e088}";
    pub const BELL_OFF: &str = "\u{e05e}";
    pub const CHEVRON_UP: &str = "\u{e074}";
    pub const CHEVRON_LEFT: &str = "\u{e072}";
    pub const GAMEPAD: &str = "\u{e0e2}";
    pub const PAINTBRUSH: &str = "\u{e2e6}";
}

/// Server rail and channel / DM list widths (Discord's 72 + 240).
pub const RAIL_W: f32 = 72.0;
pub const SIDEBAR_W: f32 = 240.0;

pub fn icon(s: &str, size: f32) -> RichText {
    RichText::new(s).family(FontFamily::Name("icons".into())).size(size)
}

pub fn semibold(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).family(FontFamily::Name("semibold".into())).size(size)
}

pub fn bold(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).family(FontFamily::Name("bold".into())).size(size)
}

pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

pub fn bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Type scale (Discord's): sizes in points, multiplied by the text-size setting via the style.
#[allow(dead_code)]
pub mod ts {
    pub const BODY: f32 = 16.0;
    pub const NAME: f32 = 16.0;
    pub const CHANNEL: f32 = 16.0;
    pub const HEADER: f32 = 16.0;
    pub const MEMBER: f32 = 15.0;
    pub const SMALL: f32 = 12.0;
    pub const CATEGORY: f32 = 12.0;
    pub const SUB: f32 = 12.0;
    pub const MENU: f32 = 14.0;
}

pub fn rgb(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub fn user_color(id: u16, c: u32) -> Color32 {
    if c != 0 {
        rgb(c)
    } else {
        rgb(PALETTE[id as usize % 10])
    }
}

/// Small icon-only button with hover highlight.
pub fn icon_btn(ui: &mut egui::Ui, glyph: &str, color: Color32, tip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, th().active);
    }
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, glyph, FontId::new(17.0, FontFamily::Name("icons".into())), color);
    resp.on_hover_text(tip)
}

/// Discord-style pill segment (one option of a row of choices).
pub fn segment(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(14.0).color(if on { Color32::WHITE } else { th().text })).fill(if on { th().accent } else { th().active }).stroke(Stroke::NONE).corner_radius(6.0).min_size(Vec2::new(0.0, 32.0));
    ui.add(b)
}

/// Discord's switch: a 40×24 pill with a sliding knob.
pub fn toggle(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let (r, mut resp) = ui.allocate_exact_size(Vec2::new(40.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.12);
    let off = if th().dark { Color32::from_rgb(0x72, 0x76, 0x7d) } else { Color32::from_rgb(0x80, 0x84, 0x8e) };
    let bg = off.lerp_to_gamma(GREEN, t);
    let p = ui.painter();
    p.rect_filled(r, 12.0, bg);
    let x = egui::lerp(r.left() + 12.0..=r.right() - 12.0, t);
    p.circle_filled(egui::pos2(x, r.center().y), 9.0, Color32::WHITE);
    let glyph = if *on { ic::CHECK } else { ic::X };
    p.text(egui::pos2(x, r.center().y), egui::Align2::CENTER_CENTER, glyph, icon_font(11.0), bg);
    resp
}

/// A settings row: label (+ faint description) on the left, switch on the right.
pub fn toggle_row(ui: &mut egui::Ui, on: &mut bool, label: &str, desc: &str) -> egui::Response {
    ui.horizontal(|ui| {
        ui.set_min_height(36.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(label).size(15.0).color(th().strong));
            if !desc.is_empty() {
                ui.label(RichText::new(desc).size(12.5).color(th().faint));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| toggle(ui, on)).inner
    })
    .inner
}

/// One row of a context menu: full width, highlighted in the accent colour on hover (like Discord),
/// icon on the right. Returns true when clicked.
pub fn menu_item(ui: &mut egui::Ui, glyph: &str, label: &str, color: Color32) -> bool {
    let w = ui.available_width().max(188.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    let hov = resp.hovered();
    let danger = color == RED;
    if hov {
        ui.painter().rect_filled(r, 4.0, if danger { RED } else { th().accent });
    }
    let fg = if hov { Color32::WHITE } else { color };
    // one line; long names (audio devices…) end in "…" instead of spilling out of the menu
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), FontId::new(14.0, FontFamily::Name("semibold".into())), fg);
    job.wrap = egui::text::TextWrapping { max_width: (w - 16.0 - if glyph.is_empty() { 0.0 } else { 26.0 }).max(20.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    let gal = ui.painter().layout_job(job);
    ui.painter().galley(r.left_center() + Vec2::new(8.0, -gal.size().y / 2.0), gal, fg);
    if !glyph.is_empty() {
        ui.painter().text(r.right_center() - Vec2::new(8.0, 0.0), egui::Align2::RIGHT_CENTER, glyph, icon_font(16.0), fg);
    }
    if hov {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// The box around a context menu (Discord: dark card, 8 px padding, soft shadow).
pub fn menu_frame<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(th().card.to_opaque().lerp_to_gamma(Color32::BLACK, if th().dark { 0.18 } else { 0.0 }))
        .stroke(Stroke::new(1.0_f32, th().border.to_opaque()))
        .corner_radius(8.0)
        .inner_margin(8.0)
        .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if th().dark { 120 } else { 40 }) })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);
            add(ui)
        })
        .inner
}

/// Thin divider between menu groups.
pub fn menu_sep(ui: &mut egui::Ui) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 9.0), Sense::hover());
    ui.painter().line_segment([egui::pos2(r.left() + 6.0, r.center().y), egui::pos2(r.right() - 6.0, r.center().y)], Stroke::new(1.0_f32, th().border.to_opaque()));
}

/// Yellow inline warning box.
pub fn warn(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new().fill(YELLOW.gamma_multiply(0.12)).stroke(Stroke::new(1.0_f32, YELLOW.gamma_multiply(0.4))).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(format!("⚠  {text}")).color(Color32::from_rgb(0xfd, 0xe0, 0x47)));
    });
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("lucide".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/lucide.ttf"))));
    // SF Pro Display: Regular for text, Medium stands in for semibold, Bold for **bold** and headings
    fonts.font_data.insert("sf".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/SFProDisplay-Regular.otf"))));
    fonts.font_data.insert("sf-medium".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/SFProDisplay-Medium.otf"))));
    fonts.font_data.insert("sf-bold".into(), Arc::new(egui::FontData::from_static(include_bytes!("../assets/fonts/SFProDisplay-Bold.otf"))));
    let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let load = |f: &str| std::fs::read(format!("{win}\\Fonts\\{f}")).ok();
    let prop: Vec<String> = vec!["sf".into()];
    let semi: Vec<String> = vec!["sf-medium".into()];
    let mut tail: Vec<String> = Vec::new();
    // Segoe UI after SF Pro covers scripts SF Pro lacks (Greek extended, Cyrillic gaps, etc.)
    if let Some(b) = load("segoeui.ttf") {
        fonts.font_data.insert("segoe".into(), Arc::new(egui::FontData::from_owned(b)));
        tail.push("segoe".into());
    }
    if let Some(b) = load("seguiemj.ttf") {
        fonts.font_data.insert("emoji".into(), Arc::new(egui::FontData::from_owned(b)));
        tail.push("emoji".into());
    }
    if let Some(b) = load("seguisym.ttf") {
        fonts.font_data.insert("symbol".into(), Arc::new(egui::FontData::from_owned(b)));
        tail.push("symbol".into());
    }
    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut p = prop.clone();
    p.extend(tail.iter().cloned());
    p.extend(defaults.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, p.clone());
    let mut sb = semi;
    sb.extend(p.iter().cloned());
    fonts.families.insert(FontFamily::Name("semibold".into()), sb);
    let mut bd = vec!["sf-bold".to_string()];
    bd.extend(p.iter().cloned());
    fonts.families.insert(FontFamily::Name("bold".into()), bd);
    let mut icons = vec!["lucide".to_string()];
    icons.extend(p);
    fonts.families.insert(FontFamily::Name("icons".into()), icons);
    ctx.set_fonts(fonts);
}

fn setup_style(ctx: &egui::Context, s: &Settings) {
    let t = resolve_theme(s);
    THEME.with(|c| c.set(t));
    let mut v = if t.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = t.bg;
    // popups and menus stay opaque even over a see-through theme
    v.window_fill = t.card.to_opaque();
    v.window_stroke = Stroke::new(1.0_f32, t.border);
    v.window_corner_radius = 10.0.into();
    v.extreme_bg_color = if t.dark { t.dock.to_opaque() } else { Color32::WHITE };
    v.faint_bg_color = t.panel;
    v.code_bg_color = t.card;
    v.selection.bg_fill = t.accent.gamma_multiply(0.55);
    v.selection.stroke = Stroke::new(1.0_f32, t.accent);
    v.hyperlink_color = if t.dark { Color32::from_rgb(0x60, 0xa5, 0xfa) } else { Color32::from_rgb(0x00, 0x5f, 0xcc) };
    v.override_text_color = Some(t.text);
    v.slider_trailing_fill = true;
    let hov = if t.dark { t.active.gamma_multiply(1.25) } else { t.active.gamma_multiply(0.95) };
    let w = &mut v.widgets;
    for (st, fill) in [(&mut w.inactive, t.active), (&mut w.hovered, hov), (&mut w.active, t.accent.gamma_multiply(0.5))] {
        st.bg_fill = fill;
        st.weak_bg_fill = fill;
        st.bg_stroke = Stroke::new(1.0_f32, t.border);
        st.corner_radius = 6.0.into();
        st.fg_stroke.color = t.text;
    }
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, t.border);
    w.noninteractive.corner_radius = 6.0.into();
    w.noninteractive.fg_stroke.color = t.text;
    w.open.corner_radius = 6.0.into();
    v.popup_shadow = egui::epaint::Shadow { offset: [0, 6], blur: 18, spread: 0, color: Color32::from_black_alpha(if t.dark { 140 } else { 40 }) };
    v.window_shadow = v.popup_shadow;
    ctx.set_visuals(v);
    let k = s.text_scale.clamp(0.8, 1.5);
    ctx.style_mut(|st| {
        st.spacing.item_spacing = Vec2::new(8.0, 5.0);
        st.spacing.button_padding = Vec2::new(10.0, 4.0);
        st.spacing.interact_size.y = 22.0;
        st.spacing.slider_width = 220.0;
        st.text_styles.insert(egui::TextStyle::Body, FontId::proportional(15.0 * k));
        st.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0 * k));
        st.text_styles.insert(egui::TextStyle::Small, FontId::proportional(12.0 * k));
        st.text_styles.insert(egui::TextStyle::Monospace, FontId::monospace(13.5 * k));
        st.text_styles.insert(egui::TextStyle::Heading, FontId::new(20.0 * k, FontFamily::Name("bold".into())));
        st.animation_time = if s.reduce_motion { 0.0 } else { 0.08 };
    });
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Profile,
    Voice,
    Screen,
    Appearance,
    Notifications,
    Keybinds,
    Camera,
    Network,
    Chat,
    Dev,
}

#[derive(PartialEq, Clone, Copy)]
enum Binding {
    Ptt,
    Mute,
    Deafen,
    Stream,
    Camera,
    Disconnect,
    Pip,
}

const BINDINGS: [(Binding, &str, &str); 7] = [
    (Binding::Ptt, "Push to talk", "Hold to talk (Input Mode: Push to Talk)"),
    (Binding::Mute, "Toggle mute", "Mute / unmute your mic"),
    (Binding::Deafen, "Toggle deafen", "Stop hearing everyone (and mute)"),
    (Binding::Stream, "Start / stop screen share", "Go live with your last screen settings"),
    (Binding::Camera, "Camera on / off", "Turn your webcam stream on or off"),
    (Binding::Disconnect, "Leave voice", "Disconnect from the voice channel"),
    (Binding::Pip, "Pop out stream", "Pop the stream you're watching out on top of other apps"),
];

/// Tray events are handled off the UI thread so they work while the window is hidden.
static QUIT: AtomicBool = AtomicBool::new(false);

/// The main window: titled "diskurt" and owned by this process (another copy may be running).
fn main_hwnd() -> windows_sys::Win32::Foundation::HWND {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, InternalGetWindowText};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == GetCurrentProcessId() {
            let mut buf = [0u16; 16];
            // InternalGetWindowText: GetWindowText would *send* WM_GETTEXT to windows of other
            // threads (wgpu's hidden helpers) and wait for them forever — a deadlock
            let n = InternalGetWindowText(h, buf.as_mut_ptr(), buf.len() as i32);
            if String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())]) == "diskurt" {
                *(out as *mut HWND) = h;
                return 0;
            }
        }
        1
    }
    let mut h: HWND = std::ptr::null_mut();
    unsafe { EnumWindows(Some(each), &mut h as *mut HWND as LPARAM) };
    h
}

static FULLSCREEN: AtomicBool = AtomicBool::new(false);
static FS_SAVED: parking_lot::Mutex<Option<(i32, i32, i32, i32)>> = parking_lot::Mutex::new(None);

/// Whether the main window covers its whole monitor.
pub fn is_fullscreen() -> bool {
    FULLSCREEN.load(Ordering::Relaxed)
}

/// Fullscreen for the main window, done by hand: winit's fullscreen on our styled borderless
/// window makes Windows draw a classic caption bar across the top. Covers the window's monitor
/// (taskbar included) and puts it back exactly where it was.
pub fn win_fullscreen(on: bool) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SetForegroundWindow, SetWindowPos, HWND_TOP, SWP_FRAMECHANGED, SWP_NOOWNERZORDER};
    if FULLSCREEN.load(Ordering::Relaxed) == on {
        return;
    }
    let h = main_hwnd();
    if h.is_null() {
        return;
    }
    unsafe {
        if on {
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            *FS_SAVED.lock() = Some((r.left, r.top, r.right - r.left, r.bottom - r.top));
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) == 0 {
                return;
            }
            let m = mi.rcMonitor;
            SetWindowPos(h, HWND_TOP, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
            SetForegroundWindow(h);
        } else if let Some((x, y, w, hh)) = FS_SAVED.lock().take() {
            SetWindowPos(h, HWND_TOP, x, y, w, hh, SWP_FRAMECHANGED | SWP_NOOWNERZORDER);
        }
    }
    FULLSCREEN.store(on, Ordering::Relaxed);
}

/// Bring the main window back with plain Win32 calls: while it's hidden egui doesn't run,
/// so viewport commands alone would sit in the queue until something else wakes it.
fn show_main(ctx: &egui::Context) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW};
    let h = main_hwnd();
    if !h.is_null() {
        unsafe {
            ShowWindow(h, SW_SHOW);
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
        }
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    ctx.request_repaint();
}

/// Borderless windows lose the taskbar's minimize/restore unless they carry these styles.
fn fix_window_styles() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWL_STYLE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU};
    let h = main_hwnd();
    if h.is_null() {
        return;
    }
    unsafe {
        let st = GetWindowLongPtrW(h, GWL_STYLE);
        SetWindowLongPtrW(h, GWL_STYLE, (st | WS_MINIMIZEBOX as isize) & !((WS_SYSMENU | WS_MAXIMIZEBOX) as isize));
    }
}

#[derive(PartialEq, Clone)]
pub enum PackTarget {
    Channel(u32),
    Dm(String),
}

/// A dropped folder being packed before it's sent.
pub struct Pack {
    pub prog: Arc<crate::folder::Progress>,
    pub to: PackTarget,
    pub name: String,
}

pub struct App {
    s: Settings,
    saved: Settings,
    ips: Vec<(String, Ipv4Addr)>,
    server: Option<server::Server>,
    client: Option<Client>,
    chat_input: String,
    show_settings: bool,
    tab: Tab,
    textures: HashMap<u16, (egui::TextureHandle, u64)>,
    focused: Option<u16>,
    error: Option<String>,
    firewall_ok: bool,
    ffmpeg_ok: bool,
    in_devs: Vec<String>,
    out_devs: Vec<String>,
    binding: Option<Binding>,
    muted: bool,
    deafened: bool,
    fullscreen: bool,
    last_save: Instant,
    view: View,
    reply_to: Option<u64>,
    editing: Option<u64>,
    last_typing: Instant,
    new_channel: Option<(String, bool)>,
    profile_card: Option<(u16, egui::Pos2)>,
    emoji_open: Option<emoji::Target>,
    collapsed: HashSet<bool>,
    sent_profile: (String, u32, String, String, u8, Option<String>, Option<String>),
    _tray: Option<tray_icon::TrayIcon>,
    browser: Option<crate::discovery::Browser>,
    advertiser: Option<crate::discovery::Advertiser>,
    show_manual: bool,
    style_key: String,
    applied_zoom: f32,
    go_live: Option<Vec<(u32, String)>>,
    voice_since: Option<(u32, Instant)>,
    toasts: Vec<(String, String, Instant, Color32)>,
    media: media::MediaStore,
    viewer: Option<(u64, std::path::PathBuf, String)>,
    viewer_zoom: Option<(f32, Vec2)>,
    gif_send: Option<std::path::PathBuf>,
    /// online GIF picked in the picker; sent as its link
    gif_url: Option<String>,
    gif_search: Arc<parking_lot::Mutex<crate::gifs::Search>>,
    gif_query: String,
    emoji_query: String,
    peer: Arc<crate::peer::PeerService>,
    mode: home::Mode,
    dm_open: Option<String>,
    dm_input: String,
    people_query: String,
    confirm: Option<Confirm>,
    channel_edit: Option<dialogs::ChannelEdit>,
    server_edit: Option<dialogs::ServerEdit>,
    wizard: Option<dialogs::Wizard>,
    player: Option<viewers::PlayerView>,
    popped: HashSet<u16>,
    remote_expanded: bool,
    /// my own stream preview is paused while diskurt is in the background
    self_paused: bool,
    packs: Vec<Pack>,
    unzips: Vec<(Arc<crate::folder::Progress>, String)>,
    pasted_files: Vec<std::path::PathBuf>,
    focus_composer: bool,
    paste_down: bool,
    styled: bool,
    last_seen_sync: Instant,
    msg_search: Option<String>,
    show_pins: bool,
    jump_to: Option<u64>,
    /// (channel, first unread message id) for the "new messages" line
    new_line: Option<(u32, u64)>,
    control_last: (Instant, Option<(f32, f32)>, egui::Modifiers),
    cropper: Option<dialogs::Cropper>,
    server_edit_req: bool,
    /// message being forwarded: (text, local file)
    forward: Option<(String, Option<std::path::PathBuf>)>,
    /// files waiting for Send in the channel composer / DM composer
    pending: Vec<std::path::PathBuf>,
    dm_pending: Vec<std::path::PathBuf>,
    drag_channel: Option<u32>,
    drag_user: Option<u16>,
    scroll_bottom: bool,
    seen_count: usize,
    msg_menu: Option<(u64, egui::Pos2)>,
    /// background picture texture, by path
    bg_tex: Option<(String, Option<egui::TextureHandle>)>,
    /// startup checks running in the background: (firewall rule ok, ffmpeg works)
    checks: Arc<parking_lot::Mutex<(Option<bool>, Option<bool>)>>,
    /// image editor (opened from the image viewer)
    editor: Option<editor::Editor>,
    /// webcam preview on the Camera settings page (and its texture)
    cam_preview: Option<crate::campreview::CamPreview>,
    cam_tex: Option<(u64, egui::TextureHandle)>,
    /// my voice channel last frame, to notice leaving / switching rooms
    last_voice: Option<u32>,
    /// when I started watching each stream (room changes need a moment to arrive)
    watch_started: HashMap<u16, Instant>,
    /// streams I closed myself: auto-watch leaves them alone until they go live again
    watch_dismissed: HashSet<u16>,
    /// DISKURT_UI_STATE: a UI state to open on start (for screenshots / testing)
    ui_state: Option<String>,
    /// message shown as hovered because of DISKURT_UI_STATE=hover:<id>
    ui_state_hover: Option<u64>,
}

fn list_ips() -> Vec<(String, Ipv4Addr)> {
    let mut v: Vec<(String, Ipv4Addr)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(a) if !a.is_loopback() && !a.is_link_local() => Some((i.name, a)),
            _ => None,
        })
        .collect();
    v.sort_by_key(|(n, a)| !(a.octets()[0] == 26 || n.to_lowercase().contains("radmin")));
    v
}

pub fn human(b: u64) -> String {
    let b = b as f64;
    if b > 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b > 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else {
        format!("{:.0} KB", b / 1e3)
    }
}

fn vk_name(vk: u32) -> String {
    match vk {
        0 => "Not set".into(),
        0x04 => "Mouse 3".into(),
        0x05 => "Mouse 4".into(),
        0x06 => "Mouse 5".into(),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0d => "Enter".into(),
        0x10 | 0xa0 | 0xa1 => "Shift".into(),
        0x11 | 0xa2 | 0xa3 => "Ctrl".into(),
        0x12 | 0xa4 | 0xa5 => "Alt".into(),
        0x13 => "Pause".into(),
        0x14 => "CapsLock".into(),
        0x1b => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDn".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x2d => "Insert".into(),
        0x2e => "Delete".into(),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6f),
        0xc0 => "`".into(),
        0x30..=0x39 | 0x41..=0x5a => (vk as u8 as char).to_string(),
        _ => format!("Key 0x{vk:02X}"),
    }
}

fn autostart_set(on: bool) {
    use std::os::windows::process::CommandExt;
    let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let mut c = std::process::Command::new("reg");
    if on {
        let launcher = crate::settings::install_dir().join("launcher.exe");
        let exe = if launcher.exists() { launcher.to_string_lossy().to_string() } else { std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default() };
        c.args(["add", key, "/v", "diskurt", "/t", "REG_SZ", "/d", &format!("\"{exe}\" --tray"), "/f"]);
    } else {
        c.args(["delete", key, "/v", "diskurt", "/f"]);
    }
    let _ = c.creation_flags(0x0800_0000).output();
}

fn make_tray(ctx: &egui::Context) -> Option<tray_icon::TrayIcon> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, TrayIconBuilder, TrayIconEvent};
    let menu = Menu::new();
    let open = MenuItem::with_id("open", "Open diskurt", true, None);
    let quit = MenuItem::with_id("quit", "Quit diskurt", true, None);
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit]).ok()?;
    let icon = tray_icon::Icon::from_rgba(crate::icon::icon_rgba(32), 32, 32).ok()?;
    let tray = TrayIconBuilder::new().with_icon(icon).with_tooltip("diskurt").with_menu(Box::new(menu)).build().ok()?;
    let show = {
        let ctx = ctx.clone();
        move || show_main(&ctx)
    };
    {
        let (show, ctx) = (show.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
            if e.id.0 == "quit" {
                QUIT.store(true, Ordering::SeqCst);
                show_main(&ctx);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx.request_repaint();
                // if the event loop is still asleep, don't leave a zombie in the tray
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(4));
                    std::process::exit(0);
                });
            } else {
                show();
            }
        }));
    }
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, .. } | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = e {
            show();
        }
    }));
    Some(tray)
}

impl App {
    pub fn new(cc: &eframe::CreationContext, mut s: Settings, _hidden: bool) -> Self {
        setup_fonts(&cc.egui_ctx);
        setup_style(&cc.egui_ctx, &s);
        cc.egui_ctx.set_zoom_factor(s.ui_scale.clamp(0.6, 2.0));
        let ips = list_ips();
        if s.bind_ip.is_empty() || (!ips.iter().any(|i| i.1.to_string() == s.bind_ip) && s.bind_ip != "0.0.0.0") {
            s.bind_ip = ips.first().map(|i| i.1.to_string()).unwrap_or_else(|| "0.0.0.0".into());
        }
        let exe = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        // nothing here may block the first frame: the firewall rule needs a UAC prompt (which
        // Windows often opens *behind* other windows) and the first ffmpeg run can sit in an
        // antivirus scan — both made a new PC show a blank window. They run in the background.
        let checks: Arc<parking_lot::Mutex<(Option<bool>, Option<bool>)>> = Default::default();
        {
            let (checks, s2, exe) = (checks.clone(), s.clone(), exe.clone());
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let ff = video::ffmpeg_available(&s2);
                checks.lock().1 = Some(ff);
                ctx.request_repaint();
                let ok = (firewall::rule_exists() && s2.firewall_path == exe) || firewall::install().is_ok();
                checks.lock().0 = Some(ok);
                ctx.request_repaint();
            });
        }
        let (firewall_ok, ffmpeg_ok) = (true, std::path::Path::new(&video::ffmpeg_path(&s)).exists());
        s.save();
        let bind_ip: IpAddr = s.bind_ip.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        let peer = crate::peer::PeerService::start(bind_ip, s.dm_port, crate::peer::Profile { uid: s.uid.clone(), name: s.nickname.clone(), color: s.color, status: s.status.clone(), about: s.about.clone(), presence: s.presence, dm_port: 0, avatar: s.avatar.clone(), banner: s.banner.clone() });
        peer.set_ctx(&cc.egui_ctx);
        emoji::init(&cc.egui_ctx);
        let icon_tex = cc.egui_ctx.load_texture("app-icon", egui::ColorImage::from_rgba_unmultiplied([128, 128], &crate::icon::icon_rgba(128)), egui::TextureOptions::LINEAR);
        cc.egui_ctx.data_mut(|d| d.insert_temp(egui::Id::new("app-icon"), icon_tex));
        // snappier wheel scrolling in long chats; one pass per frame — egui's second ("discard")
        // pass replays the same input, so a click toggled things twice (reactions, collapse…)
        cc.egui_ctx.options_mut(|o| {
            o.line_scroll_speed = 110.0;
            o.max_passes = std::num::NonZeroUsize::MIN;
        });
        let mut app = Self {
            saved: s.clone(),
            ips,
            server: None,
            client: None,
            chat_input: String::new(),
            show_settings: false,
            tab: Tab::Profile,
            textures: HashMap::new(),
            focused: None,
            error: None,
            firewall_ok,
            ffmpeg_ok,
            checks,
            in_devs: audio::list_devices(true),
            out_devs: audio::list_devices(false),
            binding: None,
            muted: false,
            deafened: false,
            fullscreen: false,
            last_save: Instant::now(),
            view: View::Text(1),
            reply_to: None,
            editing: None,
            last_typing: Instant::now(),
            new_channel: None,
            profile_card: None,
            emoji_open: None,
            collapsed: HashSet::new(),
            sent_profile: Default::default(),
            _tray: make_tray(&cc.egui_ctx),
            browser: crate::discovery::Browser::start(),
            advertiser: None,
            show_manual: false,
            style_key: style_key(&s),
            applied_zoom: s.ui_scale,
            go_live: None,
            voice_since: None,
            toasts: Vec::new(),
            media: Default::default(),
            viewer: None,
            viewer_zoom: None,
            gif_send: None,
            gif_url: None,
            gif_search: Default::default(),
            gif_query: String::new(),
            emoji_query: String::new(),
            peer,
            mode: home::Mode::Lobby,
            dm_open: None,
            dm_input: String::new(),
            people_query: String::new(),
            confirm: None,
            channel_edit: None,
            server_edit: None,
            wizard: None,
            player: None,
            popped: HashSet::new(),
            remote_expanded: false,
            self_paused: false,
            packs: Vec::new(),
            unzips: Vec::new(),
            pasted_files: Vec::new(),
            focus_composer: false,
            paste_down: false,
            styled: false,
            last_seen_sync: Instant::now(),
            msg_search: None,
            show_pins: false,
            jump_to: None,
            new_line: None,
            control_last: (Instant::now(), None, egui::Modifiers::NONE),
            cropper: None,
            server_edit_req: false,
            forward: None,
            pending: Vec::new(),
            dm_pending: Vec::new(),
            drag_channel: None,
            drag_user: None,
            scroll_bottom: false,
            seen_count: 0,
            msg_menu: None,
            bg_tex: None,
            last_voice: None,
            cam_preview: None,
            editor: None,
            cam_tex: None,
            watch_started: HashMap::new(),
            watch_dismissed: HashSet::new(),
            ui_state: std::env::var("DISKURT_UI_STATE").ok().filter(|v| !v.is_empty()),
            ui_state_hover: None,
            s,
        };
        if app.s.auto_host {
            app.host(&cc.egui_ctx);
        } else if app.s.auto_join && !app.s.host_addr.trim().is_empty() {
            app.join_text(&cc.egui_ctx);
        }
        app
    }

    fn bind(&self) -> IpAddr {
        self.s.bind_ip.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
    }

    /// True when the session runs over Radmin (26.x addresses), where bandwidth is limited.
    pub(crate) fn over_radmin(&self) -> bool {
        let host = self.client.as_ref().map(|c| c.host.ip()).or_else(|| self.s.host_addr.split(':').next().and_then(|h| h.parse().ok()));
        let is26 = |ip: IpAddr| matches!(ip, IpAddr::V4(v) if v.octets()[0] == 26);
        host.map(is26).unwrap_or(false) || is26(self.bind())
    }

    /// Host on the configured port, or the next free one if it's busy (e.g. a previous session
    /// still releasing it, or another app). Friends joining by bare IP scan the same range.
    fn host(&mut self, ctx: &egui::Context) {
        let mut bind = self.bind();
        if !bind.is_unspecified() && !self.ips.iter().any(|i| IpAddr::V4(i.1) == bind) {
            // the saved IP no longer exists (Radmin off, new network) — listen everywhere instead
            bind = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        }
        let mut last_err = String::new();
        for port in self.s.port..self.s.port.saturating_add(crate::proto::PORT_RANGE) {
            match server::start(bind, port, self.s.password.clone(), None, self.s.video_queue_frames, self.s.tcp_nodelay, crate::settings::sub_dir("server")) {
                Ok(srv) => {
                    let addr = if bind.is_unspecified() { SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port) } else { srv.addr };
                    let names = srv.activity_fn();
                    let server_name = srv.name_fn();
                    let (instance, pw): (u64, bool) = (rand::random(), !self.s.password.is_empty());
                    let host_name = self.s.nickname.clone();
                    self.advertiser = Some(crate::discovery::advertise(move || crate::discovery::make_beacon(instance, host_name.clone(), server_name(), port, pw, names())));
                    self.server = Some(srv);
                    self.join_addr(ctx, addr);
                    return;
                }
                Err(e) => last_err = e.to_string(),
            }
        }
        self.error = Some(format!("Couldn't open any port {}–{} — {last_err}", self.s.port, self.s.port + crate::proto::PORT_RANGE - 1));
    }

    fn join_text(&mut self, ctx: &egui::Context) {
        let txt = self.s.host_addr.trim().to_string();
        if let Ok(a) = txt.parse::<SocketAddr>() {
            self.join_addr(ctx, a);
            return;
        }
        let Ok(ip) = txt.parse::<IpAddr>() else {
            self.error = Some("Enter the host's IP, e.g. 26.12.34.56".into());
            return;
        };
        // bare IP: try the default port, then scan the range the host may have moved to
        let first = SocketAddr::new(ip, self.s.port);
        if std::net::TcpStream::connect_timeout(&first, std::time::Duration::from_secs(3)).is_ok() {
            self.join_addr(ctx, first);
            return;
        }
        for port in self.s.port + 1..self.s.port.saturating_add(crate::proto::PORT_RANGE) {
            let a = SocketAddr::new(ip, port);
            if std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_millis(600)).is_ok() {
                self.join_addr(ctx, a);
                return;
            }
        }
        self.error = Some(format!("Nobody is hosting on {ip} (ports {}–{}). Check the IP, that they clicked Host, and that Radmin shows them online.", self.s.port, self.s.port + crate::proto::PORT_RANGE - 1));
    }

    fn join_addr(&mut self, ctx: &egui::Context, addr: SocketAddr) {
        match Client::connect(&self.s, self.bind(), addr, self.peer.port, ctx.clone()) {
            Ok(c) => {
                c.set_profile(&self.s);
                self.sent_profile = (self.s.nickname.clone(), self.s.color, self.s.status.clone(), self.s.about.clone(), self.s.presence, self.s.avatar.clone(), self.s.banner.clone());
                // land in the first text channel; voice is joined only when you click a voice channel
                let first_text = c.session.lock().channels.iter().find(|c| !c.voice).map(|c| c.id);
                self.view = View::Text(first_text.unwrap_or(1));
                self.mode = home::Mode::Server;
                self.client = Some(c);
                self.error = None;
                self.muted = false;
                self.deafened = false;
                self.push_live();
            }
            Err(e) => {
                self.server = None;
                self.error = Some(format!("Couldn't connect to {addr} — {e}"));
            }
        }
    }

    fn leave(&mut self) {
        self.client = None;
        self.advertiser = None;
        self.server = None;
        self.textures.clear();
        self.focused = None;
        self.profile_card = None;
        self.reply_to = None;
        self.editing = None;
        self.popped.clear();
        self.self_paused = false;
        self.channel_edit = None;
        self.server_edit = None;
        self.msg_search = None;
        self.show_pins = false;
        self.new_line = None;
        if self.mode == home::Mode::Server {
            self.mode = home::Mode::Lobby;
        }
    }

    fn push_live(&self) {
        if let Some(c) = &self.client {
            c.apply_live(&self.s);
        }
    }

    fn lobby(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(th().bg)).show(ctx, |ui| {
            // scrolls when the window is short, so the card never gets cut off
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.08).clamp(16.0, 80.0));
                let tex = match ctx.data(|d| d.get_temp::<egui::TextureHandle>(egui::Id::new("app-icon"))) {
                    Some(t) => t,
                    None => {
                        let t = ctx.load_texture("app-icon", egui::ColorImage::from_rgba_unmultiplied([128, 128], &crate::icon::icon_rgba(128)), egui::TextureOptions::LINEAR);
                        ctx.data_mut(|d| d.insert_temp(egui::Id::new("app-icon"), t.clone()));
                        t
                    }
                };
                ui.add(egui::Image::new(&tex).fit_to_exact_size(Vec2::splat(72.0)));
                ui.add_space(8.0);
                ui.label(bold("diskurt", 34.0).color(th().strong));
                ui.label(RichText::new("voice · screen share · chat · files — over Radmin or your LAN").size(15.0).color(th().muted));
                ui.add_space(22.0);
                egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(12.0).inner_margin(24.0).show(ui, |ui| {
                    ui.set_width(440.0);
                    ui.vertical(|ui| {
                        let full = ui.available_width();
                        section(ui, "DISPLAY NAME");
                        ui.add(egui::TextEdit::singleline(&mut self.s.nickname).char_limit(32).desired_width(f32::INFINITY).margin(Vec2::new(10.0, 8.0)));
                        ui.add_space(10.0);
                        ui.columns(2, |cols| {
                            section(&mut cols[0], "YOUR IP");
                            ip_combo(&mut cols[0], &mut self.s.bind_ip, &self.ips);
                            section(&mut cols[1], "PASSWORD");
                            cols[1].add(egui::TextEdit::singleline(&mut self.s.password).password(true).hint_text("optional").desired_width(f32::INFINITY).margin(Vec2::new(10.0, 6.0)));
                        });
                        ui.add_space(16.0);
                        let wide = |t: &str, fill: Color32| egui::Button::new(semibold(t, 15.0).color(Color32::WHITE)).fill(fill).corner_radius(8.0).min_size(Vec2::new(full, 44.0));
                        let busy = self.client.as_ref().map(|c| c.session.lock().server_name());
                        if let Some(name) = &busy {
                            egui::Frame::new().fill(th().accent.gamma_multiply(0.15)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(format!("You're in {name}. Leave it to host or join another.")).color(th().text));
                                    if ui.add(egui::Button::new(RichText::new(if self.server.is_some() { "Close server" } else { "Leave" }).color(Color32::WHITE)).fill(RED.gamma_multiply(0.8))).clicked() {
                                        self.confirm = Some(Confirm::Leave);
                                    }
                                });
                            });
                            ui.add_space(10.0);
                        }
                        let has_server = crate::server::has_data(&crate::settings::sub_dir("server"));
                        if ui.add_enabled(busy.is_none(), wide(if has_server { "Host my server" } else { "Create & host a server" }, th().accent)).on_hover_text("Friends on your Radmin network see it and join with one click").clicked() {
                            self.start_hosting(ctx);
                        }
                        ui.add_space(18.0);
                        section(ui, "SESSIONS ON YOUR NETWORK");
                        let found = self.browser.as_ref().map(|b| b.list()).unwrap_or_default();
                        if found.is_empty() {
                            egui::Frame::new().fill(th().bg).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(14.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.add(egui::Spinner::new().size(14.0).color(th().faint));
                                    ui.label(RichText::new(if self.browser.is_some() { "Looking for friends hosting on Radmin / LAN…" } else { "Auto-scan unavailable (port 47799 busy) — join by IP below." }).color(th().muted));
                                });
                            });
                        }
                        let mut join: Option<SocketAddr> = None;
                        for f in &found {
                            let b = &f.beacon;
                            egui::Frame::new().fill(th().bg).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(8.0).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                                    session_ui::draw_avatar(ui.painter(), r.center(), 36.0, (b.instance % 997) as u16, 0, &b.host, false, Some(GREEN), th().bg);
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(semibold(if b.name.is_empty() { format!("{}'s server", b.host) } else { b.name.clone() }, 14.5).color(th().strong));
                                            if b.password {
                                                ui.label(icon(ic::SHIELD, 12.0).color(th().faint)).on_hover_text("Password protected — type it in the password box above");
                                            }
                                        });
                                        let who = if b.names.is_empty() { "empty".to_string() } else { b.names.iter().take(4).cloned().collect::<Vec<_>>().join(", ") };
                                        ui.label(RichText::new(format!("{} online · {who}", b.users)).size(12.0).color(th().faint)).on_hover_text(f.addr.to_string());
                                    });
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let ok = b.version == crate::proto::VERSION;
                                        let btn = egui::Button::new(semibold(if ok { "Join" } else { "Update needed" }, 14.0).color(Color32::WHITE)).fill(if ok { Color32::from_rgb(0x16, 0xa3, 0x4a) } else { th().active }).corner_radius(8.0).min_size(Vec2::new(80.0, 32.0));
                                        if ui.add_enabled(ok && busy.is_none(), btn).on_disabled_hover_text(if ok { "Leave your current server first" } else { "One of you needs to restart diskurt to update" }).clicked() {
                                            join = Some(f.addr);
                                        }
                                    });
                                });
                            });
                            ui.add_space(4.0);
                        }
                        if let Some(a) = join {
                            self.s.host_addr = a.ip().to_string();
                            self.join_addr(ctx, a);
                        }
                        ui.add_space(4.0);
                        if ui.add(egui::Label::new(RichText::new(format!("{}  Join by IP", if self.show_manual { ic::CHEVRON_DOWN } else { ic::CHEVRON_RIGHT })).family(FontFamily::Name("icons".into())).size(13.0).color(th().muted)).sense(Sense::click())).clicked() {
                            self.show_manual = !self.show_manual;
                        }
                        if self.show_manual {
                            ui.horizontal(|ui| {
                                let r = ui.add(egui::TextEdit::singleline(&mut self.s.host_addr).hint_text("their IP, e.g. 26.12.34.56").desired_width(full - 104.0).margin(Vec2::new(10.0, 8.0)));
                                let go = ui.add_enabled(busy.is_none(), egui::Button::new(semibold("Join", 14.0).color(Color32::WHITE)).fill(th().accent).corner_radius(8.0).min_size(Vec2::new(90.0, 34.0))).clicked();
                                if busy.is_none() && (go || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))) {
                                    self.join_text(ctx);
                                }
                            });
                        }
                        ctx.request_repaint_after(std::time::Duration::from_millis(700));
                        if let Some(e) = &self.error {
                            ui.add_space(10.0);
                            egui::Frame::new().fill(RED.gamma_multiply(0.15)).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(RichText::new(e).color(Color32::from_rgb(0xfc, 0xa5, 0xa5)));
                            });
                        }
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            self.status_chips(ui);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_btn(ui, ic::SETTINGS, th().muted, "Settings").clicked() {
                                    self.show_settings = true;
                                }
                            });
                        });
                    });
                });
                ui.add_space(24.0);
            });
            });
        });
    }

    /// Seamless title bar drawn in the app's own colours (the native one is disabled).
    fn title_bar(&mut self, ctx: &egui::Context) {
        let t = th();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let context = match self.mode {
            home::Mode::Home => Some(match &self.dm_open {
                Some(uid) => format!("@{}", self.peer.contacts.lock().get(uid).map(|c| c.profile.name.clone()).unwrap_or_default()),
                None => "People".to_string(),
            }),
            home::Mode::Server => self.client.as_ref().map(|c| {
                let ss = c.session.lock();
                let ch = match self.view {
                    View::Text(id) | View::Voice(id) => ss.channels.iter().find(|c| c.id == id).map(|c| c.name.clone()).unwrap_or_default(),
                };
                format!("{}  ·  {ch}", ss.server_name())
            }),
            home::Mode::Lobby => None,
        };
        egui::TopBottomPanel::top("titlebar").exact_height(30.0).frame(egui::Frame::new().fill(t.dock)).show_separator_line(false).show(ctx, |ui| {
            let full = ui.max_rect();
            let drag = ui.interact(full, egui::Id::new("titlebar-drag"), Sense::click_and_drag());
            if drag.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            let p = ui.painter();
            let tex = ctx.data(|d| d.get_temp::<egui::TextureHandle>(egui::Id::new("app-icon")));
            let tex = tex.unwrap_or_else(|| {
                let tx = ctx.load_texture("app-icon", egui::ColorImage::from_rgba_unmultiplied([128, 128], &crate::icon::icon_rgba(128)), egui::TextureOptions::LINEAR);
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("app-icon"), tx.clone()));
                tx
            });
            p.image(tex.id(), egui::Rect::from_center_size(full.left_center() + Vec2::new(18.0, 0.0), Vec2::splat(16.0)), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            p.text(full.left_center() + Vec2::new(34.0, 0.0), egui::Align2::LEFT_CENTER, "diskurt", FontId::new(12.5, FontFamily::Name("semibold".into())), t.muted);
            if let Some(cx) = context {
                p.text(full.center(), egui::Align2::CENTER_CENTER, cx, FontId::proportional(12.0), t.faint);
            }
            // window buttons, right to left: close, maximize, minimize
            let bw = 46.0;
            let mut x = full.right();
            for kind in 0..3 {
                let r = egui::Rect::from_min_max(egui::pos2(x - bw, full.top()), egui::pos2(x, full.bottom()));
                x -= bw;
                let resp = ui.interact(r, egui::Id::new(("winbtn", kind)), Sense::click());
                let hov = resp.hovered();
                if hov {
                    p.rect_filled(r, 0.0, if kind == 0 { Color32::from_rgb(0xc4, 0x2b, 0x1c) } else { t.active });
                }
                let col = if hov && kind == 0 { Color32::WHITE } else { t.muted };
                let st = Stroke::new(1.0_f32, col);
                let c = r.center();
                match kind {
                    0 => {
                        p.line_segment([c + Vec2::new(-5.0, -5.0), c + Vec2::new(5.0, 5.0)], st);
                        p.line_segment([c + Vec2::new(-5.0, 5.0), c + Vec2::new(5.0, -5.0)], st);
                        if resp.clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    1 => {
                        if maximized {
                            p.rect_stroke(egui::Rect::from_center_size(c + Vec2::new(-1.0, 1.0), Vec2::splat(8.0)), 0.0, st, egui::StrokeKind::Middle);
                            p.line_segment([c + Vec2::new(-3.0, -5.0), c + Vec2::new(5.0, -5.0)], st);
                            p.line_segment([c + Vec2::new(5.0, -5.0), c + Vec2::new(5.0, 3.0)], st);
                        } else {
                            p.rect_stroke(egui::Rect::from_center_size(c, Vec2::splat(10.0)), 0.0, st, egui::StrokeKind::Middle);
                        }
                        if resp.clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        }
                    }
                    _ => {
                        p.line_segment([c + Vec2::new(-5.0, 0.0), c + Vec2::new(5.0, 0.0)], st);
                        if resp.clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                }
            }
        });
    }

    fn status_chips(&mut self, ui: &mut egui::Ui) {
        let chip = |ui: &mut egui::Ui, ok: bool, label: &str| {
            egui::Frame::new().fill(if ok { GREEN.gamma_multiply(0.12) } else { RED.gamma_multiply(0.15) }).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
                ui.label(RichText::new(format!("{} {label}", if ok { "●" } else { "○" })).small().color(if ok { GREEN } else { RED }));
            })
        };
        chip(ui, self.firewall_ok, "firewall");
        if !self.firewall_ok && ui.small_button("fix").clicked() {
            self.fix_firewall();
        }
        chip(ui, self.ffmpeg_ok, "screen share");
    }

    fn fix_firewall(&mut self) {
        match firewall::install() {
            Ok(()) => {
                self.firewall_ok = true;
                self.s.firewall_path = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            }
            Err(e) => self.error = Some(format!("Firewall: {e}")),
        }
    }

    // ---------------- settings page ----------------

    fn settings_page(&mut self, ctx: &egui::Context) {
        let mut restart_audio = false;
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && self.binding.is_none();
        if self.tab == Tab::Dev && !self.s.show_dev {
            self.tab = Tab::Appearance;
        }
        egui::SidePanel::left("settings-nav").exact_width(230.0).resizable(false).frame(egui::Frame::new().fill(th().panel).inner_margin(egui::Margin { left: 16, right: 10, top: 28, bottom: 10 })).show(ctx, |ui| {
            let mut item = |ui: &mut egui::Ui, tab: Tab, glyph: &str, label: &str| {
                let sel = self.tab == tab;
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
                if sel || resp.hovered() {
                    ui.painter().rect_filled(rect, 6.0, if sel { th().active } else { th().hover });
                }
                let col = if sel { th().strong } else { th().muted };
                ui.painter().text(rect.left_center() + Vec2::new(10.0, 0.0), egui::Align2::LEFT_CENTER, glyph, FontId::new(15.0, FontFamily::Name("icons".into())), col);
                ui.painter().text(rect.left_center() + Vec2::new(34.0, 0.0), egui::Align2::LEFT_CENTER, label, FontId::proportional(14.0), col);
                if resp.clicked() {
                    self.tab = tab;
                }
            };
            ui.label(semibold("USER SETTINGS", 11.0).color(th().faint));
            item(ui, Tab::Profile, ic::USER, "My Profile");
            item(ui, Tab::Voice, ic::MIC, "Voice & Audio");
            item(ui, Tab::Camera, ic::VIDEO, "Camera");
            item(ui, Tab::Keybinds, ic::KEYBOARD, "Keybinds");
            item(ui, Tab::Notifications, ic::BELL, "Notifications");
            item(ui, Tab::Chat, ic::SMILE, "Chat & Media");
            ui.add_space(12.0);
            ui.label(semibold("APP SETTINGS", 11.0).color(th().faint));
            item(ui, Tab::Screen, ic::MONITOR, "Screen Share");
            item(ui, Tab::Network, ic::GLOBE, "Connection & Startup");
            item(ui, Tab::Appearance, ic::PALETTE, "Appearance");
            if self.s.show_dev {
                item(ui, Tab::Dev, ic::CODE, "Developer");
            }
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(th().bg).inner_margin(egui::Margin { left: 36, right: 24, top: 28, bottom: 12 })).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let title = match self.tab {
                    Tab::Profile => "My Profile",
                    Tab::Voice => "Voice & Audio",
                    Tab::Screen => "Screen Share",
                    Tab::Appearance => "Appearance",
                    Tab::Notifications => "Notifications",
                    Tab::Keybinds => "Keybinds",
                    Tab::Camera => "Camera",
                    Tab::Network => "Connection & Startup",
                    Tab::Chat => "Chat & Media",
                    Tab::Dev => "Developer",
                };
                ui.label(semibold(title, 22.0).color(th().strong));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
                    ui.painter().circle_stroke(r.center(), 17.0, Stroke::new(1.5_f32, if resp.hovered() { th().text } else { th().faint }));
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::X, FontId::new(16.0, FontFamily::Name("icons".into())), th().text);
                    if resp.on_hover_text("Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.add_space(14.0);
            egui::ScrollArea::vertical().drag_to_scroll(false).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(720.0);
                match self.tab {
                    Tab::Profile => self.tab_profile(ui),
                    Tab::Voice => restart_audio = self.tab_voice(ui),
                    Tab::Screen => self.tab_screen(ui),
                    Tab::Appearance => self.tab_appearance(ui),
                    Tab::Notifications => self.tab_notifications(ui),
                    Tab::Keybinds => self.tab_keybinds(ui),
                    Tab::Camera => self.tab_camera(ui),
                    Tab::Network => self.tab_network(ui),
                    Tab::Chat => self.tab_chat(ui),
                    Tab::Dev => self.tab_dev(ui),
                }
                ui.add_space(30.0);
            });
        });
        if close {
            self.show_settings = false;
        }
        if restart_audio {
            let s = self.s.clone();
            if let Some(c) = &mut self.client {
                c.restart_audio(&s);
                c.set_state(self.muted, self.deafened);
            }
            self.push_live();
        }
    }

    fn tab_profile(&mut self, ui: &mut egui::Ui) {
        let my_id = self.client.as_ref().map(|c| c.my_id()).unwrap_or(1);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(340.0);
                section(ui, "DISPLAY NAME");
                ui.add(egui::TextEdit::singleline(&mut self.s.nickname).char_limit(32).desired_width(320.0).margin(Vec2::new(10.0, 8.0)));
                ui.add_space(12.0);
                section(ui, "CUSTOM STATUS");
                ui.add(egui::TextEdit::singleline(&mut self.s.status).char_limit(80).hint_text("What's up?").desired_width(320.0).margin(Vec2::new(10.0, 8.0)));
                ui.add_space(12.0);
                section(ui, "ABOUT ME");
                ui.add(egui::TextEdit::multiline(&mut self.s.about).char_limit(400).desired_rows(4).desired_width(320.0).margin(Vec2::new(10.0, 8.0)));
                ui.add_space(12.0);
                section(ui, "PICTURE & BANNER");
                // two tiles: a preview, a primary "Change" button and a quiet "Remove" link
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for banner in [false, true] {
                        egui::Frame::new().fill(th().panel.to_opaque()).stroke(Stroke::new(1.0_f32, th().border.to_opaque())).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                            ui.set_width(140.0);
                            ui.vertical_centered(|ui| {
                                let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 56.0), Sense::hover());
                                if banner {
                                    let br = r.shrink2(Vec2::new(0.0, 6.0));
                                    ui.painter().rect_filled(br, 6.0, user_color(my_id, self.s.color).gamma_multiply(0.7));
                                    if let Some(t) = self.s.banner.as_deref().and_then(|b| session_ui::banner_texture(ui.ctx(), b)) {
                                        session_ui::paint_cover(ui.painter(), br, &t, egui::CornerRadius::same(6));
                                    }
                                } else {
                                    session_ui::register_avatar(ui.ctx(), my_id, &self.s.nickname, self.s.avatar.as_deref());
                                    session_ui::draw_avatar(ui.painter(), r.center(), 56.0, my_id, self.s.color, &self.s.nickname, false, None, th().panel);
                                }
                                ui.add_space(6.0);
                                let label = if banner { "Change Banner" } else { "Change Picture" };
                                if ui.add(egui::Button::new(semibold(label, 13.5).color(Color32::WHITE)).fill(th().accent).corner_radius(4.0).min_size(Vec2::new(120.0, 30.0))).clicked() {
                                    self.cropper = dialogs::Cropper::open(ui.ctx(), if banner { dialogs::CropFor::Banner } else { dialogs::CropFor::Avatar });
                                }
                                let has = if banner { self.s.banner.is_some() } else { self.s.avatar.is_some() };
                                if has {
                                    let rm = ui.add(egui::Label::new(RichText::new("Remove").size(13.0).color(th().muted)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if rm.hovered() {
                                        ui.painter().line_segment([rm.rect.left_bottom(), rm.rect.right_bottom()], Stroke::new(1.0_f32, th().muted));
                                    }
                                    if rm.clicked() {
                                        if banner {
                                            self.s.banner = None;
                                        } else {
                                            self.s.avatar = None;
                                        }
                                    }
                                } else {
                                    ui.label(RichText::new(" ").size(13.0));
                                }
                            });
                        });
                    }
                });
                ui.add_space(12.0);
                section(ui, "PROFILE COLOR");
                ui.horizontal_wrapped(|ui| {
                    let mut swatch = |ui: &mut egui::Ui, c: u32| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        let col = if c == 0 { user_color(my_id, 0) } else { rgb(c) };
                        ui.painter().circle_filled(r.center(), 13.0, col);
                        if self.s.color == c {
                            ui.painter().circle_stroke(r.center(), 15.0, Stroke::new(2.0_f32, Color32::WHITE));
                        }
                        if c == 0 {
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "A", FontId::proportional(12.0), Color32::WHITE);
                        }
                        if resp.on_hover_text(if c == 0 { "Automatic" } else { "Pick" }).clicked() {
                            self.s.color = c;
                        }
                    };
                    swatch(ui, 0);
                    for c in PALETTE {
                        swatch(ui, c);
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new("Changes apply instantly for everyone in the session.").small().color(th().faint));
            });
            ui.add_space(24.0);
            let info = crate::proto::UserInfo {
                id: my_id,
                name: self.s.nickname.clone(),
                muted: false,
                deafened: false,
                stream: None,
                voice: None,
                host: self.server.is_some(),
                color: self.s.color,
                status: self.s.status.clone(),
                about: self.s.about.clone(),
                joined: 0,
                role: 0,
                presence: self.s.presence,
                avatar: self.s.avatar.clone(),
                banner: self.s.banner.clone(),
                ..Default::default()
            };
            session_ui::register_avatar(ui.ctx(), my_id, &info.name, info.avatar.as_deref());
            ui.vertical(|ui| {
                section(ui, "PREVIEW");
                session_ui::profile_card_body(ui, &info);
            });
        });
    }

    fn tab_voice(&mut self, ui: &mut egui::Ui) -> bool {
        let mut restart = false;
        let shared = self.client.as_ref().and_then(|c| c.audio.as_ref()).map(|a| a.shared.clone());
        let show_dev = self.s.show_dev;
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "INPUT DEVICE");
            restart |= dev_combo(ui, "in", &mut s.input_device, &self.in_devs);
            ui.add_space(6.0);
            section(ui, "OUTPUT DEVICE");
            restart |= dev_combo(ui, "out", &mut s.output_device, &self.out_devs);
            ui.add_space(8.0);
            ui.columns(2, |cols| {
                section(&mut cols[0], "INPUT VOLUME");
                cols[0].add(egui::Slider::new(&mut s.input_volume, 0.0..=2.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                section(&mut cols[0], "MIC BOOST (GAIN)");
                cols[0].add(egui::Slider::new(&mut s.input_gain_db, 0.0..=30.0).custom_formatter(|v, _| format!("+{v:.0} dB")));
                section(&mut cols[1], "OUTPUT VOLUME");
                cols[1].add(egui::Slider::new(&mut s.output_volume, 0.0..=3.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
            });
            if ui.small_button("Refresh device list").clicked() {
                self.in_devs = audio::list_devices(true);
                self.out_devs = audio::list_devices(false);
            }
        });
        card(ui, |ui| {
            section(ui, "INPUT MODE");
            ui.horizontal(|ui| {
                for (m, label) in [("vad", "Voice Activity"), ("ptt", "Push to Talk"), ("always", "Always On")] {
                    if segment(ui, label, s.input_mode == m).clicked() {
                        s.input_mode = m.into();
                    }
                }
            });
            ui.add_space(8.0);
            let db = shared.as_ref().map(|a| a.mic_db()).unwrap_or(-100.0);
            section(ui, if s.input_mode == "vad" { "INPUT SENSITIVITY — drag the white marker; the bar turns green when you'd transmit" } else { "MIC LEVEL" });
            let w = ui.available_width().min(560.0);
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::click_and_drag());
            let frac = |d: f32| ((d + 80.0) / 80.0).clamp(0.0, 1.0);
            let p = ui.painter();
            p.rect_filled(rect, 4.0, th().active);
            let mut lvl = rect;
            lvl.set_width(rect.width() * frac(db));
            let open = db > s.vad_threshold_db || s.input_mode != "vad";
            p.rect_filled(lvl, 4.0, if open { GREEN } else { YELLOW.gamma_multiply(0.7) });
            if s.input_mode == "vad" {
                let tx = rect.left() + rect.width() * frac(s.vad_threshold_db);
                p.rect_filled(egui::Rect::from_center_size(egui::pos2(tx, rect.center().y), Vec2::new(4.0, 24.0)), 2.0, Color32::WHITE);
                if let Some(pos) = resp.interact_pointer_pos() {
                    s.vad_threshold_db = ((pos.x - rect.left()) / rect.width() * 80.0 - 80.0).clamp(-80.0, 0.0);
                }
                ui.label(RichText::new(format!("threshold {:.0} dB · your level {:.0} dB", s.vad_threshold_db, db)).small().color(th().faint));
            }
            if s.input_mode == "ptt" {
                ui.add_space(4.0);
                ui.label(RichText::new(format!("Push-to-talk key: {}  (change it in Keybinds)", vk_name(s.ptt_key))).color(th().muted));
            }
            if shared.is_none() {
                ui.label(RichText::new("Join or host a session to see your live mic level.").small().color(th().faint));
            }
        });
        card(ui, |ui| {
            section(ui, "VOICE PROCESSING");
            toggle_row(ui, &mut s.noise_suppression, "Noise suppression", "Removes fans, keyboard clicks and background hum");
            toggle_row(ui, &mut s.agc, "Automatic gain", "Evens out how loud you sound");
            if s.agc {
                if let Some(sh) = &shared {
                    ui.label(RichText::new(format!("current boost {:+.1} dB", f32::from_bits(sh.agc_gain_db.load(Ordering::Relaxed)))).small().color(th().faint));
                }
            }
            ui.add_space(6.0);
            section(ui, "VOICE QUALITY");
            ui.horizontal(|ui| {
                for (label, kbps) in [("48 kbps", 48_000u32), ("64 kbps", 64_000), ("96 kbps", 96_000), ("128 kbps", 128_000), ("256 kbps", 256_000)] {
                    if segment(ui, label, s.opus_bitrate == kbps).clicked() {
                        s.opus_bitrate = kbps;
                        restart = true;
                    }
                }
            });
            ui.label(RichText::new("Opus, 48 kHz. 64 kbps already sounds great; 128/256 are for music or perfectionists — they use more of Radmin's bandwidth.").small().color(th().faint));
        });
        if show_dev {
            card(ui, |ui| {
                egui::CollapsingHeader::new(semibold("Advanced — codec, gate & jitter", 13.0)).default_open(false).show(ui, |ui| {
                    ui.add(egui::Slider::new(&mut s.opus_bitrate, 16_000..=510_000).step_by(8000.0).text("Opus bitrate").custom_formatter(|v, _| format!("{} kbps", v as u32 / 1000)));
                    ui.horizontal(|ui| {
                        ui.label("Frame size");
                        ui.radio_value(&mut s.opus_frame_ms, 10, "10 ms");
                        ui.radio_value(&mut s.opus_frame_ms, 20, "20 ms");
                    });
                    ui.checkbox(&mut s.opus_fec, "In-band forward error correction");
                    ui.add(egui::Slider::new(&mut s.opus_loss_perc, 0..=30).text("expected packet loss").suffix(" %"));
                    ui.add(egui::Slider::new(&mut s.jitter_target_ms, 10..=200).text("jitter buffer").suffix(" ms"));
                    ui.add(egui::Slider::new(&mut s.jitter_max_ms, 40..=500).text("max buffer").suffix(" ms"));
                    ui.add(egui::Slider::new(&mut s.vad_hold_ms, 0..=2000).text("voice gate release").suffix(" ms"));
                    ui.add(egui::Slider::new(&mut s.ptt_release_ms, 0..=1000).text("push-to-talk release").suffix(" ms"));
                    ui.add(egui::Slider::new(&mut s.agc_target_db, -32.0..=-10.0).text("auto gain target").suffix(" dBFS"));
                });
                if ui.add(egui::Button::new("Restart audio engine").fill(th().active)).clicked() {
                    restart = true;
                }
                if let Some(sh) = &shared {
                    for l in sh.log.lock().iter().rev().take(3) {
                        ui.label(RichText::new(l).small().monospace().color(th().faint));
                    }
                }
            });
        }
        restart
    }

    fn tab_screen(&mut self, ui: &mut egui::Ui) {
        let radmin = self.over_radmin();
        let measured = self.client.as_ref().and_then(|c| c.session.lock().speed_kbps);
        let show_dev = self.s.show_dev;
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "QUALITY");
            ui.horizontal_wrapped(|ui| {
                let mut preset = |ui: &mut egui::Ui, label: &str, tip: &str, h: u32, fps: u32, kbps: u32| {
                    let on = s.out_height == h && s.fps == fps && s.bitrate_kbps == kbps;
                    if ui.add(egui::Button::new(label).fill(if on { th().accent } else { th().active }).min_size(Vec2::new(0.0, 34.0))).on_hover_text(tip).clicked() {
                        (s.out_height, s.fps, s.bitrate_kbps) = (h, fps, kbps);
                    }
                };
                preset(ui, "Radmin · 1080p 45", "Safe on Radmin's relay (~2.5 Mbps). Sharp text, smooth enough for most games.", 1080, 45, 2_500);
                preset(ui, "Radmin · 1080p 60", "Smoothest that still fits Radmin. Slightly softer in fast motion.", 1080, 60, 2_800);
                preset(ui, "Fast link · 1080p 60", "When the speed test shows ≥ 10 Mbps (direct Radmin / LAN).", 1080, 60, 8_000);
                preset(ui, "LAN · 1440p 60", "Same house / wired LAN only.", 1440, 60, 25_000);
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Bitrate");
                ui.add(egui::Slider::new(&mut s.bitrate_kbps, 1_000..=50_000).logarithmic(true).custom_formatter(|v, _| format!("{:.1} Mbps", v / 1000.0)));
            });
            ui.horizontal(|ui| {
                ui.label("Resolution");
                for h in [720u32, 900, 1080, 1440] {
                    ui.selectable_value(&mut s.out_height, h, format!("{h}p"));
                }
                ui.selectable_value(&mut s.out_height, 0, "Native");
            });
            ui.horizontal(|ui| {
                ui.label("Frame rate");
                for f in [30u32, 45, 60, 120] {
                    ui.selectable_value(&mut s.fps, f, format!("{f} fps"));
                }
            });
            let budget = measured.map(|m| m * 7 / 10).unwrap_or(if radmin { RADMIN_SAFE_KBPS } else { u32::MAX });
            let total = s.bitrate_kbps + if s.share_audio { s.stream_audio_kbps } else { 0 } + s.opus_bitrate / 1000;
            if total > budget {
                let why = match measured {
                    Some(m) => format!("Your speed test measured {:.1} Mbps to the host — {:.1} Mbps of stream will stutter. Try ≤ {:.1} Mbps.", m as f32 / 1000.0, total as f32 / 1000.0, budget as f32 / 1000.0),
                    None => format!("{:.1} Mbps is too much for Radmin — it usually caps around 2.5–3 Mbps when relaying. Viewers will stutter or freeze. Run a speed test (Connection tab) or pick a Radmin preset.", total as f32 / 1000.0),
                };
                ui.add_space(6.0);
                warn(ui, &why);
            }
            if s.out_height >= 1440 && s.bitrate_kbps < 6_000 {
                warn(ui, "1440p needs more bitrate than this to look good — 1080p will look sharper at this bitrate.");
            }
            if s.fps >= 60 && s.bitrate_kbps < 2_000 {
                warn(ui, "Very low bitrate for 60 fps — try 45 or 30 fps for a cleaner picture.");
            }
        });
        card(ui, |ui| {
            egui::Grid::new("screen").num_columns(2).spacing([20.0, 12.0]).show(ui, |ui| {
                ui.label("Encoder");
                egui::ComboBox::from_id_salt("enc").width(340.0).selected_text(video::ENCODERS.iter().find(|e| e.id == s.encoder).map(|e| e.label).unwrap_or(&s.encoder)).show_ui(ui, |ui| {
                    for e in video::ENCODERS {
                        ui.selectable_value(&mut s.encoder, e.id.to_string(), e.label);
                    }
                });
                ui.end_row();
                ui.label("Screen");
                ui.horizontal_wrapped(|ui| {
                    let mons = video::list_monitors();
                    if mons.is_empty() {
                        ui.add(egui::DragValue::new(&mut s.monitor).range(0..=8).prefix("#"));
                    }
                    for (i, label) in mons {
                        ui.selectable_value(&mut s.monitor, i, label);
                    }
                });
                ui.end_row();
            });
            ui.add_space(6.0);
            toggle_row(ui, &mut s.draw_mouse, "Show cursor", "Viewers see your mouse pointer");
            toggle_row(ui, &mut s.auto_watch_streams, "Auto-watch screen shares", "Start watching as soon as someone in your voice channel goes live");
            toggle_row(ui, &mut s.auto_watch_cams, "Auto-watch webcams", "Start watching cameras in your voice channel automatically");
            toggle_row(ui, &mut s.share_audio, "Share PC sound", "What your PC plays; diskurt's own voice chat is left out");
            if s.share_audio {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Sound quality").color(th().muted));
                    for k in [96u32, 128, 256] {
                        if segment(ui, &format!("{k} kbps"), s.stream_audio_kbps == k).clicked() {
                            s.stream_audio_kbps = k;
                        }
                    }
                });
                if !s.stream_audio_exclude.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Left out of stream sound (they replayed your voice):").size(12.5).color(th().muted));
                    let mut remove = None;
                    ui.horizontal_wrapped(|ui| {
                        for (i, x) in s.stream_audio_exclude.iter().enumerate() {
                            if ui.button(RichText::new(format!("{x}  {}", ic::X)).family(FontFamily::Name("icons".into()))).on_hover_text("Put it back").clicked() {
                                remove = Some(i);
                            }
                        }
                    });
                    if let Some(i) = remove {
                        s.stream_audio_exclude.remove(i);
                    }
                }
            }
            ui.label(RichText::new("HEVC gives the best picture per Mbps — ideal for Radmin. Changes apply next time you go live.").small().color(th().faint));
        });
        if show_dev {
            card(ui, |ui| {
                egui::CollapsingHeader::new(semibold("Advanced encoder options", 13.0)).default_open(false).show(ui, |ui| {
                    egui::Grid::new("screen-adv").num_columns(2).spacing([20.0, 10.0]).show(ui, |ui| {
                        ui.label("Capture");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.capture, "ddagrab".into(), "Desktop Duplication (GPU)");
                            ui.radio_value(&mut s.capture, "gdigrab".into(), "GDI (compat)");
                        });
                        ui.end_row();
                        ui.label("Rate control");
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut s.rate_control, "cbr".into(), "CBR");
                            ui.radio_value(&mut s.rate_control, "vbr".into(), "VBR");
                            ui.radio_value(&mut s.rate_control, "cq".into(), "Constant quality");
                        });
                        ui.end_row();
                        if s.rate_control == "cq" {
                            ui.label("CQ");
                            ui.add(egui::Slider::new(&mut s.cq, 10..=40));
                            ui.end_row();
                        }
                        ui.label("Preset");
                        ui.horizontal(|ui| {
                            for p in ["p1", "p2", "p3", "p4", "p5", "p6", "p7"] {
                                ui.selectable_value(&mut s.preset, p.into(), p);
                            }
                        });
                        ui.end_row();
                        ui.label("Keyframe interval");
                        ui.add(egui::Slider::new(&mut s.gop_seconds, 0.25..=10.0).suffix(" s"));
                        ui.end_row();
                        ui.label("Any fps");
                        ui.add(egui::DragValue::new(&mut s.fps).range(1..=240).suffix(" fps"));
                        ui.end_row();
                        ui.label("Stream audio");
                        ui.add(egui::Slider::new(&mut s.stream_audio_kbps, 64..=320).suffix(" kbps"));
                        ui.end_row();
                        ui.label("Old Windows");
                        ui.checkbox(&mut s.full_loopback, "If diskurt can't be left out, share all PC sound anyway (viewers hear the voice chat twice)");
                        ui.end_row();
                    });
                });
            });
        }
    }

    fn tab_appearance(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        // mini window preview used by both solid and gradient tiles
        let tile = |ui: &mut egui::Ui, name: &str, t: &Theme, grad: Option<(&[u32], f32)>, accent: Color32, sel: bool| -> egui::Response {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(116.0, 82.0), Sense::click());
            let p = ui.painter();
            match grad {
                Some((stops, angle)) => {
                    let cols: Vec<Color32> = stops.iter().map(|c| rgb(*c)).collect();
                    p.add(gradient_mesh(r, &cols, angle));
                }
                None => {
                    p.rect_filled(r, 8.0, t.bg);
                }
            }
            let a = if grad.is_some() { 0.72 } else { 1.0 };
            p.rect_filled(egui::Rect::from_min_size(r.min, Vec2::new(14.0, r.height() - 24.0)), egui::CornerRadius { nw: 8, ..Default::default() }, t.dock.gamma_multiply(a));
            p.rect_filled(egui::Rect::from_min_size(r.min + Vec2::new(14.0, 0.0), Vec2::new(26.0, r.height() - 24.0)), 0.0, t.panel.gamma_multiply(a));
            p.rect_filled(egui::Rect::from_min_size(r.min + Vec2::new(48.0, 12.0), Vec2::new(56.0, 6.0)), 3.0, t.muted);
            p.rect_filled(egui::Rect::from_min_size(r.min + Vec2::new(48.0, 24.0), Vec2::new(40.0, 6.0)), 3.0, t.faint);
            p.rect_filled(egui::Rect::from_min_size(r.min + Vec2::new(48.0, 38.0), Vec2::new(28.0, 10.0)), 5.0, accent);
            let label = egui::Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 24.0), r.max);
            p.rect_filled(label, egui::CornerRadius { sw: 8, se: 8, ..Default::default() }, t.card);
            p.text(label.center(), egui::Align2::CENTER_CENTER, name, semibold_font(12.0), t.text);
            let stroke = if sel { Stroke::new(2.0_f32, th().accent) } else if resp.hovered() { Stroke::new(1.0_f32, th().muted) } else { Stroke::new(1.0_f32, th().border) };
            p.rect_stroke(r, 8.0, stroke, egui::StrokeKind::Outside);
            resp
        };
        card(ui, |ui| {
            section(ui, "THEME");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                for (id, name, t) in THEMES {
                    let sel = s.theme == *id && s.bg_mode == "solid";
                    if tile(ui, name, t, None, if s.accent != 0 { rgb(s.accent) } else { t.accent }, sel).clicked() {
                        s.theme = id.to_string();
                        s.bg_mode = "solid".into();
                    }
                }
                for k in s.custom_themes.clone() {
                    let t = theme_of(&k);
                    let sel = s.theme == k.id && s.bg_mode == "solid";
                    if tile(ui, &k.name, &t, None, t.accent, sel).on_hover_text("Your theme").clicked() {
                        s.theme = k.id.clone();
                        s.bg_mode = "solid".into();
                    }
                }
            });
            ui.add_space(12.0);
            section(ui, "GRADIENT THEMES");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
                for (_, name, stops, angle, base, accent) in GRADIENTS {
                    let t = THEMES.iter().find(|x| x.0 == *base).map(|x| x.2).unwrap_or(THEMES[0].2);
                    let sel = s.bg_mode == "gradient" && s.bg_colors.as_slice() == *stops;
                    if tile(ui, name, &t, Some((stops, *angle)), rgb(*accent), sel).clicked() {
                        s.theme = base.to_string();
                        s.accent = *accent;
                        s.bg_mode = "gradient".into();
                        s.bg_colors = stops.to_vec();
                        s.bg_angle = *angle;
                        s.bg_dim = 0.0;
                    }
                }
            });
            ui.add_space(12.0);
            section(ui, "ACCENT COLOR");
            let theme_accent = base_theme(s).accent;
            ui.horizontal_wrapped(|ui| {
                let mut sw = |ui: &mut egui::Ui, c: u32| {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    let col = if c == 0 { theme_accent } else { rgb(c) };
                    ui.painter().circle_filled(r.center(), 11.0, col);
                    if s.accent == c {
                        ui.painter().circle_stroke(r.center(), 13.5, Stroke::new(2.0_f32, th().strong));
                    }
                    if resp.on_hover_text(if c == 0 { "Theme default" } else { "" }).clicked() {
                        s.accent = c;
                    }
                };
                sw(ui, 0);
                for c in PALETTE {
                    sw(ui, c);
                }
                let mut rgb3 = { let c = if s.accent == 0 { theme_accent } else { rgb(s.accent) }; [c.r(), c.g(), c.b()] };
                if egui::color_picker::color_edit_button_srgb(ui, &mut rgb3).on_hover_text("Any colour").changed() {
                    s.accent = (rgb3[0] as u32) << 16 | (rgb3[1] as u32) << 8 | rgb3[2] as u32;
                }
            });
        });
        card(ui, |ui| {
            section(ui, "BACKGROUND");
            ui.horizontal(|ui| {
                for (m, label) in [("solid", "Theme colour"), ("gradient", "Gradient"), ("image", "Picture")] {
                    if segment(ui, label, s.bg_mode == m).clicked() {
                        s.bg_mode = m.into();
                    }
                }
            });
            ui.add_space(8.0);
            match s.bg_mode.as_str() {
                "gradient" => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Colours").color(th().muted));
                        let mut remove = None;
                        let n = s.bg_colors.len();
                        for (i, c) in s.bg_colors.iter_mut().enumerate() {
                            let mut v = [(*c >> 16) as u8, (*c >> 8) as u8, *c as u8];
                            let r = egui::color_picker::color_edit_button_srgb(ui, &mut v);
                            if r.changed() {
                                *c = (v[0] as u32) << 16 | (v[1] as u32) << 8 | v[2] as u32;
                            }
                            if n > 2 {
                                r.context_menu(|ui| {
                                    if menu_item(ui, ic::TRASH, "Remove colour", RED) {
                                        remove = Some(i);
                                        ui.close_menu();
                                    }
                                });
                            }
                        }
                        if let Some(i) = remove {
                            s.bg_colors.remove(i);
                        }
                        if s.bg_colors.len() < 3 && ui.button(icon(ic::PLUS, 13.0)).on_hover_text("Add a colour").clicked() {
                            let last = *s.bg_colors.last().unwrap_or(&0x202225);
                            s.bg_colors.push(last);
                        }
                        while s.bg_colors.len() < 2 {
                            s.bg_colors.push(0x202225);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Angle").color(th().muted));
                        ui.add(egui::Slider::new(&mut s.bg_angle, 0.0..=360.0).suffix("°"));
                    });
                }
                "image" => {
                    ui.horizontal(|ui| {
                        if ui.button("Choose picture…").clicked() {
                            if let Some(src) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "webp", "bmp", "gif"]).pick_file() {
                                // keep our own copy so the background survives the original being moved
                                let ext = src.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| "png".into());
                                let dst = crate::settings::sub_dir("backgrounds").join(format!("background.{ext}"));
                                if std::fs::copy(&src, &dst).is_ok() {
                                    s.bg_image = dst.to_string_lossy().to_string();
                                    self.bg_tex = None;
                                }
                            }
                        }
                        let name = std::path::Path::new(&s.bg_image).file_name().map(|n| n.to_string_lossy().to_string());
                        ui.label(RichText::new(name.unwrap_or_else(|| "No picture yet".into())).color(th().faint));
                    });
                }
                _ => {
                    ui.label(RichText::new("Pick Gradient or Picture to put something behind the app. Panels turn see-through so it shows.").small().color(th().faint));
                }
            }
            if s.bg_mode != "solid" {
                ui.add_space(4.0);
                egui::Grid::new("bg-sliders").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    ui.label(RichText::new("Darken").color(th().muted));
                    ui.add(egui::Slider::new(&mut s.bg_dim, 0.0..=0.9).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                    ui.end_row();
                    ui.label(RichText::new("Panel opacity").color(th().muted));
                    ui.add(egui::Slider::new(&mut s.panel_alpha, 0.2..=1.0).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
                    ui.end_row();
                });
            }
        });
        card(ui, |ui| {
            section(ui, "CUSTOM COLOURS");
            let editing = s.custom_themes.iter().position(|k| k.id == s.theme);
            match editing {
                None => {
                    ui.label(RichText::new("Start from the theme you have now and change any colour. Your themes show up next to the presets.").small().color(th().faint));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(semibold("Customize this theme", 14.0).color(Color32::WHITE)).fill(th().accent)).clicked() {
                            let base = base_theme(s);
                            let n = s.custom_themes.len() + 1;
                            let id = format!("custom-{:08x}", rand::random::<u32>());
                            let mut k = tokens_of(&id, &format!("My theme {n}"), &base);
                            if s.accent != 0 {
                                k.accent = s.accent;
                            }
                            s.custom_themes.push(k);
                            s.theme = id;
                            s.accent = 0;
                        }
                        let pid = ui.make_persistent_id("theme-import");
                        let mut code: String = ui.data(|d| d.get_temp(pid)).unwrap_or_default();
                        let r = ui.add(egui::TextEdit::singleline(&mut code).hint_text("Paste a diskurt-theme: code").desired_width(260.0));
                        if r.changed() {
                            ui.data_mut(|d| d.insert_temp(pid, code.clone()));
                        }
                        if ui.add_enabled(!code.trim().is_empty(), egui::Button::new("Import")).clicked() {
                            if let Some(mut k) = import_theme(&code) {
                                k.id = format!("custom-{:08x}", rand::random::<u32>());
                                if k.name.trim().is_empty() {
                                    k.name = "Imported".into();
                                }
                                s.theme = k.id.clone();
                                s.custom_themes.push(k);
                                ui.data_mut(|d| d.remove::<String>(pid));
                            }
                        }
                    });
                }
                Some(i) => {
                    let mut delete = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Name").color(th().muted));
                        ui.add(egui::TextEdit::singleline(&mut s.custom_themes[i].name).char_limit(24).desired_width(200.0));
                        ui.checkbox(&mut s.custom_themes[i].dark, "Dark");
                        if ui.button(RichText::new(format!("{}  Copy share code", ic::COPY)).family(FontFamily::Name("icons".into()))).clicked() {
                            ui.ctx().copy_text(export_theme(&s.custom_themes[i]));
                        }
                        if ui.button(RichText::new("Delete").color(RED)).clicked() {
                            delete = true;
                        }
                    });
                    ui.add_space(6.0);
                    egui::Grid::new("tokens").num_columns(4).spacing([14.0, 8.0]).show(ui, |ui| {
                        for (n, (label, get, set)) in token_fields().into_iter().enumerate() {
                            let k = &mut s.custom_themes[i];
                            let c = get(k);
                            let mut v = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
                            if egui::color_picker::color_edit_button_srgb(ui, &mut v).changed() {
                                set(k, (v[0] as u32) << 16 | (v[1] as u32) << 8 | v[2] as u32);
                            }
                            ui.label(RichText::new(label).color(th().text));
                            if n % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });
                    if delete {
                        s.custom_themes.remove(i);
                        s.theme = "discord".into();
                    }
                }
            }
        });
        card(ui, |ui| {
            section(ui, "ZOOM  ·  also Ctrl + / Ctrl − / Ctrl 0");
            ui.horizontal(|ui| {
                for z in [0.8f32, 0.9, 1.0, 1.1, 1.25, 1.5] {
                    if segment(ui, &format!("{:.0}%", z * 100.0), (s.ui_scale - z).abs() < 0.01).clicked() {
                        s.ui_scale = z;
                    }
                }
            });
            ui.add_space(8.0);
            section(ui, "ACCESSIBILITY");
            ui.add(egui::Slider::new(&mut s.text_scale, 0.85..=1.4).text("text size").custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
            toggle_row(ui, &mut s.high_contrast, "High contrast", "Brighter text and borders");
            toggle_row(ui, &mut s.reduce_motion, "Reduce motion", "No animations");
        });
        card(ui, |ui| {
            section(ui, "CHAT");
            toggle_row(ui, &mut s.compact, "Compact mode", "Small avatars, denser chat");
            toggle_row(ui, &mut s.relative_time, "Relative timestamps", "\"5 minutes ago\" instead of the time");
            toggle_row(ui, &mut s.clock24, "24-hour clock", "");
            toggle_row(ui, &mut s.show_members, "Show member list", "");
            toggle_row(ui, &mut s.show_stats, "Stream stats", "fps and bitrate on streams you watch");
        });
        card(ui, |ui| {
            section(ui, "WINDOW & ADVANCED");
            toggle_row(ui, &mut s.custom_titlebar, "Seamless title bar", "Restart to apply");
            ui.horizontal(|ui| {
                ui.label(RichText::new("Graphics").size(15.0).color(th().strong));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (v, label) in [("directx", "DirectX"), ("opengl", "OpenGL"), ("auto", "Auto")] {
                        if segment(ui, label, s.renderer == v).on_hover_text("If diskurt's window stays blank, try the other one. Restart to apply.").clicked() {
                            s.renderer = v.into();
                        }
                    }
                });
            });
            toggle_row(ui, &mut s.show_dev, "Developer settings", "Encoder tuning, ffmpeg, logs");
        });
    }
    fn tab_notifications(&mut self, ui: &mut egui::Ui) {
        let shared = self.client.as_ref().and_then(|c| c.audio.as_ref()).map(|a| a.shared.clone());
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "STATUS");
            ui.horizontal(|ui| {
                for (p, label) in [(0u8, "● Online"), (1, "● Idle"), (2, "● Do Not Disturb")] {
                    let col = session_ui::presence_color(p);
                    if ui.add(egui::Button::new(RichText::new(label).color(if s.presence == p { Color32::WHITE } else { col })).fill(if s.presence == p { col.gamma_multiply(0.8) } else { th().active })).clicked() {
                        s.presence = p;
                    }
                }
            });
            ui.label(RichText::new("Do Not Disturb silences all notification pop-ups and sounds.").small().color(th().faint));
            ui.add_space(8.0);
            section(ui, "POP-UP NOTIFICATIONS");
            ui.horizontal(|ui| {
                for (m, label) in [("all", "All messages"), ("mentions", "Only @mentions"), ("none", "Nothing")] {
                    if segment(ui, label, s.notify_mode == m).clicked() {
                        s.notify_mode = m.into();
                    }
                }
            });
            toggle_row(ui, &mut s.flash_taskbar, "Flash the taskbar", "When a message arrives while diskurt is in the background");
        });
        card(ui, |ui| {
            section(ui, "SOUNDS");
            ui.add(egui::Slider::new(&mut s.sfx_volume, 0.0..=1.0).text("sound volume").custom_formatter(|v, _| format!("{:.0}%", v * 100.0)));
            ui.add_space(6.0);
            let row = |ui: &mut egui::Ui, v: &mut bool, label: &str, sfx: audio::Sfx| {
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    ui.label(RichText::new(label).size(15.0).color(th().strong));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        toggle(ui, v);
                        if let Some(sh) = &shared {
                            if ui.add(egui::Button::new(RichText::new(format!("{}  Test", ic::PLAY)).family(FontFamily::Name("icons".into())).size(12.5)).fill(th().active)).clicked() {
                                sh.play(sfx);
                            }
                        }
                    });
                });
            };
            row(ui, &mut s.sfx_voice, "Someone joins / leaves your voice channel, or goes live", audio::Sfx::Join);
            row(ui, &mut s.sfx_mention, "You get @mentioned", audio::Sfx::Mention);
            row(ui, &mut s.sfx_message, "New message in a channel you're not looking at", audio::Sfx::Message);
            row(ui, &mut s.sfx_mute, "Mute / unmute / deafen", audio::Sfx::Mute);
            if shared.is_none() {
                ui.label(RichText::new("Join a session to test sounds.").small().color(th().faint));
            }
        });
    }

    fn tab_chat(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "LINKS & MEDIA");
            toggle_row(ui, &mut s.link_previews, "Link previews", "Pictures, videos and page cards under links");
            ui.label(RichText::new("Previews are fetched by your own PC when a link appears.").small().color(th().faint));
            ui.add_space(6.0);
            toggle_row(ui, &mut s.pause_own_preview, "Pause my own stream preview in the background", "Saves GPU and CPU; viewers still see your stream");
        });
        card(ui, |ui| {
            section(ui, "GIF SEARCH (KLIPY)");
            ui.label(RichText::new("Online GIF search uses KLIPY. Get a free API key at klipy.com → Developers, then paste it here. Your own GIF library works without it.").color(th().muted));
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut s.klipy_key).password(true).hint_text("KLIPY API key").desired_width(360.0));
                if ui.button("Get a key").clicked() {
                    crate::net::open_url("https://klipy.com/developers");
                }
            });
        });
        card(ui, |ui| {
            section(ui, "STORAGE");
            ui.horizontal(|ui| {
                if ui.button("Open data folder").on_hover_text("Settings, contacts, DMs and your hosted server").clicked() {
                    let _ = std::process::Command::new("explorer").arg(crate::settings::data_dir()).spawn();
                }
                if ui.button("Open GIF library").clicked() {
                    let _ = std::process::Command::new("explorer").arg(crate::settings::sub_dir("gifs")).spawn();
                }
            });
        });
    }

    fn bind_slot(&mut self, b: Binding) -> &mut u32 {
        match b {
            Binding::Ptt => &mut self.s.ptt_key,
            Binding::Mute => &mut self.s.mute_key,
            Binding::Deafen => &mut self.s.deafen_key,
            Binding::Stream => &mut self.s.stream_key,
            Binding::Camera => &mut self.s.camera_key,
            Binding::Disconnect => &mut self.s.disconnect_key,
            Binding::Pip => &mut self.s.pip_key,
        }
    }

    /// Global hotkeys beyond the audio ones (those run on the audio thread).
    fn hotkeys(&mut self, ctx: &egui::Context) {
        crate::hotkeys::configure(ctx, [self.s.stream_key, self.s.camera_key, self.s.disconnect_key, self.s.pip_key], self.binding.is_some());
        for hk in crate::hotkeys::take() {
            let i = match hk {
                crate::hotkeys::Hotkey::Stream => 0usize,
                crate::hotkeys::Hotkey::Camera => 1,
                crate::hotkeys::Hotkey::Disconnect => 2,
                crate::hotkeys::Hotkey::Pip => 3,
            };
            let s = self.s.clone();
            let Some(c) = self.client.as_mut() else { continue };
            match i {
                0 => {
                    if c.streamer.is_some() {
                        c.stop_stream();
                    } else if c.session.lock().me().and_then(|u| u.voice).is_some() {
                        if let Err(e) = c.start_stream(&s) {
                            self.toast("Screen share failed", &e.to_string(), RED);
                        }
                    }
                }
                1 => {
                    if c.cam_streamer.is_some() {
                        c.stop_camera();
                    } else if s.camera_disabled {
                        self.toast("Camera is disabled", "Enable it in Settings → Screen Share.", YELLOW);
                    } else if let Err(e) = c.start_camera(&s) {
                        self.toast("Camera", &e.to_string(), RED);
                    }
                }
                2 => {
                    c.stop_stream();
                    c.stop_camera();
                    c.join_voice(None);
                }
                _ => {
                    let me = c.my_id();
                    let watched: Vec<u16> = self.textures.keys().copied().filter(|k| *k & !crate::proto::CAM_BIT != me && c.is_watching(*k)).collect();
                    if let Some(id) = watched.into_iter().find(|k| !self.popped.contains(k)) {
                        self.popped.insert(id);
                    }
                }
            }
        }
    }

    fn tab_keybinds(&mut self, ui: &mut egui::Ui) {
        card(ui, |ui| {
            ui.label(RichText::new("These work everywhere, even in-game. Click a box, then press the key or mouse button you want.").color(th().muted));
            ui.add_space(8.0);
            egui::Grid::new("keys").num_columns(3).min_col_width(300.0).spacing([20.0, 14.0]).show(ui, |ui| {
                for (b, label, desc) in BINDINGS {
                    let cur = *self.bind_slot(b);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(semibold(label, 14.0).color(th().text));
                        ui.label(RichText::new(desc).size(11.5).color(th().faint));
                    });
                    let waiting = self.binding == Some(b);
                    let txt = if waiting { "press a key…  (Esc cancels)".to_string() } else { vk_name(cur) };
                    if ui.add(egui::Button::new(semibold(txt, 14.0)).fill(if waiting { th().accent } else { th().active }).min_size(Vec2::new(200.0, 30.0))).clicked() {
                        self.binding = Some(b);
                    }
                    if b != Binding::Ptt && cur != 0 && ui.small_button("clear").clicked() {
                        *self.bind_slot(b) = 0;
                    }
                    ui.end_row();
                }
            });
            if self.s.input_mode != "ptt" {
                ui.add_space(6.0);
                ui.label(RichText::new("Push to talk is only used when Input Mode is \"Push to Talk\" (Voice & Audio).").small().color(th().faint));
            }
        });
        card(ui, |ui| {
            section(ui, "IN-APP SHORTCUTS");
            egui::Grid::new("shortcuts").num_columns(2).spacing([28.0, 8.0]).show(ui, |ui| {
                for (k, what) in [
                    ("Enter", "Send message"),
                    ("Shift + Enter", "New line"),
                    ("↑ (empty box)", "Edit your last message"),
                    ("Esc", "Cancel reply / edit, close viewers and menus"),
                    ("Ctrl + V", "Paste text, screenshots or copied files"),
                    ("Ctrl + F", "Search this channel"),
                    ("Alt + ↑ / ↓", "Previous / next channel"),
                    ("Ctrl + Shift + M", "Toggle mute"),
                    ("Ctrl + Shift + D", "Toggle deafen"),
                    ("Ctrl + + / − / 0", "Zoom the app in / out / reset"),
                    ("Space · ← → · F", "Video player: play/pause · seek 5 s · fullscreen"),
                    ("Scroll · drag · 0 · 1", "Image viewer: zoom · pan · fit · 100%"),
                    ("Double-click", "Stream fullscreen"),
                    ("Esc", "Leave remote control (while controlling)"),
                    ("Ctrl + Alt + Q", "Take your screen back from a remote controller"),
                ] {
                    egui::Frame::new().fill(th().active).corner_radius(5.0).inner_margin(egui::Margin::symmetric(8, 3)).show(ui, |ui| {
                        ui.label(RichText::new(k).monospace().size(12.5).color(th().strong));
                    });
                    ui.label(RichText::new(what).color(th().muted));
                    ui.end_row();
                }
            });
        });
        if let Some(b) = self.binding {
            ui.ctx().request_repaint();
            if audio::key_down(0x1b) {
                self.binding = None;
                return;
            }
            // starts at 0x04 so the click that opened the binder isn't captured
            for vk in 0x04u32..0xFF {
                if matches!(vk, 0x10 | 0x11 | 0x12) {
                    continue; // prefer the specific L/R variants
                }
                if audio::key_down(vk) {
                    *self.bind_slot(b) = vk;
                    self.binding = None;
                    break;
                }
            }
        }
    }

    fn tab_network(&mut self, ui: &mut egui::Ui) {
        let radmin = self.over_radmin();
        card(ui, |ui| {
            section(ui, "SPEED TEST TO HOST");
            match &self.client {
                None => {
                    ui.label(RichText::new("Join a session to measure how much you can send to the host.").color(th().muted));
                }
                Some(c) => {
                    let (running, res) = {
                        let ss = c.session.lock();
                        (ss.speed_running, ss.speed_kbps)
                    };
                    ui.horizontal(|ui| {
                        if ui.add_enabled(!running, egui::Button::new(if running { "Testing… (4 s)" } else { "Run speed test" }).fill(th().accent)).clicked() {
                            c.speed_test();
                        }
                        if let Some(k) = res {
                            ui.label(semibold(format!("{:.1} Mbps upload to host", k as f32 / 1000.0), 15.0).color(th().strong));
                        }
                    });
                    if let Some(k) = res {
                        let rec = (k * 7 / 10).clamp(1_000, 50_000);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("Recommended stream bitrate: {:.1} Mbps", rec as f32 / 1000.0)).color(th().muted));
                            if ui.small_button("Use it").clicked() {
                                self.s.bitrate_kbps = rec;
                                if rec < 3_000 && self.s.fps > 45 && self.s.out_height >= 1080 {
                                    self.s.fps = 45;
                                }
                            }
                        });
                    }
                    ui.label(RichText::new("Sends test data for 4 seconds. Radmin direct links often reach 10+ Mbps; relayed ones 2–3 Mbps.").small().color(th().faint));
                }
            }
            if radmin {
                ui.add_space(4.0);
                ui.label(RichText::new("You're on Radmin: if Radmin shows a \"relay\" connection to your friend, bandwidth drops a lot — direct (green) is much better.").small().color(th().faint));
            }
        });
        card(ui, |ui| {
            section(ui, "CONNECTION");
            egui::Grid::new("net").num_columns(2).spacing([20.0, 10.0]).show(ui, |ui| {
                ui.label("Your IP");
                ui.horizontal(|ui| {
                    ip_combo(ui, &mut self.s.bind_ip, &self.ips);
                    if ui.small_button("refresh").clicked() {
                        self.ips = list_ips();
                    }
                });
                ui.end_row();
                ui.label("Session password");
                ui.add(egui::TextEdit::singleline(&mut self.s.password).password(true));
                ui.end_row();
                if self.s.show_dev {
                    ui.label("Session port (TCP+UDP)");
                    ui.add(egui::DragValue::new(&mut self.s.port).range(1024..=65535));
                    ui.end_row();
                    ui.label("File transfer port");
                    ui.add(egui::DragValue::new(&mut self.s.file_port).range(1024..=65535));
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                self.status_chips(ui);
                if ui.small_button("Reinstall firewall rule (admin)").clicked() {
                    self.fix_firewall();
                }
            });
        });
        card(ui, |ui| {
            section(ui, "STARTUP & BACKGROUND");
            toggle_row(ui, &mut self.s.close_to_tray, "Minimize to tray", "Closing the window keeps diskurt running in the tray (tray icon → Quit to exit)");
            let before = self.s.autostart;
            toggle_row(ui, &mut self.s.autostart, "Start with Windows", "Opens quietly in the tray");
            if before != self.s.autostart {
                autostart_set(self.s.autostart);
            }
            toggle_row(ui, &mut self.s.auto_host, "Host automatically", "Start your server when diskurt starts");
            ui.add_enabled_ui(!self.s.auto_host, |ui| {
                let last = if self.s.host_addr.is_empty() { "none yet".to_string() } else { self.s.host_addr.clone() };
                toggle_row(ui, &mut self.s.auto_join, "Join automatically", &format!("Rejoin the last host on start ({last})"));
            });
            ui.label(RichText::new("Host once: tick \"Start with Windows\" + \"Start hosting\" and your server is always up in the background — friends just join your IP.").small().color(th().faint));
        });
        card(ui, |ui| {
            section(ui, "DELETE DATA");
            // each button asks twice: first click arms it for a few seconds
            let armed_key = egui::Id::new("delete-armed");
            let armed: Option<(u8, Instant)> = ui.data(|d| d.get_temp(armed_key)).filter(|(_, t): &(u8, Instant)| t.elapsed().as_secs_f32() < 4.0);
            let hosting = self.server.is_some();
            let row = |ui: &mut egui::Ui, which: u8, title: &str, desc: &str, enabled: bool| -> bool {
                let mut go = false;
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(RichText::new(title).size(15.0).color(th().strong));
                        ui.label(RichText::new(desc).size(12.5).color(th().faint));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let sure = armed.map(|a| a.0) == Some(which);
                        let b = egui::Button::new(semibold(if sure { "Click again to delete" } else { "Delete" }, 14.0).color(Color32::WHITE)).fill(if sure { RED } else { RED.gamma_multiply(0.7) }).corner_radius(4.0).min_size(Vec2::new(0.0, 32.0));
                        let r = ui.add_enabled(enabled, b).on_disabled_hover_text("Close your server first (server menu → Close Server)");
                        if r.clicked() {
                            if sure {
                                go = true;
                            } else {
                                ui.data_mut(|d| d.insert_temp(armed_key, (which, Instant::now())));
                            }
                        }
                    });
                });
                go
            };
            if row(ui, 1, "Delete server data", "Your hosted server's channels, messages, roles and files", !hosting) {
                let _ = std::fs::remove_dir_all(crate::settings::sub_dir("server"));
                ui.data_mut(|d| d.remove::<(u8, Instant)>(armed_key));
                self.toast("Server data deleted", "Hosting again starts a fresh server.", th().accent);
            }
            if row(ui, 2, "Delete all data", "Everything: settings, profile, people, DMs, server, downloads. diskurt restarts fresh.", true) {
                self.leave();
                self.peer.shutdown();
                let dir = crate::settings::data_dir();
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        let p = e.path();
                        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
                    }
                }
                // start over through the launcher (or this exe when not installed), then quit
                // without saving anything back
                use std::os::windows::process::CommandExt;
                let launcher = crate::settings::install_dir().join("launcher.exe");
                let exe = if launcher.exists() { launcher } else { std::env::current_exe().unwrap_or_default() };
                let _ = std::process::Command::new(exe).creation_flags(0x0800_0000).spawn();
                std::process::exit(0);
            }
        });
    }

    fn tab_camera(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        card(ui, |ui| {
            section(ui, "CAMERA");
            let mut enabled = !s.camera_disabled;
            if toggle_row(ui, &mut enabled, "Camera", "Off works like mute: nothing can turn your webcam on").changed() {
                s.camera_disabled = !enabled;
            }
            if enabled {
                // live preview (only on this page, nothing is sent)
                let chosen = if s.camera.is_empty() { ui.data(|d| d.get_temp::<Vec<String>>(egui::Id::new("cams"))).and_then(|c| c.first().cloned()).unwrap_or_default() } else { s.camera.clone() };
                if !chosen.is_empty() && self.ffmpeg_ok {
                    let key = (chosen.clone(), s.camera_mirror);
                    if self.cam_preview.as_ref().map(|p| p.key != key).unwrap_or(true) {
                        // close the old one first: a webcam can't be opened twice
                        drop(self.cam_preview.take());
                        self.cam_preview = crate::campreview::CamPreview::start(s, &chosen, s.camera_mirror);
                        self.cam_tex = None;
                    }
                }
                let (pr, _) = ui.allocate_exact_size(Vec2::new(480.0, 270.0), Sense::hover());
                ui.painter().rect_filled(pr, 8.0, Color32::BLACK);
                let mut shown = false;
                if let Some(p) = &self.cam_preview {
                    if let Some((n, px)) = p.frame.lock().clone() {
                        if self.cam_tex.as_ref().map(|t| t.0 != n).unwrap_or(true) {
                            let img = egui::ColorImage::from_rgba_unmultiplied([crate::campreview::W, crate::campreview::H], &px);
                            match &mut self.cam_tex {
                                Some((num, t)) => {
                                    t.set(img, egui::TextureOptions::LINEAR);
                                    *num = n;
                                }
                                None => self.cam_tex = Some((n, ui.ctx().load_texture("cam-preview", img, egui::TextureOptions::LINEAR))),
                            }
                        }
                    }
                    if let Some((_, t)) = &self.cam_tex {
                        session_ui::paint_tex(ui.painter(), pr, t.id(), egui::CornerRadius::same(8));
                        shown = true;
                    }
                    if !shown {
                        let msg = p.error.lock().clone().unwrap_or_else(|| "Starting camera…".into());
                        ui.painter().text(pr.center(), egui::Align2::CENTER_CENTER, msg, FontId::proportional(13.0), th().muted);
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                } else {
                    ui.painter().text(pr.center(), egui::Align2::CENTER_CENTER, if self.ffmpeg_ok { "No webcam found" } else { "Camera needs ffmpeg" }, FontId::proportional(13.0), th().muted);
                }
                ui.add_space(8.0);
                let cams: Vec<String> = match ui.data(|d| d.get_temp::<Vec<String>>(egui::Id::new("cams"))) {
                    Some(c) => c,
                    None => {
                        let c = video::list_cameras(s);
                        ui.data_mut(|d| d.insert_temp(egui::Id::new("cams"), c.clone()));
                        c
                    }
                };
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Webcam").color(th().muted));
                    let shown = if s.camera.is_empty() { cams.first().cloned().unwrap_or_else(|| "No webcam found".into()) } else { s.camera.clone() };
                    egui::ComboBox::from_id_salt("cam-pick").width(340.0).selected_text(shown).show_ui(ui, |ui| {
                        for c in &cams {
                            ui.selectable_value(&mut s.camera, c.clone(), c);
                        }
                    });
                    if ui.button("Refresh").clicked() {
                        ui.data_mut(|d| d.remove::<Vec<String>>(egui::Id::new("cams")));
                    }
                });
                toggle_row(ui, &mut s.camera_mirror, "Mirror", "Flip the picture horizontally, for everyone watching");
                ui.label(RichText::new("Changes apply the next time you turn the camera on.").small().color(th().faint));
            }
        });
    }

    fn tab_dev(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.s;
        card(ui, |ui| {
            egui::Grid::new("dev").num_columns(2).spacing([20.0, 8.0]).show(ui, |ui| {
                ui.label("ffmpeg path");
                ui.add(egui::TextEdit::singleline(&mut s.ffmpeg_path).hint_text(video::ffmpeg_path(&Settings::default()).to_string_lossy()).desired_width(380.0));
                ui.end_row();
                ui.label("ffmpeg loglevel");
                egui::ComboBox::from_id_salt("ll").selected_text(&s.ffmpeg_loglevel).show_ui(ui, |ui| {
                    for l in ["quiet", "error", "warning", "info", "verbose", "debug"] {
                        ui.selectable_value(&mut s.ffmpeg_loglevel, l.into(), l);
                    }
                });
                ui.end_row();
                ui.label("Extra encoder args");
                ui.add(egui::TextEdit::singleline(&mut s.extra_encoder_args).desired_width(380.0));
                ui.end_row();
                ui.label("Decoder hwaccel");
                egui::ComboBox::from_id_salt("hw").selected_text(&s.decoder_hwaccel).show_ui(ui, |ui| {
                    for l in ["auto", "cuda", "d3d11va", "dxva2", "none"] {
                        ui.selectable_value(&mut s.decoder_hwaccel, l.into(), l);
                    }
                });
                ui.end_row();
                ui.label("Extra decoder args");
                ui.add(egui::TextEdit::singleline(&mut s.extra_decoder_args).desired_width(380.0));
                ui.end_row();
                ui.label("Video queue");
                ui.add(egui::Slider::new(&mut s.video_queue_frames, 2..=240).suffix(" frames"));
                ui.end_row();
                ui.label("VBV buffer");
                ui.add(egui::Slider::new(&mut s.vbv_ms, 16..=2000).suffix(" ms"));
                ui.end_row();
                ui.label("TCP_NODELAY");
                ui.checkbox(&mut s.tcp_nodelay, "");
                ui.end_row();
                ui.label("High process priority");
                ui.checkbox(&mut s.high_priority, "(restart app)");
                ui.end_row();
            });
        });
        card(ui, |ui| {
            section(ui, "CUSTOM ENCODER COMMAND (overrides everything, must write FLV to pipe:1)");
            ui.add(egui::TextEdit::multiline(&mut s.custom_encoder_cmd).desired_rows(2).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
            section(ui, "GENERATED COMMAND");
            let mut cmd = format!("ffmpeg {}", video::encoder_args(s).join(" "));
            ui.add(egui::TextEdit::multiline(&mut cmd).desired_rows(3).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
            if ui.button("Reset all settings to defaults").clicked() {
                let keep = (s.nickname.clone(), s.bind_ip.clone(), s.firewall_path.clone());
                *s = Settings::default();
                (s.nickname, s.bind_ip, s.firewall_path) = keep;
            }
        });
        if let Some(c) = &self.client {
            card(ui, |ui| {
                section(ui, "LOG");
                egui::ScrollArea::vertical().drag_to_scroll(false).id_salt("log").max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                    for l in c.log.lock().iter() {
                        ui.label(RichText::new(l).small().monospace().color(th().muted));
                    }
                });
            });
        }
    }
}

/// Borderless-window resizing: grab within 5 px of any edge.
fn resize_edges(ctx: &egui::Context) {
    use egui::{CursorIcon, ResizeDirection as D};
    if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
        return;
    }
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let r = ctx.screen_rect();
    let m = 5.0;
    let (l, rt, t, b) = (p.x - r.left() < m, r.right() - p.x < m, p.y - r.top() < m, r.bottom() - p.y < m);
    let dir = match (l, rt, t, b) {
        (true, _, true, _) => Some((D::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((D::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((D::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((D::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, ..) => Some((D::West, CursorIcon::ResizeWest)),
        (_, true, ..) => Some((D::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((D::North, CursorIcon::ResizeNorth)),
        (.., true) => Some((D::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((d, cur)) = dir {
        ctx.set_cursor_icon(cur);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
        }
    }
}

pub fn section(ui: &mut egui::Ui, t: &str) {
    ui.label(semibold(t, 11.5).color(th().faint));
}

pub fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(th().panel).stroke(Stroke::new(1.0_f32, th().border)).corner_radius(10.0).inner_margin(16.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(12.0);
}

fn ip_combo(ui: &mut egui::Ui, v: &mut String, ips: &[(String, Ipv4Addr)]) {
    egui::ComboBox::from_id_salt(ui.next_auto_id()).width(ui.available_width().min(300.0)).selected_text(v.clone()).show_ui(ui, |ui| {
        for (n, a) in ips {
            ui.selectable_value(v, a.to_string(), format!("{a}  ({n})"));
        }
        ui.selectable_value(v, "0.0.0.0".to_string(), "0.0.0.0  (all interfaces)");
    });
}

fn dev_combo(ui: &mut egui::Ui, id: &str, v: &mut String, devs: &[String]) -> bool {
    let before = v.clone();
    let shown = if v.is_empty() { "System default".to_string() } else { v.clone() };
    egui::ComboBox::from_id_salt(id).width(ui.available_width() - 8.0).truncate().selected_text(shown.clone()).show_ui(ui, |ui| {
        ui.selectable_value(v, String::new(), "System default");
        for d in devs {
            ui.selectable_value(v, d.clone(), d);
        }
    });
    *v != before
}

/// Thin progress bar drawn by hand (egui's looked empty on some themes).
pub fn bar(ui: &mut egui::Ui, frac: f32, w: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 6.0), Sense::hover());
    ui.painter().rect_filled(r, 3.0, th().active);
    let mut f = r;
    f.set_width(r.width() * frac.clamp(0.0, 1.0));
    ui.painter().rect_filled(f, 3.0, th().accent);
}

pub fn transfer_row(ui: &mut egui::Ui, t: &crate::files::Transfer) {
    let done = t.done.load(Ordering::Relaxed);
    let frac = if t.size > 0 { done as f32 / t.size as f32 } else { 1.0 };
    let secs = t.started.elapsed().as_secs_f64().max(0.1);
    if let Some(e) = t.error.lock().clone() {
        ui.label(RichText::new(format!("failed: {e}")).small().color(RED));
    } else if t.finished.load(Ordering::Relaxed) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("✓ done · {}", human(done))).small().color(GREEN));
            if let Some(p) = &t.path {
                if !t.upload && ui.small_button("Show in folder").clicked() {
                    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn();
                }
            }
        });
    } else {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            bar(ui, frac, 300.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{:.0}% · {} / {} · {:.1} MB/s", frac * 100.0, human(done), human(t.size), done as f64 / secs / 1e6)).size(11.5).color(th().muted));
                if ui.small_button("Cancel").clicked() {
                    t.cancel.store(true, Ordering::Relaxed);
                }
            });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

impl App {
    /// Things that happen whatever page is open: Ctrl+V of files/images, folder packing,
    /// unpacked folders, DM notifications, server settings requests.
    fn background_work(&mut self, ctx: &egui::Context) {
        let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
        // Ctrl+V: files and screenshots (text is handled by the focused text box)
        let down = focused && audio::key_down(0x11) && audio::key_down(0x56);
        if down && !self.paste_down && self.viewer.is_none() {
            match crate::clipboard::read() {
                Some(crate::clipboard::Pasted::Files(f)) => self.pasted_files.extend(f),
                Some(crate::clipboard::Pasted::Image(p)) => self.pasted_files.push(p),
                None => {
                    // plain text pasted while nothing has focus goes into the message box
                    let text = ctx.input(|i| i.events.iter().find_map(|e| if let egui::Event::Paste(t) = e { Some(t.clone()) } else { None }));
                    if let Some(t) = text.filter(|_| ctx.memory(|m| m.focused().is_none())) {
                        if self.mode == home::Mode::Home && self.dm_open.is_some() {
                            self.dm_input.push_str(&t);
                        } else {
                            self.chat_input.push_str(&t);
                        }
                        self.focus_composer = true;
                    }
                }
            }
            // pasted files only make sense in a conversation
            let in_chat = (self.mode == home::Mode::Home && self.dm_open.is_some()) || (self.mode == home::Mode::Server && matches!(self.view, View::Text(_)));
            if !in_chat && !self.pasted_files.is_empty() {
                self.pasted_files.clear();
                self.toast("Nothing to paste into", "Open a text channel or a DM, then press Ctrl+V.", YELLOW);
            }
        }
        self.paste_down = down;
        // finished folder packs → send
        let mut i = 0;
        while i < self.packs.len() {
            if !self.packs[i].prog.finished.load(Ordering::SeqCst) {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
                i += 1;
                continue;
            }
            let pk = self.packs.remove(i);
            let res = pk.prog.result.lock().take();
            let err = pk.prog.error.lock().take();
            match (res, pk.to) {
                (Some(path), PackTarget::Channel(cid)) => {
                    let folder = path.extension().map(|e| e == "7z").unwrap_or(false);
                    if let Some(c) = &self.client {
                        c.share(cid, path, &self.s, folder);
                    }
                }
                (Some(path), PackTarget::Dm(uid)) => {
                    if let Err(e) = self.peer.send(&uid, String::new(), Some(path)) {
                        self.toast("Couldn't send the folder", &e, RED);
                    }
                }
                (None, _) => {
                    if err.as_deref() != Some("cancelled") {
                        self.toast("Couldn't pack the folder", &err.unwrap_or_default(), RED);
                    }
                }
            }
        }
        // finished .7z → .zip conversions
        let mut j = 0;
        while j < self.unzips.len() {
            if !self.unzips[j].0.finished.load(Ordering::SeqCst) {
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
                j += 1;
                continue;
            }
            let (p, name) = self.unzips.remove(j);
            let res = p.result.lock().take();
            match res {
                Some(zip) => {
                    self.toast("Folder saved", &format!("{} is in your Downloads", zip.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(name)), GREEN);
                    let _ = std::process::Command::new("explorer").arg(format!("/select,{}", zip.display())).spawn();
                }
                None => {
                    let e = p.error.lock().clone().unwrap_or_default();
                    self.toast("Couldn't save the folder", &e, RED);
                }
            }
        }
        // direct messages
        let inbox: Vec<(String, String, String)> = std::mem::take(&mut *self.peer.inbox.lock());
        for (uid, name, text) in inbox {
            let looking = focused && self.mode == home::Mode::Home && self.dm_open.as_deref() == Some(uid.as_str());
            if looking {
                self.peer.mark_read(&uid);
                continue;
            }
            if self.s.presence != 2 && self.s.notify_mode != "none" {
                self.toast(&format!("{name}  ·  direct message"), &text, th().accent);
                if let Some(a) = self.client.as_ref().and_then(|c| c.audio.as_ref()) {
                    if self.s.sfx_mention {
                        a.shared.play(audio::Sfx::Mention);
                    }
                }
                if !focused && self.s.flash_taskbar {
                    session_ui::flash_taskbar();
                }
            }
        }
        if self.server_edit_req {
            self.server_edit_req = false;
            self.open_server_settings();
        }
        // local GIF picked while in a DM
        if self.mode == home::Mode::Home {
            if let (Some(g), Some(uid)) = (self.gif_send.take(), self.dm_open.clone()) {
                let _ = self.peer.send(&uid, String::new(), Some(g));
            }
        }
    }
}

impl App {
    /// Tell the tray-icon thread our voice state and audio engine.
    fn feed_taskbar(&self) {
        let in_voice = self.client.as_ref().map(|c| c.session.lock().me().and_then(|u| u.voice).is_some()).unwrap_or(false);
        let voice = if !in_voice {
            crate::taskbar::Voice::Off
        } else if self.deafened {
            crate::taskbar::Voice::Deafened
        } else if self.muted {
            crate::taskbar::Voice::Muted
        } else {
            crate::taskbar::Voice::On
        };
        let audio = self.client.as_ref().and_then(|c| c.audio.as_ref()).map(|a| a.shared.clone());
        crate::taskbar::update(voice, audio);
    }

    /// DISKURT_UI_STATE (testing/screenshots): comma-separated states opened once the session
    /// has loaded, e.g. `menu:4`, `hover:4`, `picker`, `profile:2`, `settings:appearance`, `home`, `voice:5`.
    fn apply_ui_state(&mut self, ctx: &egui::Context) {
        let Some(spec) = self.ui_state.clone() else { return };
        let ready = self.client.as_ref().map(|c| !c.session.lock().messages.is_empty()).unwrap_or(false);
        if !ready && !spec.contains("settings") && !spec.contains("home") {
            return;
        }
        self.ui_state = None;
        for part in spec.split(',') {
            let (k, v) = part.split_once(':').unwrap_or((part, ""));
            match k.trim() {
                "menu" => self.msg_menu = v.parse().ok().map(|id| (id, egui::pos2(720.0, 260.0))),
                "hover" => self.ui_state_hover = v.parse().ok(),
                "picker" => self.emoji_open = Some(emoji::Target::Composer),
                "react" => self.emoji_open = v.parse().ok().map(emoji::Target::React),
                "profile" => self.profile_card = v.parse().ok().map(|id| (id, egui::pos2(900.0, 120.0))),
                "home" => self.mode = home::Mode::Home,
                "dm" => {
                    self.mode = home::Mode::Home;
                    self.dm_open = self.peer.contacts.lock().keys().next().cloned();
                }
                "voice" => self.view = View::Voice(v.parse().unwrap_or(0)),
                "join" => {
                    let id = v.parse().unwrap_or(0);
                    if let Some(c) = &mut self.client {
                        c.join_voice(Some(id));
                    }
                    self.view = View::Voice(id);
                }
                "text" => self.view = View::Text(v.parse().unwrap_or(1)),
                "settings" => {
                    self.show_settings = true;
                    self.tab = match v {
                        "camera" => Tab::Camera,
                        "voice" => Tab::Voice,
                        "screen" => Tab::Screen,
                        "notifications" => Tab::Notifications,
                        "keybinds" => Tab::Keybinds,
                        "network" => Tab::Network,
                        "chat" => Tab::Chat,
                        "profile" => Tab::Profile,
                        _ => Tab::Appearance,
                    };
                }
                "type" => self.chat_input = v.to_string(),
                "search" => ctx.data_mut(|d| d.insert_temp(egui::Id::new("search-run"), v.replace('+', " "))),
                "edit" => self.editor = editor::Editor::open(std::path::Path::new(v), "test.png"),
                "golive" => self.go_live = Some(video::list_monitors()),
                _ => {}
            }
        }
    }

    /// Gradient or picture behind the (see-through) panels. Panels paint on the same background
    /// layer, so this has to run before any of them.
    fn paint_background(&mut self, ctx: &egui::Context) {
        if self.s.bg_mode == "solid" {
            return;
        }
        let screen = ctx.screen_rect();
        let p = ctx.layer_painter(egui::LayerId::background());
        let base = base_theme(&self.s).bg;
        p.rect_filled(screen, 0.0, base);
        if self.s.bg_mode == "image" && !self.s.bg_image.is_empty() {
            if self.bg_tex.as_ref().map(|b| b.0 != self.s.bg_image).unwrap_or(true) {
                let tex = image::open(&self.s.bg_image).ok().map(|i| {
                    // a screen-sized copy is plenty and keeps VRAM low
                    let i = i.resize(2560, 1600, image::imageops::FilterType::Triangle).to_rgba8();
                    ctx.load_texture("app-bg", egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], &i), egui::TextureOptions::LINEAR)
                });
                self.bg_tex = Some((self.s.bg_image.clone(), tex));
            }
            if let Some((_, Some(t))) = &self.bg_tex {
                // cover: fill the window, crop the overflow evenly
                let (iw, ih) = (t.size()[0] as f32, t.size()[1] as f32);
                let k = (screen.width() / iw).max(screen.height() / ih);
                let (uw, uh) = (screen.width() / (iw * k), screen.height() / (ih * k));
                let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), Vec2::new(uw, uh));
                p.image(t.id(), screen, uv, Color32::WHITE);
            }
        } else {
            let stops: Vec<Color32> = self.s.bg_colors.iter().map(|c| rgb(*c)).collect();
            if stops.len() >= 2 {
                p.add(gradient_mesh(screen, &stops, self.s.bg_angle));
            }
        }
        p.rect_filled(screen, 0.0, Color32::from_black_alpha((self.s.bg_dim.clamp(0.0, 0.9) * 255.0) as u8));
    }
}

/// A linear gradient across `r` at `angle` degrees (0 = left→right, 90 = top→bottom), as a mesh
/// of thin strips so 2–3 colour stops blend smoothly.
pub fn gradient_mesh(r: egui::Rect, stops: &[Color32], angle: f32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let dir = Vec2::angled(angle.to_radians());
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let proj: Vec<f32> = corners.iter().map(|c| (*c - r.center()).dot(dir)).collect();
    let (lo, hi) = (proj.iter().cloned().fold(f32::MAX, f32::min), proj.iter().cloned().fold(f32::MIN, f32::max));
    let color_at = |t: f32| {
        let t = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
        let i = (t.floor() as usize).min(stops.len() - 2);
        stops[i].lerp_to_gamma(stops[i + 1], t - i as f32)
    };
    // sample a grid fine enough that the per-vertex blend looks continuous
    let (nx, ny) = (24usize, 16usize);
    for y in 0..=ny {
        for x in 0..=nx {
            let pos = egui::pos2(r.left() + r.width() * x as f32 / nx as f32, r.top() + r.height() * y as f32 / ny as f32);
            let t = ((pos - r.center()).dot(dir) - lo) / (hi - lo).max(1.0);
            mesh.colored_vertex(pos, color_at(t));
        }
    }
    let w = (nx + 1) as u32;
    for y in 0..ny as u32 {
        for x in 0..nx as u32 {
            let i = y * w + x;
            mesh.add_triangle(i, i + 1, i + w);
            mesh.add_triangle(i + 1, i + w + 1, i + w);
        }
    }
    mesh
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [th().bg.r() as f32 / 255.0, th().bg.g() as f32 / 255.0, th().bg.b() as f32 / 255.0, 1.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.styled {
            fix_window_styles();
            self.styled = true;
            crate::startup::first_frame();
        }
        self.feed_taskbar();
        {
            let mut ch = self.checks.lock();
            if let Some(ok) = ch.0.take() {
                self.firewall_ok = ok;
                if ok {
                    self.s.firewall_path = std::env::current_exe().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                }
            }
            if let Some(ok) = ch.1.take() {
                self.ffmpeg_ok = ok;
            }
        }
        // close button → tray (unless quitting from the tray menu)
        if ctx.input(|i| i.viewport().close_requested()) && self.s.close_to_tray && !QUIT.load(Ordering::SeqCst) && self._tray.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        self.background_work(ctx);
        self.hotkeys(ctx);
        // zoom: settings slider and Ctrl +/-/0 both work, and the result is remembered
        if (self.s.ui_scale - self.applied_zoom).abs() > 0.001 {
            ctx.set_zoom_factor(self.s.ui_scale.clamp(0.5, 3.0));
            self.applied_zoom = self.s.ui_scale;
        } else if (ctx.zoom_factor() - self.applied_zoom).abs() > 0.001 {
            self.s.ui_scale = (ctx.zoom_factor() * 100.0).round() / 100.0;
            self.applied_zoom = self.s.ui_scale;
            ctx.set_zoom_factor(self.s.ui_scale);
        }
        let key = style_key(&self.s);
        if key != self.style_key {
            setup_style(ctx, &self.s);
            self.style_key = key;
        }
        self.paint_background(ctx);
        self.apply_ui_state(ctx);
        let fullscreen = is_fullscreen();
        if self.s.custom_titlebar && !fullscreen {
            self.title_bar(ctx);
            resize_edges(ctx);
        }
        if let Some(c) = &mut self.client {
            c.tick();
            // hotkeys changed mute/deafen outside the UI
            if let Some(a) = &c.audio {
                if a.shared.state_dirty.swap(false, Ordering::Relaxed) {
                    let (m, d) = (a.shared.muted.load(Ordering::Relaxed), a.shared.deafened.load(Ordering::Relaxed));
                    if self.s.sfx_mute {
                        a.shared.play(if m || d { audio::Sfx::Mute } else { audio::Sfx::Unmute });
                    }
                    self.muted = m;
                    self.deafened = d;
                    c.set_state(m, d);
                }
            }
            c.session.lock().focused = ctx.input(|i| i.viewport().focused.unwrap_or(true));
        }
        if self.mode == home::Mode::Server && self.client.is_none() {
            self.mode = home::Mode::Lobby;
        }
        if !(self.show_settings && self.tab == Tab::Camera) {
            self.cam_preview = None;
        }
        if self.show_settings {
            self.settings_page(ctx);
            ctx.request_repaint_after(std::time::Duration::from_millis(33));
        } else {
            let fullscreen_stage = self.fullscreen && self.mode == home::Mode::Server;
            if !fullscreen_stage {
                self.rail(ctx);
            }
            match self.mode {
                home::Mode::Home => self.home(ctx),
                home::Mode::Server => self.session(ctx),
                home::Mode::Lobby => self.lobby(ctx),
            }
            if !fullscreen_stage && self.mode != home::Mode::Lobby {
                self.user_panel(ctx);
            }
            // the stream you're watching keeps floating while you read DMs
            if self.mode == home::Mode::Home && self.client.is_some() {
                self.mini_player(ctx);
            }
            if self.client.is_some() && self.mode != home::Mode::Server {
                // keep the session ticking (disconnect detection, notifications) while looking elsewhere
                self.session_background(ctx);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(if self.client.is_some() { 100 } else { 500 }));
        }
        self.dialogs(ctx);
        self.image_viewer(ctx);
        self.image_editor(ctx);
        self.video_player(ctx);
        self.popouts(ctx);
        self.remote_overlay(ctx);
        self.draw_toasts(ctx);
        // subtle 1 px outline around a floating (not maximized / fullscreen) window, like Windows draws
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        if self.s.custom_titlebar && !maximized && !is_fullscreen() {
            let r = ctx.screen_rect();
            let col = if th().dark { Color32::from_white_alpha(34) } else { Color32::from_black_alpha(40) };
            ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::new("window-outline"))).rect_stroke(r, 0.0, Stroke::new(1.0_f32, col), egui::StrokeKind::Inside);
        }
        if self.s != self.saved && self.last_save.elapsed().as_secs_f32() > 0.5 {
            self.push_live();
            let prof = (self.s.nickname.clone(), self.s.color, self.s.status.clone(), self.s.about.clone(), self.s.presence, self.s.avatar.clone(), self.s.banner.clone());
            if prof != self.sent_profile && !self.s.nickname.trim().is_empty() {
                if let Some(c) = &self.client {
                    c.set_profile(&self.s);
                }
                self.peer.set_me(crate::peer::Profile { uid: self.s.uid.clone(), name: self.s.nickname.clone(), color: self.s.color, status: self.s.status.clone(), about: self.s.about.clone(), presence: self.s.presence, dm_port: 0, avatar: self.s.avatar.clone(), banner: self.s.banner.clone() });
                self.sent_profile = prof;
            }
            self.s.save();
            self.saved = self.s.clone();
            self.last_save = Instant::now();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.s.save();
        self.leave();
        self.peer.shutdown();
        crate::files::trim_cache();
    }
}