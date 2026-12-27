//! Pure-Rust SDF renderer for the Wandlet magic wand icon (shared by app and installer).

pub fn sd_round_box(px: f32, py: f32, bx: f32, by: f32, radius: f32) -> f32 {
    let qx = px.abs() - bx + radius;
    let qy = py.abs() - by + radius;
    let out_len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out_len + inside - radius
}

pub fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

pub fn sd_sparkle(px: f32, py: f32, radius: f32) -> f32 {
    let ax = px.abs();
    let ay = py.abs();
    // Sharp 4-pointed star formed by intersecting thin diamonds.
    let h_arm = (ax / radius) + (ay / (radius * 0.24)) - 1.0;
    let v_arm = (ay / radius) + (ax / (radius * 0.24)) - 1.0;
    h_arm.min(v_arm) * (radius * 0.22)
}

pub fn sample_wand_pixel(x: f32, y: f32, boost: f32) -> (f32, f32, f32, f32) {
    // Soft shadow under rounded square badge.
    let shadow_d = sd_round_box(x, y - 0.05, 0.72, 0.72, 0.34);
    let shadow_a = ((0.16 - shadow_d) / 0.24).clamp(0.0, 1.0) * 0.32;

    // Main rounded squircle badge.
    let badge_d = sd_round_box(x, y, 0.72, 0.72, 0.34);
    if badge_d > 0.02 {
        return (0.04, 0.04, 0.10, shadow_a);
    }

    let badge_a = ((0.02 - badge_d) / 0.04).clamp(0.0, 1.0);
    // Indigo (#6366F1) to Violet (#8B5CF6) diagonal gradient.
    let t = ((x + y) * 0.38 + 0.5).clamp(0.0, 1.0);
    let mut r = (0.37 + 0.20 * t) * boost;
    let mut g = (0.39 - 0.05 * t) * boost;
    let mut b = (0.95 + 0.02 * t) * boost;

    // Subtle crisp inner highlight border.
    if badge_d > -0.055 {
        let rim = ((badge_d + 0.055) / 0.055).clamp(0.0, 1.0) * 0.26;
        r += (1.0 - r) * rim;
        g += (1.0 - g) * rim;
        b += (1.0 - b) * rim;
    }

    // Diagonal magic wand shaft from (-0.34, 0.34) to (0.14, -0.14).
    let wand_d = sd_segment(x, y, -0.34, 0.34, 0.14, -0.14) - 0.068;
    // Tip highlight section on wand.
    let tip_d = sd_segment(x, y, 0.04, -0.04, 0.16, -0.16) - 0.072;
    // Four-point star sparkle near wand tip (0.28, -0.28).
    let star_main = sd_sparkle(x - 0.28, y + 0.28, 0.21);
    // Small secondary sparkle (-0.28, -0.24).
    let star_small = sd_sparkle(x + 0.28, y + 0.24, 0.11);
    // Tiny sparkle dot (0.28, 0.22).
    let dot_d = ((x - 0.28).powi(2) + (y - 0.22).powi(2)).sqrt() - 0.055;

    let icon_d = wand_d.min(star_main).min(star_small).min(dot_d);
    if icon_d < 0.025 {
        let icon_a = ((0.025 - icon_d) / 0.045).clamp(0.0, 1.0);
        // Warm golden tint on wand tip and main star.
        let is_gold = star_main < 0.02 || tip_d < 0.015;
        let (ir, ig, ib) = if is_gold {
            (1.0, 0.94, 0.62)
        } else {
            (1.0, 1.0, 1.0)
        };
        r = r * (1.0 - icon_a) + ir * icon_a;
        g = g * (1.0 - icon_a) + ig * icon_a;
        b = b * (1.0 - icon_a) + ib * icon_a;
    }

    (
        r.clamp(0.0, 1.0),
        g.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
        badge_a.max(shadow_a),
    )
}

/// Renders a 4x supersampled antialiased premultiplied-BGRA magic wand badge (`size x size`).
pub fn render_wand_bitmap_bgra_with_scale_boost(size: u32, scale: f32, boost: f32) -> Vec<u8> {
    let s = size.max(16) as usize;
    let mut out = vec![0u8; s * s * 4];
    let samples = 4usize;
    let inv_s = 1.0 / (s as f32);
    let inv_sub = 1.0 / (samples as f32);

    for py in 0..s {
        for px in 0..s {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;

            for sy in 0..samples {
                for sx in 0..samples {
                    let u = ((px as f32 + (sx as f32 + 0.5) * inv_sub) * inv_s) * 2.0 - 1.0;
                    let v = ((py as f32 + (sy as f32 + 0.5) * inv_sub) * inv_s) * 2.0 - 1.0;
                    let (r, g, b, a) = sample_wand_pixel(u / scale, v / scale, boost);
                    acc_r += r * a;
                    acc_g += g * a;
                    acc_b += b * a;
                    acc_a += a;
                }
            }

            let norm = 1.0 / ((samples * samples) as f32);
            let idx = (py * s + px) * 4;
            out[idx] = (acc_b * norm * 255.0).clamp(0.0, 255.0) as u8;
            out[idx + 1] = (acc_g * norm * 255.0).clamp(0.0, 255.0) as u8;
            out[idx + 2] = (acc_r * norm * 255.0).clamp(0.0, 255.0) as u8;
            out[idx + 3] = (acc_a * norm * 255.0).clamp(0.0, 255.0) as u8;
        }
    }

    out
}
