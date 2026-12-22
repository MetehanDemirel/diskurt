//! Emoji picker data and :shortcode: replacement. Rendered with the Windows emoji font.

#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    Composer,
    React(u64),
}

pub const QUICK: [&str; 8] = ["👍", "😂", "❤️", "🔥", "😮", "😢", "🎉", "💀"];

pub const CATEGORIES: &[(&str, &[&str])] = &[
    ("Smileys", &[
        "😀", "😃", "😄", "😁", "😆", "😅", "🤣", "😂", "🙂", "🙃", "😉", "😊", "😇", "🥰", "😍", "🤩", "😘", "😋", "😛", "😜", "🤪", "😝", "🤑", "🤗", "🤭",
        "🤫", "🤔", "🤐", "🤨", "😐", "😑", "😶", "😏", "😒", "🙄", "😬", "😮‍💨", "🤥", "😌", "😔", "😪", "🤤", "😴", "😷", "🤒", "🤕", "🤢", "🤮", "🥵", "🥶",
        "🥴", "😵", "🤯", "🤠", "🥳", "😎", "🤓", "🧐", "😕", "😟", "🙁", "😮", "😯", "😲", "😳", "🥺", "😦", "😧", "😨", "😰", "😥", "😢", "😭", "😱", "😖",
        "😣", "😞", "😓", "😩", "😫", "🥱", "😤", "😡", "😠", "🤬", "😈", "👿", "💀", "☠️", "💩", "🤡", "👻", "👽", "🤖", "😺", "😹", "😻", "🙈", "🙉", "🙊",
    ]),
    ("Gestures", &[
        "👍", "👎", "👌", "🤌", "✌️", "🤞", "🤟", "🤘", "🤙", "👈", "👉", "👆", "👇", "☝️", "✋", "🤚", "🖐️", "🖖", "👋", "👏", "🙌", "👐", "🤲", "🤝", "🙏",
        "✍️", "💪", "🦾", "🫡", "🫶", "👀", "🧠", "🫠", "🫣", "🫢",
    ]),
    ("Hearts", &["❤️", "🧡", "💛", "💚", "💙", "💜", "🖤", "🤍", "🤎", "💔", "❣️", "💕", "💞", "💓", "💗", "💖", "💘", "💝", "💯", "💢", "💥", "💫", "💦", "💨", "🔥", "✨", "⭐", "🌟"]),
    ("Gaming", &[
        "🎮", "🕹️", "🎯", "🏆", "🥇", "🥈", "🥉", "🎲", "♟️", "🃏", "🎰", "⚔️", "🗡️", "🛡️", "🏹", "💣", "🔫", "🪓", "🧨", "👑", "💎", "🪙", "💰", "🎧", "🎤", "📺",
        "🖥️", "⌨️", "🖱️", "💻", "📱", "🔊", "🔇", "📢", "⏰", "⌛",
    ]),
    ("Food", &["🍕", "🍔", "🍟", "🌭", "🌮", "🌯", "🥙", "🍿", "🥓", "🍗", "🍖", "🍜", "🍝", "🍣", "🍩", "🍪", "🎂", "🍰", "🍫", "🍬", "☕", "🍵", "🧋", "🍺", "🍻", "🥂", "🍷", "🥃", "🧃"]),
    ("Things", &["🎉", "🎊", "🎈", "🎁", "📌", "📎", "🔗", "📁", "📷", "🎬", "🎵", "🎶", "💡", "🔔", "🚀", "✈️", "🚗", "🏠", "🌍", "🌙", "☀️", "🌧️", "❄️", "⚡", "🌈", "✅", "❌", "⚠️", "❓", "❗", "🆗", "🆒"]),
];

const SHORTCODES: &[(&str, &str)] = &[
    (":)", "🙂"),
    (":D", "😄"),
    (";)", "😉"),
    (":(", "🙁"),
    (":P", "😛"),
    (":smile:", "😄"),
    (":joy:", "😂"),
    (":lol:", "🤣"),
    (":heart:", "❤️"),
    (":fire:", "🔥"),
    (":skull:", "💀"),
    (":thumbsup:", "👍"),
    (":+1:", "👍"),
    (":thumbsdown:", "👎"),
    (":-1:", "👎"),
    (":ok:", "👌"),
    (":clap:", "👏"),
    (":pray:", "🙏"),
    (":eyes:", "👀"),
    (":thinking:", "🤔"),
    (":cry:", "😢"),
    (":sob:", "😭"),
    (":angry:", "😠"),
    (":rage:", "😡"),
    (":cool:", "😎"),
    (":nerd:", "🤓"),
    (":wink:", "😉"),
    (":kiss:", "😘"),
    (":love:", "🥰"),
    (":party:", "🥳"),
    (":tada:", "🎉"),
    (":100:", "💯"),
    (":rocket:", "🚀"),
    (":star:", "⭐"),
    (":sparkles:", "✨"),
    (":check:", "✅"),
    (":x:", "❌"),
    (":warning:", "⚠️"),
    (":poop:", "💩"),
    (":clown:", "🤡"),
    (":ghost:", "👻"),
    (":salute:", "🫡"),
    (":gg:", "🏆"),
    (":game:", "🎮"),
    (":pizza:", "🍕"),
    (":beer:", "🍺"),
    (":coffee:", "☕"),
    (":wave:", "👋"),
    (":muscle:", "💪"),
    (":brain:", "🧠"),
    (":sleep:", "😴"),
    (":shrug:", "🤷"),
    (":facepalm:", "🤦"),
];

