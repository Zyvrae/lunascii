//! plasma: the old demo-scene effect. Four sine fields, one a set of rings
//! round a wandering centre, summed and read as soft blobs of density.

use super::Look;
use crate::glyphs::indices;
use crate::grid::{Cell, Grid};
use crate::rng::{bayer, hsv};
use std::f32::consts::PI;

const RAMP: &str = ".,-~:;=+*#%@";
const P: f32 = 30.0;
const GAIN: f32 = 0.32;

pub struct Plasma {
    xs: Vec<f32>,
    ys: Vec<f32>,
    ramp: Vec<u8>,
}

impl Plasma {
    pub fn new(cols: usize, rows: usize) -> Plasma {
        // Coordinates in the original's 64-column units, so blobs keep their
        // size relative to the screen.
        let s = 64.0 / cols.max(1) as f32;
        let xs = (0..cols).map(|c| (c as f32 + 0.5 - cols as f32 / 2.0) * s).collect();
        let ys = (0..rows).map(|r| (r as f32 + 0.5 - rows as f32 / 2.0) * 2.0 * s).collect();
        Plasma { xs, ys, ramp: indices(RAMP) }
    }
}

impl Look for Plasma {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        let a = 2.0 * PI / P * t;
        let (ca, sa) = (a.cos(), a.sin());
        let (cx, cy) = (14.0 * a.sin(), 9.0 * (2.0 * a).cos());
        let n = self.ramp.len();
        let cols = self.xs.len();
        for (r, &y) in self.ys.iter().enumerate() {
            let vy = (y * 0.13 - 2.0 * a).sin();
            for (c, &x) in self.xs.iter().enumerate() {
                let mut v = (x * 0.11 + 3.0 * a).sin() + vy;
                v += ((x * ca + y * sa) * 0.09 + 4.0 * a).sin();
                v += (((x - cx).hypot(y - cy)) * 0.17 - 5.0 * a).sin();
                let u = v * GAIN + a / PI;
                let k = (u - 2.0 * (u / 2.0 + 0.5).floor()).abs();
                let i = ((k * n as f32 + (bayer(c, r) - 0.5) * 0.9).max(0.0) as usize).min(n - 1);
                let rgb = hsv(0.55 + v * 0.09 + a / (2.0 * PI), 0.72, 0.72 + 0.28 * k);
                grid.cells[r * cols + c] = Cell::new(self.ramp[i], rgb);
            }
        }
    }
    fn fps(&self) -> f32 {
        24.0
    }
}
