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
