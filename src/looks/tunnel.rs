//! tunnel: the demo-scene tunnel. Each cell casts a ray down a tiled tube that
//! bends away out of sight, so the far end swings about, while the tiles wind
//! round it in a slow spiral and fade into the dark.

use super::Look;
use crate::glyphs::indices;
use crate::grid::{Cell, Grid};
use crate::rng::{bayer, mix};
use std::f64::consts::{SQRT_2, TAU};

const RAMP: &str = " .,:;-=+*#%@";
const AROUND: f64 = 10.0;
const ALONG: f64 = 0.55;
const DIM: f64 = 0.35;
const MORTAR: f64 = 0.1;
const GAP: f64 = 0.07;
const SPEED: f64 = 2.4;
const TWIST: f64 = 0.06;
const FOG: f64 = 2.8;
const BEND: f64 = 3.0;
const KEY: f64 = 0.12;
const SHARP: f64 = 0.7;

fn wrap(x: f64) -> f64 {
    x - x.floor()
}
fn wave(x: f64, w: f64) -> f64 {
    (2.0 * ((wrap((x - w / 2.0) / 2.0) - 0.5).abs() - (wrap((x + w / 2.0) / 2.0) - 0.5).abs())) / w
}
fn ridge(x: f64, g: f64) -> f64 {
    (x + g).floor() * 2.0 * g + wrap(x + g).min(2.0 * g)
}
fn pulse(x: f64, w: f64, g: f64) -> f64 {
    (ridge(x + w / 2.0, g) - ridge(x - w / 2.0, g)) / w
}
fn turn(d: f64) -> f64 {
    d - AROUND * (d / AROUND).round()
}

pub struct Tunnel {
    cols: usize,
    rows: usize,
    f: f64,
    u: Vec<f64>,
    v: Vec<f64>,
    z: Vec<f64>,
    l: Vec<f64>,
    ramp: Vec<u8>,
}

impl Tunnel {
    pub fn new(cols: usize, rows: usize) -> Tunnel {
        let n = (cols + 1) * (rows + 1);
        Tunnel {
            cols,
            rows,
            f: 18.0 * cols as f64 / 64.0,
            u: vec![0.0; n],
            v: vec![0.0; n],
            z: vec![0.0; n],
            l: vec![0.0; n],
            ramp: indices(RAMP),
        }
    }
}

impl Look for Tunnel {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        let t = t as f64;
        let (cols, rows, f) = (self.cols, self.rows, self.f);
        let w = cols + 1;
        let (ax, ay) = (0.42 * (t * 0.55).sin(), 0.26 * (t * 0.9 + 1.0).sin());
        let spin = t * 0.06;
        for r in 0..=rows {
            for c in 0..=cols {
                let sx = (c as f64 + 0.5 - cols as f64 / 2.0) / f;
                let sy = -((r as f64 + 0.5 - rows as f64 / 2.0) * 2.0) / f;
                let mut z = 1.0 / sx.hypot(sy).max(1e-3);
                let (mut dx, mut dy) = (sx, sy);
                for _ in 0..4 {
                    let lean = 1.0 - (-z / BEND).exp();
                    dx = sx - ax * lean;
                    dy = sy - ay * lean;
                    z = (1.0 / dx.hypot(dy).max(1e-3)).min(60.0);
                }
                let k = c + r * w;
                self.u[k] = (dy.atan2(dx) / TAU + spin + z * TWIST) * AROUND;
                self.v[k] = z * ALONG + t * SPEED * ALONG;
                self.z[k] = z;
                self.l[k] = (-z / FOG).exp() * (1.0 - KEY + KEY * (dx - dy) * z / SQRT_2);
            }
        }
        let top = self.ramp.len() - 1;
        for r in 0..rows {
            for c in 0..cols {
                let k = c + r * w;
                let z = self.z[k];
                let (u, v) = (self.u[k], self.v[k]);
                let wu = SHARP * turn(self.u[k + 1] - u).abs().max(turn(self.u[k + w] - u).abs()).max(0.01);
                let wv = SHARP * (self.v[k + 1] - v).abs().max((self.v[k + w] - v).abs()).max(0.01);
                let light = 0.5 - 0.5 * wave(u, wu) * wave(v, wv);
                let gu = GAP.min((z * AROUND) / (4.0 * std::f64::consts::PI * f));
                let gv = GAP.min((z * z * ALONG) / f);
                let mortar = 1.0 - (1.0 - pulse(u, wu, gu)) * (1.0 - pulse(v, wv, gv));
                let b = ((DIM + (1.0 - DIM) * light) * (1.0 - mortar) + MORTAR * mortar) * self.l[k] * 1.5;
                let bb = b.max(0.0).powf(0.8);
                let i = ((bb * top as f64 + (bayer(c, r) as f64 - 0.5) * 0.9).round().max(0.0) as usize).min(top);
                // Cool light tiles, the dark ones a little warmer.
                let rgb = mix([70, 120, 210], [190, 245, 255], bb as f32);
                let rgb = mix(rgb, [255, 190, 120], (1.0 - light as f32) * 0.25);
                grid.cells[r * cols + c] = Cell::new(self.ramp[i], rgb);
            }
        }
    }
    fn fps(&self) -> f32 {
        30.0
    }
}
