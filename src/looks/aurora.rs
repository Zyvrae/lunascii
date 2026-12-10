//! aurora: a curtain of light over a spruce treeline at night. Its lower hem
//! is brightest and ripples; streaks rise from it and fade out below a clear
//! sky of stars, and light drifts along it in slow surges.

use super::Look;
use crate::glyphs::{g, indices};
use crate::grid::{Cell, Grid};
use crate::rng::{bayer, ease, mix, noise, Mulberry};
use std::f32::consts::TAU;

const RAMP: &str = " .:!|I";
const TREE: [u8; 3] = [14, 30, 34];
const HEM_COLOUR: [u8; 3] = [80, 255, 160];
const TOP_COLOUR: [u8; 3] = [190, 100, 255];

struct Star {
    k: usize,
    bright: bool,
    rate: f32,
    ph: f32,
}

pub struct Aurora {
    cols: usize,
    rows: usize,
    /// Rows per original row (the original is 20 rows tall).
    s: f32,
    /// Columns per original column (64 wide): stretches the slow folds only.
    sx: f32,
    hem: f32,
    land: Vec<Option<u8>>,
    stars: Vec<Star>,
    field: Vec<f32>,
    lift: Vec<f32>,
    ramp: Vec<u8>,
}

impl Aurora {
    pub fn new(cols: usize, rows: usize) -> Aurora {
        // The original is 64x20 cells. Vertical lengths scale with the
        // screen's rows; the hem's folds with its columns. Rays and trees
        // keep (close to) their size in cells, as in the original, so a big
        // screen shows more, finer streaks rather than the same few blown up.
        let s = (rows as f32 / 20.0).max(0.4);
        let sx = (cols as f32 / 64.0).max(0.5);
        let ts = (s * 0.5).max(1.0);
        let hem = rows as f32 * 0.6;
        let ridge = ((rows as f32 * 0.9) as usize).min(rows.saturating_sub(1));
        let mut rand = Mulberry::new(5);
        let mut land: Vec<Option<u8>> = vec![None; cols * rows];
        for c in 0..cols {
            land[c + ridge * cols] = Some(if (c as f32 * 0.13 / ts + 1.0).sin() > 0.3 { g('█') } else { g('▄') });
            for r in ridge + 1..rows {
                land[c + r * cols] = Some(g('█'));
            }
        }
        let mut x = 1 + (rand.next_f32() * 2.0) as i32;
        while x < cols as i32 - 1 {
            let tall0 = 2 + (rand.next_f32() * 2.2 + rand.next_f32() * rand.next_f32() * 2.5) as i32;
            let tall = ((tall0 as f32 * ts).round() as i32).max(2);
            for k in 0..tall {
                let r = ridge as i32 - tall + k;
                if r < 0 {
                    continue;
                }
                let half = 1 + (k >> 1);
                for c in x - half + 1..=x + half {
                    if c < 0 || c >= cols as i32 {
                        continue;
                    }
                    let (left, right) = (c == x - half + 1, c == x + half);
                    let ch = if left {
                        if k & 1 == 1 {
                            '▟'
                        } else {
                            '▗'
                        }
                    } else if right {
                        if k & 1 == 1 {
                            '▙'
                        } else {
                            '▖'
                        }
                    } else {
                        '█'
                    };
                    land[c as usize + r as usize * cols] = Some(g(ch));
                }
            }
            for c in x - (tall >> 1)..=x + 1 + (tall >> 1) {
                if c >= 0 && c < cols as i32 {
                    land[c as usize + ridge * cols] = Some(g('█'));
                }
            }
            x += 2 + 2 * (tall >> 1) + 1 + (rand.next_f32() * 3.0 * ts) as i32;
        }
        let want = ((40.0 * (cols * rows) as f32 / (64.0 * 20.0)) as usize).max(4);
        let mut stars = Vec::with_capacity(want);
        while stars.len() < want {
            let c = (rand.next_f32() * cols as f32) as usize;
            let r = (rand.next_f32() * rand.next_f32() * (hem + 2.0 * s)) as usize;
            let (bright, rate, ph) = (rand.next_f32() < 0.2, 0.3 + rand.next_f32() * 1.1, rand.next_f32() * TAU);
            if r < rows && c < cols {
                stars.push(Star { k: c + r * cols, bright, rate, ph });
            }
        }
        Aurora { cols, rows, s, sx, hem, land, stars, field: vec![0.0; cols * rows], lift: vec![0.0; cols * rows], ramp: indices(RAMP) }
    }
}

