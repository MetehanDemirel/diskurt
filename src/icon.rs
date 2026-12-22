// App icon, drawn procedurally so the exe, window, taskbar and tray all share it.
// Also `include!`d by build.rs to produce the .ico resource.

/// RGBA pixels of a dark slate rounded square with a white speech bubble holding a slate wolf head.
pub fn icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    let p = |x: f32, y: f32| (x * s, y * s);
    // bubble body (rounded box) + tail
    let (bcx, bcy, bhw, bhh, br) = (0.5 * s, 0.46 * s, 0.33 * s, 0.29 * s, 0.12 * s);
    let tail = [p(0.26, 0.66), p(0.44, 0.72), p(0.20, 0.88)];
    // wolf head: ears + face polygon (convex pieces), centred in the bubble
    let ear_l = [p(0.33, 0.37), p(0.36, 0.22), p(0.45, 0.33)];
    let ear_r = [p(0.67, 0.37), p(0.64, 0.22), p(0.55, 0.33)];
    let face = [p(0.33, 0.36), p(0.67, 0.36), p(0.64, 0.50), p(0.50, 0.66), p(0.36, 0.50)];
    let eye = |x: f32| [p(x - 0.035, 0.44), p(x + 0.035, 0.44), p(x, 0.47)];
    let (eye_l, eye_r) = (eye(0.43), eye(0.57));
    let nose = [p(0.47, 0.57), p(0.53, 0.57), p(0.50, 0.61)];
    let rbox = |fx: f32, fy: f32, cx: f32, cy: f32, hw: f32, hh: f32, rr: f32| {
        let qx = (fx - cx).abs() - (hw - rr);
        let qy = (fy - cy).abs() - (hh - rr);
        (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rr <= 0.0
    };
    let in_poly = |pts: &[(f32, f32)], x: f32, y: f32| {
        let mut pos = false;
        let mut neg = false;
        for i in 0..pts.len() {
            let (ax, ay) = pts[i];
            let (bx, by) = pts[(i + 1) % pts.len()];
            let c = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
            pos |= c > 0.0;
            neg |= c < 0.0;
        }
        !(pos && neg)
    };
    let slate = [30.0f32, 41.0, 59.0];
    let ss = 4; // supersampling keeps 16px tray icons smooth
    for y in 0..size {
        for x in 0..size {
            let (mut bg, mut bubble, mut wolf, mut hole) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
            for sy in 0..ss {
                for sx in 0..ss {
                    let fx = x as f32 + (sx as f32 + 0.5) / ss as f32;
                    let fy = y as f32 + (sy as f32 + 0.5) / ss as f32;
                    if !rbox(fx, fy, s / 2.0, s / 2.0, s / 2.0, s / 2.0, s * 0.24) {
                        continue;
                    }
                    bg += 1.0;
                    if rbox(fx, fy, bcx, bcy, bhw, bhh, br) || in_poly(&tail, fx, fy) {
                        bubble += 1.0;
                        if [&ear_l[..], &ear_r[..], &face[..]].iter().any(|q| in_poly(q, fx, fy)) {
                            wolf += 1.0;
                            if [&eye_l[..], &eye_r[..], &nose[..]].iter().any(|q| in_poly(q, fx, fy)) {
                                hole += 1.0;
                            }
                        }
                    }
                }
            }
            if bg <= 0.0 {
                continue;
            }
            let n = (ss * ss) as f32;
            // slate -> lighter slate vertical gradient
            let t = y as f32 / s;
            let base = [slate[0] + 20.0 * (1.0 - t), slate[1] + 24.0 * (1.0 - t), slate[2] + 30.0 * (1.0 - t)];
            let white = [248.0f32, 250.0, 252.0];
            let mut col = [0.0f32; 3];
            for i in 0..3 {
                // layers: base -> white bubble -> slate wolf -> white eyes/nose
                let mut c = base[i];
                c += (white[i] - c) * (bubble / bg);
                c += (slate[i] - c) * (wolf / bg);
                c += (white[i] - c) * (hole / bg);
                col[i] = c;
            }
            let i = ((y * size + x) * 4) as usize;
            px[i] = col[0] as u8;
            px[i + 1] = col[1] as u8;
            px[i + 2] = col[2] as u8;
            px[i + 3] = (bg / n * 255.0) as u8;
        }
    }
    px
}

