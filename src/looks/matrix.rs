//! matrix rain: streams of code falling down a screen, each column at its own
//! pace. The head of a stream is the heaviest glyph and the tail thins behind.

use super::Look;
use crate::glyphs::indices;
use crate::grid::{Cell, Grid};
use crate::rng::{hash_rain as hash, mix};

struct Kind {
    speed: [f32; 2],
    len: [f32; 2],
    gap: [f32; 2],
}
const NEAR: Kind = Kind { speed: [9.0, 9.0], len: [12.0, 10.0], gap: [0.15, 0.45] };
const FAR: Kind = Kind { speed: [4.0, 2.5], len: [10.0, 6.0], gap: [1.1, 1.4] };

struct Lane {
    far: bool,
    speed: f32,
    phase: f32,
    k: i32,
    from: f32,
}

pub struct MatrixRain {
    cols: usize,
    rows: usize,
    lanes: Vec<Lane>,
    head: Vec<u8>,
    collar: Vec<u8>,
    body: Vec<u8>,
    thin: [Vec<u8>; 3],
    far_sets: [Vec<u8>; 4],
    /// Speeds scale with the screen so a stream crosses it in similar time.
    pace: f32,
    /// Per-stream colour to rain in, instead of the classic green.
    tint: Option<Vec<[u8; 3]>>,
}

/// Cool moonlight white the wallpaper palette leans toward.
const MOON: [u8; 3] = [185, 200, 255];

impl MatrixRain {
    pub fn new(cols: usize, rows: usize) -> MatrixRain {
        let pace = (rows as f32 / 24.0).max(0.5);
        let lanes = (0..cols)
            .map(|c| {
                let far = c % 2 == 1;
                let kind = if far { &FAR } else { &NEAR };
                let speed = (kind.speed[0] + hash(c as i32, 1, 0) * kind.speed[1]) * pace;
                let cycle = rows as f32 * (1.0 + kind.gap[0] + kind.gap[1] / 2.0) + (kind.len[0] + kind.len[1] / 2.0) * pace;
                let phase = ((c as f32 * 0.618034 + hash(c as i32, 3, 0) * 0.2) % 1.0) * cycle;
                Lane { far, speed, phase, k: 0, from: 0.0 }
            })
            .collect();
        MatrixRain {
            cols,
            rows,
            lanes,
            head: indices("@#%&$"),
            collar: indices("acdeghkmnorsuvxz"),
            body: indices("0123456789ABCDEFHKMNPRSTXZ"),
            thin: [indices("acdeghkmnorsuvxz=+*<>"), indices(":;!|il^~"), indices(".,'`")],
            far_sets: [indices("=+*<>|"), indices(":;!|il"), indices(":;!|il^~"), indices(".,'`")],
            pace,
            tint: None,
        }
    }

    /// Rains in `palette` instead of green: each stream takes one of its
    /// colours, washed a little toward a cool moonlight white.
    pub fn tint_with(&mut self, palette: &[[u8; 3]]) {
        if palette.is_empty() {
            return;
        }
        let n = palette.len();
        self.tint =
            Some((0..self.cols).map(|c| mix(palette[((hash(c as i32, 9, 1) * n as f32) as usize).min(n - 1)], MOON, 0.25)).collect());
    }

    /// The colour of a glyph whose classic green is `green`, at cell `i`.
    #[inline]
    fn colour(&self, i: usize, green: [u8; 3], head: bool) -> [u8; 3] {
        let Some(t) = &self.tint else { return green };
        let c = t[i % self.cols];
        // The green channel carries the classic palette's intensity.
        let k = green[1] as f32 / 255.0 * 0.9;
        let dim = [(c[0] as f32 * k) as u8, (c[1] as f32 * k) as u8, (c[2] as f32 * k) as u8];
        if head {
            mix(dim, [235, 240, 255], 0.55)
        } else {
            dim
        }
    }

    fn length(&self, c: usize, k: i32, far: bool) -> i32 {
        let kind = if far { &FAR } else { &NEAR };
        ((kind.len[0] + (hash(c as i32, k, 4) * kind.len[1]).floor()) * self.pace) as i32
    }

    fn span(&self, c: usize, k: i32, far: bool) -> f32 {
        let kind = if far { &FAR } else { &NEAR };
        self.rows as f32 + self.length(c, k, far) as f32 + self.rows as f32 * (kind.gap[0] + hash(c as i32, k, 2) * kind.gap[1])
    }

    /// Draws the rain into `grid`; `only` limits drawing to cells where it
    /// returns true (the intro uses that to rain around assembled blocks).
    pub fn draw(&mut self, t: f32, grid: &mut Grid, clear: bool) {
        if clear {
            grid.clear();
        }
        let (cols, rows) = (self.cols, self.rows);
        let tick = (t * 20.0).floor() as i32;
        for c in 0..cols {
            let (far, speed, phase) = (self.lanes[c].far, self.lanes[c].speed, self.lanes[c].phase);
            let u = phase + t * speed;
            if u < self.lanes[c].from {
                self.lanes[c].k = 0;
                self.lanes[c].from = 0.0;
            }
            loop {
                let s = self.span(c, self.lanes[c].k, far);
                if u - self.lanes[c].from >= s {
                    self.lanes[c].from += s;
                    self.lanes[c].k += 1;
                } else {
                    break;
                }
            }
            let k = self.lanes[c].k;
            let head = (u - self.lanes[c].from).floor() as i32;
            let len = self.length(c, k, far).max(1);
            for d in 0..len {
                let r = head - d;
                if r < 0 {
                    break;
                }
                if r >= rows as i32 {
                    continue;
                }
                let f = d as f32 / len as f32;
                let (set, rgb): (&[u8], [u8; 3]);
                if !far {
                    if f > 0.5 && hash(c as i32, r, k * 31 + 7) < ((f - 0.5) / 0.5).powi(2) * 0.8 {
                        continue;
                    }
                    (set, rgb) = if d == 0 {
                        (&self.head, [210, 255, 215])
                    } else if d < 3 {
                        (&self.collar, [110, 255, 140])
                    } else if f < 0.5 {
                        (&self.body, [0, 215, 70])
                    } else {
                        let i = if f < 0.7 {
                            0
                        } else if f < 0.86 {
                            1
                        } else {
                            2
                        };
                        (&self.thin[i], [[0, 170, 55], [0, 130, 45], [0, 95, 35]][i])
                    };
                } else {
                    if f > 0.7 && hash(c as i32, r, k * 31 + 7) < (f - 0.7) * 2.0 {
                        continue;
                    }
                    let i = if d == 0 {
                        0
                    } else if f < 0.45 {
                        1
                    } else if f < 0.8 {
                        2
                    } else {
                        3
                    };
                    (set, rgb) = (&self.far_sets[i], [[60, 170, 90], [0, 120, 45], [0, 95, 38], [0, 70, 30]][i]);
                }
                let when =
                    if d == 0 { tick } else { ((t + hash(c as i32, r, 5) * 9.0) * (0.4 + hash(c as i32, r, 6) * 1.6)).floor() as i32 };
                let gi = (hash(c as i32, r, when) * set.len() as f32) as usize;
                let i = c + r as usize * cols;
                grid.cells[i] = Cell::new(set[gi.min(set.len() - 1)], self.colour(i, rgb, d == 0));
            }
        }
    }
}

impl Look for MatrixRain {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        self.draw(t, grid, true);
    }
    fn fps(&self) -> f32 {
        20.0
    }
}
