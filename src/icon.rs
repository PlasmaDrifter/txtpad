//! Runtime theme-matched app icon generator for `txtpad` (standalone folded-sheet design).

use eframe::egui::{Color32, IconData};

use crate::themes::{Theme, get_theme};

const ICON_SIZE: usize = 64;
const SUPERSAMPLE: usize = 2;
const VIEWBOX: f32 = 256.0;

#[derive(Clone, Copy)]
struct RgbaF {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl RgbaF {
    const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    fn from_color(c: Color32, opacity: f32) -> Self {
        let a = (f32::from(c.a()) / 255.0) * opacity;
        Self {
            r: f32::from(c.r()) / 255.0,
            g: f32::from(c.g()) / 255.0,
            b: f32::from(c.b()) / 255.0,
            a,
        }
    }

    fn blend_over(self, dst: Self) -> Self {
        let out_a = self.a + dst.a * (1.0 - self.a);
        if out_a <= 1e-6 {
            return Self::TRANSPARENT;
        }
        Self {
            r: (self.r * self.a + dst.r * dst.a * (1.0 - self.a)) / out_a,
            g: (self.g * self.a + dst.g * dst.a * (1.0 - self.a)) / out_a,
            b: (self.b * self.a + dst.b * dst.a * (1.0 - self.a)) / out_a,
            a: out_a,
        }
    }
}

fn sdf_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let denom = vx * vx + vy * vy;
    let t = if denom > 1e-6 {
        ((wx * vx + wy * vy) / denom).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = wx - vx * t;
    let dy = wy - vy * t;
    (dx * dx + dy * dy).sqrt()
}

fn point_in_sheet(px: f32, py: f32) -> bool {
    if !(44.0..=212.0).contains(&px) || !(22.0..=234.0).contains(&py) {
        return false;
    }
    // Cut top-right corner fold: line through (158, 22) and (212, 76).
    !(px > 158.0 && py < 76.0 && (px - 158.0) > (py - 22.0))
}

fn point_in_fold(px: f32, py: f32) -> bool {
    (158.0..=212.0).contains(&px) && (22.0..=76.0).contains(&py) && (px - 158.0) <= (py - 22.0)
}

fn sample_pad_sheet(x: f32, y: f32, theme: Theme) -> RgbaF {
    let mut col = RgbaF::TRANSPARENT;

    // Inner sheet fill (no outer background tile).
    if point_in_sheet(x, y) {
        col = RgbaF::from_color(theme.surface, 1.0).blend_over(col);
    }

    // Crisp sheet outline.
    let edge_dist = [
        sdf_segment(x, y, 44.0, 22.0, 158.0, 22.0),
        sdf_segment(x, y, 158.0, 22.0, 212.0, 76.0),
        sdf_segment(x, y, 212.0, 76.0, 212.0, 234.0),
        sdf_segment(x, y, 212.0, 234.0, 44.0, 234.0),
        sdf_segment(x, y, 44.0, 234.0, 44.0, 22.0),
    ]
    .into_iter()
    .fold(f32::INFINITY, f32::min);
    if edge_dist <= 7.0 {
        col = RgbaF::from_color(theme.text, 1.0).blend_over(col);
    }

    // Accent folded corner triangle.
    if point_in_fold(x, y) {
        col = RgbaF::from_color(theme.accent, 1.0).blend_over(col);
    }

    // Three ruled lines (top accent, middle text, bottom muted).
    if sdf_segment(x, y, 76.0, 108.0, 156.0, 108.0) <= 7.0 {
        col = RgbaF::from_color(theme.accent, 1.0).blend_over(col);
    }
    if sdf_segment(x, y, 76.0, 146.0, 178.0, 146.0) <= 6.0 {
        col = RgbaF::from_color(theme.text, 1.0).blend_over(col);
    }
    if sdf_segment(x, y, 76.0, 182.0, 144.0, 182.0) <= 6.0 {
        col = RgbaF::from_color(theme.muted, 1.0).blend_over(col);
    }

    col
}

/// Generate a crisp `64x64` RGBA window icon matching the given theme key.
pub fn theme_icon_data(theme_key: &str) -> IconData {
    let theme = *get_theme(theme_key);
    let mut rgba = Vec::with_capacity(ICON_SIZE * ICON_SIZE * 4);
    let inv_samples = 1.0 / ((SUPERSAMPLE * SUPERSAMPLE) as f32);
    let step = VIEWBOX / ((ICON_SIZE * SUPERSAMPLE) as f32);

    for py in 0..ICON_SIZE {
        for px in 0..ICON_SIZE {
            let mut r = 0.0_f32;
            let mut g = 0.0_f32;
            let mut b = 0.0_f32;
            let mut a = 0.0_f32;

            for sy in 0..SUPERSAMPLE {
                let y = ((py * SUPERSAMPLE + sy) as f32 + 0.5) * step;
                for sx in 0..SUPERSAMPLE {
                    let x = ((px * SUPERSAMPLE + sx) as f32 + 0.5) * step;
                    let s = sample_pad_sheet(x, y, theme);
                    r += s.r * s.a;
                    g += s.g * s.a;
                    b += s.b * s.a;
                    a += s.a;
                }
            }

            let out_a = (a * inv_samples).clamp(0.0, 1.0);
            let (out_r, out_g, out_b) = if out_a > 1e-6 {
                let norm = inv_samples / out_a;
                (
                    (r * norm).clamp(0.0, 1.0),
                    (g * norm).clamp(0.0, 1.0),
                    (b * norm).clamp(0.0, 1.0),
                )
            } else {
                (0.0, 0.0, 0.0)
            };

            rgba.push((out_r * 255.0).round() as u8);
            rgba.push((out_g * 255.0).round() as u8);
            rgba.push((out_b * 255.0).round() as u8);
            rgba.push((out_a * 255.0).round() as u8);
        }
    }

    IconData {
        rgba,
        width: ICON_SIZE as u32,
        height: ICON_SIZE as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_icon_has_expected_dimensions_and_alpha() {
        let icon = theme_icon_data("gruvbox_dark");
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        // Area outside the sheet stays transparent (no background tile).
        assert_eq!(icon.rgba[3], 0);
        assert_eq!(icon.rgba[(32 * 64 + 4) * 4 + 3], 0);
        // Center pixel inside the sheet is opaque.
        let center_alpha = icon.rgba[(32 * 64 + 32) * 4 + 3];
        assert_eq!(center_alpha, 255);
    }

    #[test]
    fn different_themes_produce_different_icons() {
        let dark = theme_icon_data("gruvbox_dark");
        let nord = theme_icon_data("nord");
        let light = theme_icon_data("light");
        assert_ne!(dark.rgba, nord.rgba);
        assert_ne!(dark.rgba, light.rgba);
    }
}
