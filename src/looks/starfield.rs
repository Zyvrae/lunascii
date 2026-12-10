//! starfield: flying through stars at warp. Each star drifts out from the
//! vanishing point as a dot, then streaks as it rushes past the edge.

use super::Look;
use crate::glyphs::g;
use crate::grid::{Cell, Grid};
use crate::rng::{mix, Mulberry};
use std::f32::consts::TAU;

const NEAR: f32 = 0.04;
const FAR: f32 = 1.3;
const SEEN: f32 = 1.05;
const SHUTTER: f32 = 0.16;
const LIFE: f32 = 4.0;

pub struct Starfield {
    cols: usize,
    rows: usize,
    f: f32,
    phase: Vec<f32>,
    order: Vec<(f32, usize, i32)>,
}

impl Starfield {
    pub fn new(cols: usize, rows: usize) -> Starfield {
        let stars = ((60.0 * (cols * rows) as f32 / (64.0 * 24.0)) as usize).clamp(20, 2000);
        let mut rand = Mulberry::new(7);
        let phase = (0..stars).map(|_| rand.next_f32()).collect();
        Starfield { cols, rows, f: 10.0 * cols as f32 / 64.0, phase, order: Vec::with_capacity(stars) }
    }

    fn place(&self, i: usize, k: i32) -> (f32, f32) {
        let mut r = Mulberry::new((i as u32).wrapping_mul(7919).wrapping_add((k as u32).wrapping_mul(104_729)).wrapping_add(13));
        let a = ((i as f32 + r.next_f32()) / self.phase.len() as f32) * TAU;
        let d = 0.25 + 0.75 * r.next_f32().sqrt();
        (a.cos() * d, a.sin() * d)
    }
}

impl Look for Starfield {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        grid.clear();
        let (cols, rows) = (self.cols as i32, self.rows as i32);
        let (cx, cy) = (cols as f32 / 2.0, rows as f32 / 2.0);
        self.order.clear();
        for (i, p) in self.phase.iter().enumerate() {
            let u = p + t / LIFE;
            let k = u.floor();
            self.order.push((FAR - (FAR - NEAR) * (u - k), i, k as i32));
        }
        self.order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let order = std::mem::take(&mut self.order);
        let mut put = |c: i32, r: i32, ch: char, rgb: [u8; 3]| {
            if c >= 0 && c < cols && r >= 0 && r < rows {
                let k = (c + r * cols) as usize;
                if grid.cells[k].g == 0 {
                    grid.cells[k] = Cell::new(g(ch), rgb);
                }
            }
        };
        let f = self.f;
        for &(z, i, k) in &order {
            if z > SEEN {
                continue;
            }
            let (x, y) = self.place(i, k);
            let near = ((SEEN - z) / SEEN).clamp(0.0, 1.0);
            let rgb = mix([70, 80, 120], [235, 242, 255], near * near);
            let (hx, hy) = (cx + x / z * f, cy + y / z * f * 0.5);
            let zt = z + SHUTTER;
            let (c1, r1) = (hx.floor() as i32, hy.floor() as i32);
            let (c0, r0) = ((cx + x / zt * f).floor() as i32, (cy + y / zt * f * 0.5).floor() as i32);
            put(
                c1,
                r1,
                if z > 0.5 {
                    '.'
                } else if z > 0.25 {
                    '+'
                } else {
                    '*'
                },
                rgb,
            );
            if z > 0.5 {
                continue;
            }
            let n = (c1 - c0).abs().max((r1 - r0).abs());
            let fade = (n / 3).min(2);
            for s in 0..n {
                let lerp = |a: i32, b: i32, s: i32| (a as f32 + ((b - a) * s) as f32 / n as f32).round() as i32;
                let (c, r) = (lerp(c0, c1, s), lerp(r0, r1, s));
                let dc = lerp(c0, c1, s + 1) - c;
                let dr = lerp(r0, r1, s + 1) - r;
                let ch = if dr == 0 {
                    '-'
                } else if dc == 0 {
                    '|'
                } else if dc * dr > 0 {
                    '\\'
                } else {
                    '/'
                };
                if s < fade {
                    put(c, r, '.', mix([40, 50, 90], rgb, 0.5));
                } else {
                    put(c, r, ch, mix([90, 120, 200], rgb, 0.6));
                }
            }
        }
        self.order = order;
    }
    fn fps(&self) -> f32 {
        30.0
    }
}
