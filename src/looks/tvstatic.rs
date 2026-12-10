//! tv static: snow with a hum bar rolling through it. The dial clicks over, a
//! test card rolls into place and holds, then is lost. This is the original's
//! screen-only variant (no drawn TV set), filling the whole wallpaper.

use super::Look;
use crate::glyphs::{g, indices};
use crate::grid::{Cell, Grid};
use crate::rng::{hash3 as hash, smooth};

const RAMP: &str = " .:+░▒▓█";
const LOOP: f32 = 10.0;
const BARS: [u8; 7] = [7, 6, 5, 4, 3, 2, 1];
const BAR_RGB: [[u8; 3]; 7] =
    [[200, 200, 200], [210, 210, 40], [40, 210, 210], [40, 210, 40], [210, 40, 210], [210, 40, 40], [40, 40, 220]];
const CASTLE: [u8; 7] = [1, 0, 3, 0, 5, 0, 7];
const BOTTOM: [(f32, u8); 8] = [(0.17, 5), (0.34, 7), (0.51, 3), (0.68, 0), (0.73, 1), (0.78, 0), (0.83, 2), (1.0, 0)];
const SNOW: [f32; 7] = [0.36, 0.48, 0.6, 0.7, 0.8, 0.9, 0.98];
const FPS: f32 = 20.0;

#[derive(Clone, Copy)]
enum Card {
    Level(u8, [u8; 3]),
    Line(u8),
}

fn draw_card(sw: usize, sh: usize) -> Vec<Vec<Card>> {
    let mut card: Vec<Vec<Card>> = (0..sh)
        .map(|r| {
            (0..sw)
                .map(|c| {
                    let (u, v) = ((c as f32 + 0.5) / sw as f32, (r as f32 + 0.5) / sh as f32);
                    let bar = ((u * 7.0) as usize).min(6);
                    if v < 0.67 {
                        Card::Level(BARS[bar], BAR_RGB[bar])
                    } else if v < 0.75 {
                        Card::Level(CASTLE[bar], BAR_RGB[6 - bar])
                    } else {
                        let lv = BOTTOM.iter().find(|(end, _)| u < *end).map_or(0, |b| b.1);
                        Card::Level(lv, [190, 190, 190])
                    }
                })
                .collect()
        })
        .collect();
    let line = |ch: char| Card::Line(g(ch));
    let rr = (sh as f32 * 0.43).min(sw as f32 * 0.22) * 2.0;
    let (cx, cy) = (sw as f32 / 2.0, sh as f32 / 2.0);
    let span: Vec<Option<(i32, i32)>> = (0..sh)
        .map(|r| {
            let y = (r as f32 + 0.5 - cy) * 2.0;
            let w = rr * rr - y * y;
            if w < 0.0 {
                None
            } else {
                Some(((cx - w.sqrt() - 0.5).ceil() as i32, (cx + w.sqrt() - 0.5).floor() as i32))
            }
        })
        .collect();
    let (mid, mc) = (sh / 2, (sw / 2) as i32);
    let set = |card: &mut Vec<Vec<Card>>, r: usize, c: i32, v: Card| {
        if c >= 0 && (c as usize) < sw {
            card[r][c as usize] = v;
        }
    };
    for r in 0..sh {
        let Some((a, b)) = span[r] else { continue };
        let up = r < mid;
        let near = if up {
            if r > 0 {
                span[r - 1]
            } else {
                None
            }
        } else {
            span.get(r + 1).copied().flatten()
        };
        let (na, nb) = near.unwrap_or((mc + 1, mc - 1));
        for c in a..=b {
            if (c > a && c < na && c < nb) || (c < b && c > nb && c > na) {
                set(&mut card, r, c, line('─'));
            }
        }
        if a < na {
            set(&mut card, r, a, line(if up { '╭' } else { '╰' }));
            set(&mut card, r, na, line(if up { '╯' } else { '╮' }));
            set(&mut card, r, b, line(if up { '╮' } else { '╯' }));
            set(&mut card, r, nb, line(if up { '╰' } else { '╭' }));
        } else {
            set(&mut card, r, a, line('│'));
            set(&mut card, r, b, line('│'));
        }
        if near.is_none() {
            for c in a + 1..b {
                set(&mut card, r, c, line('─'));
            }
        }
    }
    if let Some((a, b)) = span[mid] {
        for c in a + 1..b {
            set(&mut card, mid, c, line('─'));
        }
        for (r, s) in span.iter().enumerate() {
            if s.is_some() {
                set(&mut card, r, mc, line('│'));
            }
        }
        set(&mut card, mid, a, line('├'));
        set(&mut card, mid, b, line('┤'));
        set(&mut card, mid, mc, line('┼'));
        if let Some(top) = span.iter().position(|s| s.is_some()) {
            set(&mut card, top, mc, line('┬'));
        }
        if let Some(bot) = span.iter().rposition(|s| s.is_some()) {
            set(&mut card, bot, mc, line('┴'));
        }
    }
    card
}

