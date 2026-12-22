//! Ctrl+V beyond text: files copied in Explorer (CF_HDROP) and images/screenshots (CF_DIB).

use std::path::PathBuf;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;

pub enum Pasted {
    Files(Vec<PathBuf>),
    /// a PNG written to a temp file
    Image(PathBuf),
}

/// Files or an image on the clipboard, if any (text is left to egui).
pub fn read() -> Option<Pasted> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 && IsClipboardFormatAvailable(CF_DIB) == 0 {
            return None;
        }
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let out = read_open();
        CloseClipboard();
        out
    }
}

unsafe fn read_open() -> Option<Pasted> {
    if IsClipboardFormatAvailable(CF_HDROP) != 0 {
        let h = GetClipboardData(CF_HDROP);
        if !h.is_null() {
            let drop = h as HDROP;
            let n = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
            let mut files = Vec::new();
            for i in 0..n {
                let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32);
                files.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
            if !files.is_empty() {
                return Some(Pasted::Files(files));
            }
        }
    }
    if IsClipboardFormatAvailable(CF_DIB) != 0 {
        let h = GetClipboardData(CF_DIB);
        if h.is_null() {
            return None;
        }
        let p = GlobalLock(h) as *const u8;
        if p.is_null() {
            return None;
        }
        let size = GlobalSize(h);
        let bytes = std::slice::from_raw_parts(p, size).to_vec();
        GlobalUnlock(h);
        return dib_to_png(&bytes).map(Pasted::Image);
    }
    None
}

/// Wrap the DIB in a BMP file header and let the image crate decode it.
fn dib_to_png(dib: &[u8]) -> Option<PathBuf> {
    if dib.len() < 40 {
        return None;
    }
    let header = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    let bits = u16::from_le_bytes(dib[14..16].try_into().ok()?) as usize;
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let colors = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;
    let palette = if bits <= 8 { (if colors == 0 { 1 << bits } else { colors }) * 4 } else { 0 };
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let offset = 14 + header + masks + palette;
    let mut bmp = Vec::with_capacity(dib.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((dib.len() + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0, 0, 0, 0]);
    bmp.extend_from_slice(&(offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    let mut img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?.to_rgba8();
    // 32-bit screenshots often come with an all-zero alpha channel
    if bits == 32 && img.pixels().all(|p| p.0[3] == 0) {
        img.pixels_mut().for_each(|p| p.0[3] = 255);
    }
    let path = std::env::temp_dir().join(format!("diskurt-paste-{}.png", rand::random::<u32>()));
    img.save_with_format(&path, image::ImageFormat::Png).ok()?;
    Some(path)
}

/// Put an image on the clipboard (as a DIB), so Ctrl+V pastes the picture itself.
pub fn copy_image(path: &std::path::Path) -> bool {
    use windows_sys::Win32::System::DataExchange::{EmptyClipboard, SetClipboardData};
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GMEM_MOVEABLE};
    let Ok(img) = image::open(path) else { return false };
    let img = img.to_rgba8();
    let (w, h) = img.dimensions();
    let mut dib = Vec::with_capacity(40 + (w * h * 4) as usize);
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(w as i32).to_le_bytes());
    dib.extend_from_slice(&(h as i32).to_le_bytes()); // bottom-up
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&(w * h * 4).to_le_bytes());
    dib.extend_from_slice(&[0u8; 16]);
    for y in (0..h).rev() {
        for x in 0..w {
            let p = img.get_pixel(x, y).0;
            dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, dib.len());
        let mut ok = false;
        if !hmem.is_null() {
            let p = GlobalLock(hmem) as *mut u8;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(dib.as_ptr(), p, dib.len());
                GlobalUnlock(hmem);
                ok = !SetClipboardData(CF_DIB, hmem).is_null();
            }
        }
        CloseClipboard();
        ok
    }
}