impl Look for Aurora {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        let (cols, rows, s, sx) = (self.cols, self.rows, self.s, self.sx);
        let rw = sx.sqrt();
        for c in 0..cols {
            let x = c as f32 + 0.5;
            let xf = x / sx; // in original columns
                             // The hem: a slow fold and a quicker ripple running along it.
            let y0 = self.hem + s * (1.2 * (xf * 0.12 + t * 0.35).sin() + 0.55 * (xf * 0.31 - t * 0.7 + 1.0).sin());
            let slope = 1.2 * 0.12 * (xf * 0.12 + t * 0.35).cos() + 0.55 * 0.31 * (xf * 0.31 - t * 0.7 + 1.0).cos();
            // Light surges along the curtain and gathers where a fold is seen edge on.
            let lit = (0.62 + 0.4 * ease(noise(xf * 0.07 - t * 0.25, 3.3))) * (1.0 + 0.9 * (slope.abs() * 2.0).min(1.0));
            // Streaks stand on the hem, sliding along it, each fading as it rises.
            let ray = ease(((noise(x / rw * 0.9 - t * 1.4, 7.0 + t * 0.3) - 0.3) / 0.45).clamp(0.0, 1.0));
            let height = s * (1.5 + 6.5 * ray * (0.6 + 0.6 * noise(xf * 0.12 + t * 0.15, 11.0)));
            for r in 0..rows {
                let d = y0 - (r as f32 + 0.5); // rows above the hem
                let hem = (-((d.abs() - 0.5 * s).max(0.0) / (if d > 0.0 { 0.6 } else { 0.35 } * s)).powi(2)).exp();
                let v = hem.max(if d >= 0.0 {
                    (0.3 + 0.7 * ray) * (1.0 - d / height).max(0.0).powf(1.4)
                } else {
                    (d / (1.5 * s)).exp() * (0.4 + 0.4 * ray)
                });
                self.field[c + r * cols] = lit * v;
                self.lift[c + r * cols] = (d / (8.0 * s)).clamp(0.0, 1.0);
            }
        }
        let top = self.ramp.len() - 1;
        for k in 0..cols * rows {
            grid.cells[k] = if let Some(gl) = self.land[k] {
                Cell::new(gl, TREE)
            } else {
                // A light ordered dither keeps soft gradients from banding
                // into rows of one glyph.
                let b = self.field[k] - 0.12 + (bayer(k % cols, k / cols) - 0.5) * 0.12;
                if b > 0.0 {
                    let i = (1 + (b * 5.0) as usize).min(top);
                    let col = mix(HEM_COLOUR, TOP_COLOUR, self.lift[k]);
                    let v = 0.62 + 0.38 * (b * 1.4).min(1.0);
                    Cell::new(self.ramp[i], [(col[0] as f32 * v) as u8, (col[1] as f32 * v) as u8, (col[2] as f32 * v) as u8])
                } else {
                    Cell::BLANK
                }
            };
        }
        for st in &self.stars {
            if grid.cells[st.k].g != 0 {
                continue;
            }
            let tw = (t * st.rate * TAU + st.ph).sin();
            grid.cells[st.k] = if st.bright {
                Cell::new(g(if tw > 0.3 { '+' } else { '*' }), [235, 240, 255])
            } else if tw > -0.6 {
                Cell::new(g('.'), [150, 160, 200])
            } else {
                Cell::BLANK
            };
        }
    }
    fn fps(&self) -> f32 {
        20.0
    }
}