pub struct TvStatic {
    cols: usize,
    rows: usize,
    card: Vec<Vec<Card>>,
    ramp: Vec<u8>,
}

impl TvStatic {
    pub fn new(cols: usize, rows: usize) -> TvStatic {
        TvStatic { cols, rows, card: draw_card(cols, rows), ramp: indices(RAMP) }
    }
}

impl Look for TvStatic {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        let (sw, sh) = (self.cols, self.rows);
        let n = (self.ramp.len() - 1) as i32;
        let u = t.rem_euclid(LOOP);
        let k = (t * FPS).floor() as i32;
        let lock = smooth(1.6, 3.4, u) * (1.0 - smooth(6.6, 7.8, u));
        let snow = 1.0 - 0.97 * lock;
        let roll = (1.0 - lock).powi(2) * (sh as f32 + 2.0) * 2.5;
        let tear = (1.0 - lock) * 9.0 * (sw as f32 / 39.0).max(1.0);
        let hum_w = 2.2 * (sh as f32 / 15.0).max(1.0);
        let hum = ((u / LOOP + 0.45) % 1.0) * (sh as f32 + 6.0) - 3.0;
        for r in 0..sh {
            let dim = 1.0 - 0.45 * (-((r as f32 - hum) / hum_w).powi(2)).exp();
            let line = 0.9 + 0.2 * hash(k, r as i32, 9);
            let shift = (tear * (r as f32 * 0.8 + u * 9.0).sin() * hash(k >> 2, r as i32, 3)).round() as i32;
            let pr = ((r as f32 + roll) % (sh as f32 + 2.0)).floor() as usize;
            let mut prev = hash(k, r as i32, 1);
            for c in 0..sw {
                let id = (r * 97 + c) as i32;
                let nz = hash(k, id, 2);
                prev = 0.6 * nz + 0.4 * prev;
                let noisy = hash(k, id, 5) < snow;
                let cell = if noisy && hash(k, id, 6) >= lock.powi(6) {
                    let v = prev * line * dim;
                    let level = SNOW.iter().take_while(|&&s| v > s).count();
                    let grey = (110.0 + 140.0 * v.min(1.0)) as u8;
                    Cell::new(self.ramp[level], [grey, grey, grey.saturating_add(8)])
                } else {
                    let pc = (c as i32 + shift).rem_euclid(sw as i32) as usize;
                    match if pr < sh { self.card[pr][pc] } else { Card::Level(0, [0, 0, 0]) } {
                        Card::Level(x, rgb) => {
                            let x = if noisy { (x as i32 + if nz < 0.5 { -1 } else { 1 }).clamp(0, n) } else { x as i32 };
                            Cell::new(self.ramp[x as usize], rgb)
                        }
                        Card::Line(gl) => Cell::new(gl, [240, 240, 240]),
                    }
                };
                grid.cells[r * sw + c] = cell;
            }
        }
    }
    fn fps(&self) -> f32 {
        FPS
    }
}
