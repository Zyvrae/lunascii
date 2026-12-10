//! aurora: a curtain of light over a spruce treeline at night. Its lower hem
//! is brightest and ripples; streaks rise from it and fade out below a clear
//! sky of stars, and light drifts along it in slow surges.

use super::Look;
use crate::glyphs::{g, indices};
use crate::grid::{Cell, Grid};
use crate::rng::{ease, mix, noise, Mulberry};
use std::f32::consts::TAU;

const RAMP: &str = " .:!|I";
const TREE: [u8; 3] = [14, 30, 34];
const HEM_COLOUR: [u8; 3] = [90, 255, 150];
const TOP_COLOUR: [u8; 3] = [170, 90, 255];

struct Star {
    k: usize,
    bright: bool,
    rate: f32,
    ph: f32,
}

pub struct Aurora {
    cols: usize,
    rows: usize,
    s: f32,
    hem: f32,
    land: Vec<Option<u8>>,
    stars: Vec<Star>,
    field: Vec<f32>,
    lift: Vec<f32>,
    ramp: Vec<u8>,
}

impl Aurora {
    pub fn new(cols: usize, rows: usize) -> Aurora {
        // The original is 20 rows tall; scale every length in rows by s.
        let s = (rows as f32 / 20.0).max(0.4);
        let hem = rows as f32 * 0.6;
        let ridge = ((rows as f32 * 0.9) as usize).min(rows.saturating_sub(1));
        let mut rand = Mulberry::new(5);
        let mut land: Vec<Option<u8>> = vec![None; cols * rows];
        for c in 0..cols {
            land[c + ridge * cols] = Some(if (c as f32 * 0.13 / s + 1.0).sin() > 0.3 { g('█') } else { g('▄') });
            for r in ridge + 1..rows {
                land[c + r * cols] = Some(g('█'));
            }
        }
        let mut x = 1 + (rand.next_f32() * 2.0) as i32;
        while x < cols as i32 - 1 {
            let tall0 = 2 + (rand.next_f32() * 2.2 + rand.next_f32() * rand.next_f32() * 2.5) as i32;
            let tall = ((tall0 as f32 * s).round() as i32).max(2);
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
            x += 2 + 2 * (tall >> 1) + 1 + (rand.next_f32() * 3.0 * s) as i32;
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
        Aurora { cols, rows, s, hem, land, stars, field: vec![0.0; cols * rows], lift: vec![0.0; cols * rows], ramp: indices(RAMP) }
    }
}

impl Look for Aurora {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        let (cols, rows, s) = (self.cols, self.rows, self.s);
        for c in 0..cols {
            let x = (c as f32 + 0.5) / s;
            let y0 = self.hem + s * (1.2 * (x * 0.12 + t * 0.35).sin() + 0.55 * (x * 0.31 - t * 0.7 + 1.0).sin());
            let slope = 1.2 * 0.12 * (x * 0.12 + t * 0.35).cos() + 0.55 * 0.31 * (x * 0.31 - t * 0.7 + 1.0).cos();
            let lit = (0.62 + 0.4 * ease(noise(x * 0.07 - t * 0.25, 3.3))) * (1.0 + 0.9 * (slope.abs() * 2.0).min(1.0));
            let ray = ease(((noise(x * 0.9 - t * 1.4, 7.0 + t * 0.3) - 0.3) / 0.45).clamp(0.0, 1.0));
            let height = s * (1.5 + 6.5 * ray * (0.6 + 0.6 * noise(x * 0.12 + t * 0.15, 11.0)));
            for r in 0..rows {
                let d = y0 - (r as f32 + 0.5);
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
        for k in 0..cols * rows {
            grid.cells[k] = if let Some(gl) = self.land[k] {
                Cell::new(gl, TREE)
            } else {
                let b = self.field[k] - 0.12;
                if b > 0.0 {
                    let i = (1 + (b * 5.0) as usize).min(self.ramp.len() - 1);
                    let col = mix(HEM_COLOUR, TOP_COLOUR, self.lift[k]);
                    Cell::new(self.ramp[i], mix([40, 110, 90], col, (0.6 + b).min(1.0)))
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