/// Replace :shortcodes: (and a few classic emoticons as whole words) with emoji.
pub fn replace_shortcodes(s: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for word in s.split(' ') {
        let mut w = word.to_string();
        for (k, v) in SHORTCODES {
            if k.starts_with(':') && k.ends_with(':') && k.len() > 3 {
                if w.contains(k) {
                    w = w.replace(k, v);
                }
            } else if w == *k {
                w = v.to_string();
            }
        }
        out.push(w);
    }
    out.join(" ")
}

/// Shortcode suggestions for the word being typed (":fi" → fire).
pub fn suggest(prefix: &str) -> Vec<(&'static str, &'static str)> {
    if prefix.len() < 3 || !prefix.starts_with(':') {
        return Vec::new();
    }
    SHORTCODES.iter().filter(|(k, _)| k.len() > 3 && k.starts_with(prefix)).take(6).copied().collect()
}

// ---------------- Twemoji images ----------------

include!(concat!(env!("OUT_DIR"), "/twemoji.rs"));

fn key(e: &str) -> String {
    let cps: Vec<u32> = e.chars().map(|c| c as u32).collect();
    let keep_fe0f = cps.contains(&0x200d);
    cps.iter().filter(|c| keep_fe0f || **c != 0xfe0f).map(|c| format!("{c:x}")).collect::<Vec<_>>().join("-")
}

fn png(e: &str) -> Option<&'static [u8]> {
    let k = key(e);
    TWEMOJI.binary_search_by(|(n, _)| (*n).cmp(k.as_str())).ok().map(|i| TWEMOJI[i].1)
}

thread_local! {
    static CACHE: std::cell::RefCell<std::collections::HashMap<String, Option<egui::TextureHandle>>> = Default::default();
}

/// Colour emoji texture, decoded once and cached.
pub fn texture(ctx: &egui::Context, e: &str) -> Option<egui::TextureHandle> {
    CACHE.with(|c| {
        c.borrow_mut()
            .entry(e.to_string())
            .or_insert_with(|| {
                let bytes = png(e)?;
                let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.to_rgba8();
                let (w, h) = img.dimensions();
                Some(ctx.load_texture(format!("emoji-{}", key(e)), egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img), egui::TextureOptions::LINEAR))
            })
            .clone()
    })
}

pub fn is_emoji(e: &str) -> bool {
    png(e).is_some()
}

pub enum Seg<'a> {
    Text(&'a str),
    Emoji(&'a str),
}

/// Split text into plain runs and known emoji (longest match first, up to 4 code points).
pub fn segments(s: &str) -> Vec<Seg<'_>> {
    let idx: Vec<usize> = s.char_indices().map(|(i, _)| i).chain(std::iter::once(s.len())).collect();
    let mut out = Vec::new();
    let (mut i, mut text_start) = (0usize, 0usize);
    while i + 1 < idx.len() {
        let mut hit = None;
        for len in (1..=4).rev() {
            if i + len < idx.len() {
                let cand = &s[idx[i]..idx[i + len]];
                if cand.chars().any(|c| c as u32 > 0x2000) && png(cand).is_some() {
                    hit = Some(len);
                    break;
                }
            }
        }
        match hit {
            Some(len) => {
                if idx[i] > text_start {
                    out.push(Seg::Text(&s[text_start..idx[i]]));
                }
                let mut end = i + len;
                // swallow a trailing variation selector
                if end + 1 < idx.len() && &s[idx[end]..idx[end + 1]] == "\u{fe0f}" {
                    end += 1;
                }
                out.push(Seg::Emoji(&s[idx[i]..idx[end]]));
                i = end;
                text_start = idx[i];
            }
            None => i += 1,
        }
    }
    if text_start < s.len() {
        out.push(Seg::Text(&s[text_start..]));
    }
    out
}

/// Emoji-only message (Discord renders these big).
pub fn only_emoji(s: &str) -> bool {
    let segs = segments(s.trim());
    !segs.is_empty() && segs.len() <= 10 && segs.iter().all(|g| match g {
        Seg::Emoji(_) => true,
        Seg::Text(t) => t.trim().is_empty(),
    })
}
