//! Glyph rasterisation. Letters come from the bundled JetBrains Mono; block,
//! shade and box-drawing glyphs are drawn procedurally so they tile seamlessly
//! whatever the cell's aspect. Each glyph is rasterised once per cell size
//! into an 8-bit coverage mask.

use crate::glyphs;
use ab_glyph::{Font, FontRef, PxScale};
use std::sync::OnceLock;

pub static FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf");

pub fn font() -> &'static FontRef<'static> {
    static F: OnceLock<FontRef<'static>> = OnceLock::new();
    F.get_or_init(|| FontRef::try_from_slice(FONT_BYTES).expect("bundled font parses"))
}

/// Coverage masks for every glyph at one box size, rasterised on first use.
pub struct Atlas {
    pub w: u32,
    pub h: u32,
    masks: Vec<Option<Box<[u8]>>>,
}

impl Atlas {
    /// An atlas for `w × h` boxes. Sizes below 1 are raised to 1, so a
    /// degenerate cell still gets a (tiny) mask instead of an empty one.
    pub fn new(w: u32, h: u32) -> Atlas {
        Atlas { w: w.max(1), h: h.max(1), masks: vec![None; glyphs::count()] }
    }

    pub fn mask(&mut self, g: u8) -> &[u8] {
        let (w, h) = (self.w, self.h);
        let slot = &mut self.masks[g as usize % glyphs::count()];
        slot.get_or_insert_with(|| rasterise(glyphs::char_of(g), w, h).into_boxed_slice())
    }
}

/// Font metrics in em: the highest top and lowest bottom over the glyphs
/// lunascii draws, and the advance width.
fn metrics() -> (f32, f32, f32) {
    static M: OnceLock<(f32, f32, f32)> = OnceLock::new();
    *M.get_or_init(|| {
        let f = font();
        let em = f.units_per_em().unwrap_or(1000.0);
        let (mut top, mut bottom) = (0.0f32, 0.0f32);
        for c in ' '..='~' {
            if let Some(b) = f.outline(f.glyph_id(c)).map(|o| o.bounds) {
                // Unscaled outlines are y-up.
                top = top.max(b.max.y);
                bottom = bottom.min(b.min.y);
            }
        }
        (top / em, bottom / em, f.h_advance_unscaled(f.glyph_id('M')) / em)
    })
}

/// Rasterises one character into a w×h coverage mask.
pub fn rasterise(ch: char, w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.max(1), h.max(1));
    let mut m = vec![0u8; (w as usize) * (h as usize)];
    if ch == ' ' {
        return m;
    }
    if procedural(ch, w, h, &mut m) {
        return m;
    }
    let font = font();
    let id = font.glyph_id(ch);
    let (top, bottom, adv) = metrics();
    // Fill the cell: the advance spans the width and the band from the
    // tallest glyph's top to the deepest descender spans the height. Glyphs
    // come out a little narrower than tall, as in a terminal, but bigger and
    // bolder than a font sized to its full line height.
    let sy = h as f32 * 0.96 / (top - bottom);
    let sx = (w as f32 / adv).min(sy * 1.15);
    let scale = PxScale {
        x: sx * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0),
        y: sy * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0),
    };
    let ox = (w as f32 - adv * sx) / 2.0;
    let baseline = (h as f32 - (top - bottom) * sy) / 2.0 + top * sy;
    let glyph = id.with_scale_and_position(scale, ab_glyph::point(ox, baseline));
    if let Some(og) = font.outline_glyph(glyph) {
        let b = og.px_bounds();
        og.draw(|x, y, c| {
            let (px, py) = (b.min.x as i32 + x as i32, b.min.y as i32 + y as i32);
            if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                let i = (py as u32 * w + px as u32) as usize;
                m[i] = m[i].max((c.clamp(0.0, 1.0) * 255.0) as u8);
            }
        });
    }
    m
}

/// Fills the rectangle [x0, x1) × [y0, y1) of a `w`-wide mask, clipped to
/// the mask: coordinates may be negative or past the edge (tiny cells).
fn fill(m: &mut [u8], w: u32, x0: i64, y0: i64, x1: i64, y1: i64, v: u8) {
    let w = w as i64;
    let h = m.len() as i64 / w.max(1);
    let (x0, x1) = (x0.clamp(0, w), x1.clamp(0, w));
    let (y0, y1) = (y0.clamp(0, h), y1.clamp(0, h));
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) as usize;
            m[i] = m[i].max(v);
        }
    }
}

