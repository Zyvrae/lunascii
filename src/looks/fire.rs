//! doom fire: the PSX fire spread. Each step every cell climbs one row, drifts
//! a column either way and cools a little, on a grid of square cells two
//! across and four down to a character. Columns cool at different rates, so
//! the fire stands up in separate tongues over a bed that never dims.

use super::Look;
use crate::glyphs::indices;
use crate::grid::{Cell, Grid};
use crate::rng::{ease, noise, Mulberry};

const SX: usize = 2;
const SY: usize = 4;
const MAX: f32 = 36.0;
const RAMP: &str = " .:;!+*#%@";
const COLOURS: [[u8; 3]; 10] = [
    [0, 0, 0],
    [185, 38, 12],
    [215, 58, 14],
    [235, 85, 18],
    [248, 115, 24],
    [255, 145, 34],
    [255, 178, 52],
    [255, 208, 92],
    [255, 234, 150],
    [255, 252, 225],
];
const RATE: f32 = 24.0;
const BED: f32 = 0.86;
const HEIGHTS: [f32; 4] = [1.05, 2.1, 1.6, 0.95];
const DRIFT: f32 = 34.0;
const FLOOR: f32 = 0.16;

pub struct DoomFire {
    cols: usize,
    rows: usize,
    w: usize,
    h: usize,
    rand: Mulberry,
    heat: Vec<f32>,
    cool: Vec<f32>,
    tall: Vec<f32>,
    bed: Vec<f32>,
    tongues: Vec<(f32, f32, f32)>,
    n: u32,
    lv: Vec<u8>,
    ramp: Vec<u8>,
    last: f32,
    acc: f32,
}

impl DoomFire {
    pub fn new(cols: usize, rows: usize) -> DoomFire {
        let (w, h) = (cols * SX, rows * SY + 1);
        let bed = (0..w)
            .map(|x| {
                let d = ((2.0 * x as f32 + 1.0) / w as f32 - 1.0).abs() / BED;
                if d < 0.88 {
                    1.0
                } else if d < 1.0 {
                    ease((1.0 - d) / 0.12)
                } else {
                    0.0
                }
            })
            .collect();
        // The original has four tongues across 60 columns; keep about that
        // density on wide screens.
        let n = ((cols as f32 / 15.0).round() as usize).clamp(4, 14);
        let tongues = (0..n)
            .map(|i| {
                let at = -0.85 + 1.7 * (i as f32 + 0.5) / n as f32;
                let half = (w as f32 * BED / n as f32) * 0.62;
                (at, HEIGHTS[(i * 3 + i / 4) % 4], half.max(3.0))
            })
            .collect();
        let mut f = DoomFire {
            cols,
            rows,
            w,
            h,
            rand: Mulberry::new(9),
            heat: vec![0.0; w * h],
            cool: vec![0.0; w],
            tall: vec![0.0; w],
            bed,
            tongues,
            n: 0,
            lv: vec![0; cols * rows],
            ramp: indices(RAMP),
            last: 0.0,
            acc: 0.0,
        };
        for _ in 0..(200 + rows * 2) {
            f.step();
        }
        f
    }

    fn step(&mut self) {
        self.n += 1;
        let n = self.n as f32;
        let (w, h) = (self.w, self.h);
        self.tall.fill(0.28);
        for (i, &(at, top, half)) in self.tongues.iter().enumerate() {
            let i = i as f32;
            let lift = top * (0.55 + 0.45 * (noise(i * 7.3, n / DRIFT) * 0.7 + noise(i * 3.1 + 40.0, n / (DRIFT * 0.4)) * 0.3));
            let mid = (w as f32 / 2.0) * (1.0 + at * BED) + 6.0 * (noise(i * 5.7 + 90.0, n / (DRIFT * 2.0)) - 0.5);
            let a = (mid - half).floor().max(0.0) as usize;
            let b = (mid + half).min(w as f32).max(0.0) as usize;
            for x in a..b {
                let d = (x as f32 + 0.5 - mid) / half;
                self.tall[x] = self.tall[x].max(lift * (1.0 - d.abs().powf(1.3)));
            }
        }
        let span = (self.rows * SY) as f32;
        for x in 0..w {
            self.cool[x] = MAX / (span * self.tall[x].max(0.05));
        }
        let base = (h - 1) * w;
        for x in 0..w {
            self.heat[base + x] = MAX * self.bed[x];
        }
        for y in 1..h {
            let row = y * w;
            let up = 1.0 - y as f32 / h as f32;
            let flip = (y as u32 + self.n) & 1 == 1;
            for i in 0..w {
                let x = if flip { w - 1 - i } else { i };
                let r = self.rand.next_f32();
                let to = x as i32
                    + if r < 0.3 {
                        -1
                    } else if r > 0.7 {
                        1
                    } else {
                        0
                    };
                if to < 0 || to >= w as i32 {
                    continue;
                }
                // Near the bed the tearing term is under 5 %, so skip its noise there.
                let tear = if up > 0.2 { 1.0 + 2.2 * up * up * (noise(x as f32 / 5.0, (y as f32 + n) / 6.0) - 0.45).max(0.0) } else { 1.0 };
                let v = self.heat[row + x] - self.rand.next_f32() * 2.0 * self.cool[x] * tear;
                self.heat[row - w + to as usize] = v.max(0.0);
            }
        }
    }
}

impl Look for DoomFire {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        self.acc += (t - self.last).clamp(0.0, 0.25);
        self.last = t;
        while self.acc >= 1.0 / RATE - 1e-6 {
            self.step();
            self.acc -= 1.0 / RATE;
        }
        let (cols, rows, w) = (self.cols, self.rows, self.w);
        let top = (RAMP.len() - 1) as f32;
        for cy in 0..rows {
            for cx in 0..cols {
                let mut sum = 0.0;
                for j in 0..SY {
                    let at = (cy * SY + j) * w + cx * SX;
                    for i in 0..SX {
                        sum += self.heat[at + i];
                    }
                }
                let v = (sum / ((SX * SY) as f32 * MAX) - FLOOR) / (1.0 - FLOOR);
                self.lv[cy * cols + cx] = if v <= 0.0 { 0 } else { (1.0 + (v * top).floor()).min(top) as u8 };
            }
        }
        // A faint glyph only stands with flame beside or below it, so the
        // tips keep clean edges instead of a haze of specks.
        for cy in 0..rows {
            for cx in 0..cols {
                let mut k = self.lv[cy * cols + cx];
                if k > 0 && k < 5 {
                    let (mut any, mut under) = (0, 0u8);
                    for dy in -1i32..=1 {
                        for dx in -1i32..=1 {
                            let (y, x) = (cy as i32 + dy, cx as i32 + dx);
                            if (dy != 0 || dx != 0) && y >= 0 && y < rows as i32 && x >= 0 && x < cols as i32 {
                                let o = self.lv[y as usize * cols + x as usize];
                                if o > 0 {
                                    any += 1;
                                }
                                if dy >= 0 && o > under {
                                    under = o;
                                }
                            }
                        }
                    }
                    if any < 2 || (k < 3 && under < 3) {
                        k = 0;
                    }
                }
                grid.cells[cy * cols + cx] = Cell::new(self.ramp[k as usize], COLOURS[k as usize]);
            }
        }
    }
    fn fps(&self) -> f32 {
        RATE
    }
}