/// Tray icon while in voice: a speech bubble holding a mic. White while you're quiet; `level`
/// (0..1, how loud you're talking right now) turns it green and pops it a little. `state`: 1 in
/// voice, 2 muted, 3 deafened (red bubble, slashed mic).
#[allow(dead_code)]
pub fn tray_voice_rgba(size: u32, level: f32, state: u8) -> Vec<u8> {
    let s = size as f32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    let off = state >= 2;
    let lv = if off { 0.0 } else { level.clamp(0.0, 1.0) };
    // colours: idle white, talking Discord green, muted red
    let idle = [0xf2 as f32, 0xf3 as f32, 0xf5 as f32];
    let green = [0x23 as f32, 0xa5 as f32, 0x5a as f32];
    // deafened is a deeper red than muted so the two read differently
    let red = if state == 3 { [0xa1 as f32, 0x2d as f32, 0x2f as f32] } else { [0xda as f32, 0x37 as f32, 0x3c as f32] };
    let bubble_col: [f32; 3] = if off {
        red
    } else if lv > 0.0 {
        // a lighter green at a whisper, full green when loud
        let light = [0x57 as f32, 0xd6 as f32, 0x8d as f32];
        [light[0] + (green[0] - light[0]) * lv, light[1] + (green[1] - light[1]) * lv, light[2] + (green[2] - light[2]) * lv]
    } else {
        idle
    };
    // mic: dark on the white bubble, white on green / red
    let mic_col = if !off && lv <= 0.0 { [0x31 as f32, 0x33 as f32, 0x38 as f32] } else { [255.0f32, 255.0, 255.0] };
    // bubble pops up to ~8% bigger with the voice
    let k = (if size <= 32 { 1.07 } else { 1.0 }) + 0.05 * lv;
    let (cx, cy) = (0.5, 0.45);
    let rbox = |x: f32, y: f32, hx: f32, hy: f32, r: f32| -> f32 {
        let qx = x.abs() - (hx - r);
        let qy = y.abs() - (hy - r);
        (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r
    };
    let tri = |p: (f32, f32), a: (f32, f32), b: (f32, f32), c: (f32, f32)| -> bool {
        let e = |u: (f32, f32), v: (f32, f32)| (v.0 - u.0) * (p.1 - u.1) - (v.1 - u.1) * (p.0 - u.0);
        let (d1, d2, d3) = (e(a, b), e(b, c), e(c, a));
        !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
    };
    let seg = |p: (f32, f32), a: (f32, f32), b: (f32, f32)| -> f32 {
        let (px_, py_) = (p.0 - a.0, p.1 - a.1);
        let (bx, by) = (b.0 - a.0, b.1 - a.1);
        let h = ((px_ * bx + py_ * by) / (bx * bx + by * by)).clamp(0.0, 1.0);
        ((px_ - bx * h).powi(2) + (py_ - by * h).powi(2)).sqrt()
    };
    let ss = 4;
    for y in 0..size {
        for x in 0..size {
            let (mut glow, mut bub, mut mic, mut slash, mut slash_gap) = (0f32, 0f32, 0f32, 0f32, 0f32);
            for sy in 0..ss {
                for sx in 0..ss {
                    let fx = (x as f32 + (sx as f32 + 0.5) / ss as f32) / s;
                    let fy = (y as f32 + (sy as f32 + 0.5) / ss as f32) / s;
                    // bubble space (scaled about its centre)
                    let (bx, by) = ((fx - cx) / k, (fy - cy) / k);
                    let d = rbox(bx, by, 0.42, 0.36, 0.17);
                    let in_tail = tri((bx, by), (-0.30, 0.22), (-0.06, 0.30), (-0.36, 0.50));
                    let inside = d <= 0.0 || in_tail;
                    if inside {
                        bub += 1.0;
                    } else if lv > 0.0 && d < 0.07 && size > 32 {
                        glow += 1.0 - d / 0.07;
                    }
                    if !inside {
                        continue;
                    }
                    // mic glyph, in bubble space
                    let body = rbox(bx, by + 0.06, 0.085, 0.15, 0.085) <= 0.0;
                    let r = ((bx).powi(2) + (by + 0.02).powi(2)).sqrt();
                    let holder = by > -0.02 && (0.15..=0.195).contains(&r);
                    let stem = bx.abs() <= 0.022 && (0.17..=0.25).contains(&by);
                    let base = bx.abs() <= 0.10 && (0.23..=0.27).contains(&by);
                    if body || holder || stem || base {
                        mic += 1.0;
                    }
                    if off {
                        let dl = seg((bx, by), (-0.21, -0.23), (0.21, 0.23));
                        if dl < 0.028 {
                            slash += 1.0;
                        } else if dl < 0.058 {
                            slash_gap += 1.0;
                        }
                    }
                }
            }
            let n = (ss * ss) as f32;
            let (bub, mic, slash, slash_gap, glow) = (bub / n, mic / n, slash / n, slash_gap / n, glow / n);
            let a_glow = glow * 0.55 * lv;
            let alpha = (bub + a_glow * (1.0 - bub)).min(1.0);
            if alpha <= 0.0 {
                continue;
            }
            let mut col = [0f32; 3];
            for i in 0..3 {
                let mut c = green[i];
                c += (bubble_col[i] - c) * (bub / alpha.max(1e-4)).min(1.0);
                // white mic; the slash cuts through it with a bubble-coloured gap
                let mic_vis = (mic - slash_gap).max(0.0);
                c += (mic_col[i] - c) * mic_vis;
                c += (255.0 - c) * slash;
                col[i] = c;
            }
            let i = ((y * size + x) * 4) as usize;
            px[i] = col[0].clamp(0.0, 255.0) as u8;
            px[i + 1] = col[1].clamp(0.0, 255.0) as u8;
            px[i + 2] = col[2].clamp(0.0, 255.0) as u8;
            px[i + 3] = (alpha * 255.0) as u8;
        }
    }
    px
}