/// Draws block, shade and box glyphs. Returns false for anything else.
fn procedural(ch: char, w: u32, h: u32, m: &mut [u8]) -> bool {
    // Signed from here on: offsets around the centre may go below zero in
    // tiny cells, and `fill` clips them.
    let (wi, hi) = (w as i64, h as i64);
    let (hw, hh) = (wi / 2, hi / 2);
    let quad = |m: &mut [u8], bits: u8| {
        if bits & 1 != 0 {
            fill(m, w, 0, 0, hw, hh, 255)
        }
        if bits & 2 != 0 {
            fill(m, w, hw, 0, wi, hh, 255)
        }
        if bits & 4 != 0 {
            fill(m, w, 0, hh, hw, hi, 255)
        }
        if bits & 8 != 0 {
            fill(m, w, hw, hh, wi, hi, 255)
        }
    };
    match ch {
        '█' => fill(m, w, 0, 0, wi, hi, 255),
        '▀' => fill(m, w, 0, 0, wi, hh, 255),
        '▄' => fill(m, w, 0, hh, wi, hi, 255),
        '▌' => fill(m, w, 0, 0, hw, hi, 255),
        '▐' => fill(m, w, hw, 0, wi, hi, 255),
        '░' | '▒' | '▓' => {
            // A fine dither, like a terminal's shade blocks.
            let on = match ch {
                '░' => 1,
                '▒' => 2,
                _ => 3,
            };
            for y in 0..h {
                for x in 0..w {
                    let k = ((x & 1) + 2 * (y & 1)) as u8; // 2x2 Bayer
                    let order = [0u8, 2, 3, 1][k as usize];
                    let v = if order < on { 255 } else { 40 };
                    m[(y * w + x) as usize] = v;
                }
            }
        }
        '▘' => quad(m, 1),
        '▝' => quad(m, 2),
        '▖' => quad(m, 4),
        '▗' => quad(m, 8),
        '▚' => quad(m, 9),
        '▞' => quad(m, 6),
        '▙' => quad(m, 13),
        '▛' => quad(m, 7),
        '▜' => quad(m, 11),
        '▟' => quad(m, 14),
        '─' | '│' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '┬' | '┴' | '┼' => {
            // arms: left, right, up, down
            let arms = match ch {
                '─' => (1, 1, 0, 0),
                '│' => (0, 0, 1, 1),
                '┌' => (0, 1, 0, 1),
                '┐' => (1, 0, 0, 1),
                '└' => (0, 1, 1, 0),
                '┘' => (1, 0, 1, 0),
                '├' => (0, 1, 1, 1),
                '┤' => (1, 0, 1, 1),
                '┬' => (1, 1, 0, 1),
                '┴' => (1, 1, 1, 0),
                _ => (1, 1, 1, 1),
            };
            let t = (wi / 8).max(1);
            let (x0, x1) = (hw - t / 2, hw - t / 2 + t);
            let (y0, y1) = (hh - t / 2, hh - t / 2 + t);
            if arms.0 == 1 {
                fill(m, w, 0, y0, x1, y1, 255)
            }
            if arms.1 == 1 {
                fill(m, w, x0, y0, wi, y1, 255)
            }
            if arms.2 == 1 {
                fill(m, w, x0, 0, x1, y1, 255)
            }
            if arms.3 == 1 {
                fill(m, w, x0, y0, x1, hi, 255)
            }
        }
        '═' | '║' => {
            let t = (wi / 10).max(1);
            let gap = (wi / 5).max(2);
            if ch == '═' {
                fill(m, w, 0, hh - gap / 2 - t, wi, hh - gap / 2, 255);
                fill(m, w, 0, hh + gap / 2, wi, hh + gap / 2 + t, 255);
            } else {
                fill(m, w, hw - gap / 2 - t, 0, hw - gap / 2, hi, 255);
                fill(m, w, hw + gap / 2, 0, hw + gap / 2 + t, hi, 255);
            }
        }
        '╭' | '╮' | '╯' | '╰' | '╱' | '╲' => {
            let t = (w as f32 / 8.0).max(1.0);
            let (cx, cy) = (hw as f32 + 0.5, hh as f32 + 0.5);
            let r = cx.min(cy);
            for y in 0..h {
                for x in 0..w {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let d = match ch {
                        '╱' => ((px / w as f32) + (py / h as f32) - 1.0).abs() * (w.min(h) as f32) * 0.9,
                        '╲' => ((px / w as f32) - (py / h as f32)).abs() * (w.min(h) as f32) * 0.9,
                        _ => {
                            // quarter arc joining two arms of the cell's centre lines
                            let (sx, sy) = match ch {
                                '╭' => (1.0, 1.0),
                                '╮' => (-1.0, 1.0),
                                '╯' => (-1.0, -1.0),
                                _ => (1.0, -1.0),
                            };
                            let (ax, ay) = (cx + sx * r, cy + sy * r); // arc centre
                            let (dx, dy) = (px - ax, py - ay);
                            if dx * sx <= 0.0 && dy * sy <= 0.0 {
                                ((dx * dx + dy * dy).sqrt() - r).abs()
                            } else if dx * sx > 0.0 && dy * sy <= 0.0 {
                                // straight arm along the cell's centre row
                                if (py - cy).abs() < t && dy * sy <= -r + t {
                                    (py - cy).abs()
                                } else {
                                    f32::MAX
                                }
                            } else if dy * sy > 0.0 && dx * sx <= 0.0 {
                                if (px - cx).abs() < t && dx * sx <= -r + t {
                                    (px - cx).abs()
                                } else {
                                    f32::MAX
                                }
                            } else {
                                f32::MAX
                            }
                        }
                    };
                    let cov = (t / 2.0 + 0.5 - d).clamp(0.0, 1.0);
                    m[(y * w + x) as usize] = (cov * 255.0) as u8;
                }
            }
        }
        _ => return false,
    }
    true
}

