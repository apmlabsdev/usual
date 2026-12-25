//! The icon, drawn in code: a dashed "usual" line and a bar that rises above it.

/// RGBA, `size` x `size`. `dot` adds the "worth a look" mark.
#[allow(dead_code)] // build.rs uses only `ico`
pub fn rgba(size: u32, dot: bool) -> Vec<u8> {
    let s = size as f32;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            // 3 x 3 samples per pixel for soft edges.
            let mut sum = [0f32; 4];
            for i in 0..9 {
                let u = (x as f32 + (i % 3) as f32 / 3.0 + 1.0 / 6.0) / s;
                let v = (y as f32 + (i / 3) as f32 / 3.0 + 1.0 / 6.0) / s;
                if let Some(c) = color(u, v, dot) {
                    (0..3).for_each(|k| sum[k] += c[k] as f32);
                    sum[3] += 1.0;
                }
            }
            let n = sum[3].max(1.0);
            out.extend([(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, (sum[3] / 9.0 * 255.0) as u8]);
        }
    }
    out
}

fn color(u: f32, v: f32, dot: bool) -> Option<[u8; 3]> {
    if dot {
        let d = ((u - 0.80).powi(2) + (v - 0.20).powi(2)).sqrt();
        if d < 0.17 {
            return Some([251, 191, 36]);
        }
        if d < 0.23 {
            return None;
        }
    }
    let r = 0.22;
    let (qx, qy) = ((u - 0.5).abs() - (0.48 - r), (v - 0.5).abs() - (0.48 - r));
    if (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) > r {
        return None;
    }
    let bar = |x0: f32, top: f32| u >= x0 && u < x0 + 0.15 && v >= top && v < 0.80;
    if bar(0.42, 0.22) {
        return Some([167, 139, 250]);
    }
    if bar(0.19, 0.56) || bar(0.65, 0.56) {
        return Some([161, 161, 170]);
    }
    Some([24, 24, 27])
}

/// A Windows `.ico` file with these sizes.
#[allow(dead_code)] // the program itself uses only `rgba`
pub fn ico(sizes: &[u32]) -> Vec<u8> {
    let mut head = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut data: Vec<u8> = Vec::new();
    for &n in sizes {
        let px = rgba(n, false);
        let start = data.len();
        for v in [40, n, n * 2, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
            data.extend(v.to_le_bytes());
        }
        for y in (0..n).rev() {
            for x in 0..n {
                let i = ((y * n + x) * 4) as usize;
                data.extend([px[i + 2], px[i + 1], px[i], px[i + 3]]);
            }
        }
        data.resize(data.len() + (n.div_ceil(32) * 4 * n) as usize, 0);
        head.extend([n as u8, n as u8, 0, 0, 1, 0, 32, 0]);
        head.extend(((data.len() - start) as u32).to_le_bytes());
        head.extend((6 + 16 * sizes.len() as u32 + start as u32).to_le_bytes());
    }
    head.extend(data);
    head
}