/// How much of a cell each glyph inks, in [0, 1], measured once at 10×20.
pub fn density() -> &'static [f32] {
    static D: OnceLock<Vec<f32>> = OnceLock::new();
    D.get_or_init(|| {
        (0..glyphs::count() as u8)
            .map(|g| {
                let m = rasterise(glyphs::char_of(g), 10, 20);
                m.iter().map(|&v| v as f32).sum::<f32>() / (255.0 * m.len() as f32)
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn letters_and_blocks_rasterise() {
        let at = rasterise('@', 10, 20);
        assert!(at.iter().filter(|&&v| v > 128).count() > 20);
        let sp = rasterise(' ', 10, 20);
        assert!(sp.iter().all(|&v| v == 0));
        let full = rasterise('█', 9, 17);
        assert!(full.iter().all(|&v| v == 255));
        let top = rasterise('▀', 10, 20);
        assert_eq!(top[0], 255);
        assert_eq!(top[19 * 10], 0);
        for ch in "╭╮╯╰╱╲─│┼═║░▒▓▙▟".chars() {
            assert!(rasterise(ch, 10, 20).iter().any(|&v| v > 0), "{ch} is empty");
        }
    }
    #[test]
    fn every_glyph_rasterises_at_any_size_even_degenerate() {
        // 1x1 used to underflow in the double-line glyphs (hh - gap/2 - t).
        for (w, h) in [(0, 0), (1, 1), (1, 2), (2, 1), (2, 3), (3, 6), (4, 3), (5, 10), (7, 15), (6, 12), (12, 24)] {
            let mut a = Atlas::new(w, h);
            for g in 0..glyphs::count() as u8 {
                assert_eq!(a.mask(g).len(), (w.max(1) * h.max(1)) as usize, "{:?} at {w}x{h}", glyphs::char_of(g));
            }
        }
    }
    #[test]
    fn density_orders_the_default_ramp_roughly() {
        let d = density();
        let r = crate::glyphs::indices(crate::glyphs::DEFAULT_RAMP);
        assert_eq!(d[r[0] as usize], 0.0);
        assert!(d[r[1] as usize] < d[*r.last().unwrap() as usize]);
        assert!(d[crate::glyphs::g('█') as usize] > 0.99);
    }
}
