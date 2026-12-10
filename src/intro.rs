//! The start-up sequence, played over the wallpaper's first frame:
//!
//! 1. **rain**     – matrix-style character rain
//! 2. **assemble** – coarse blocks scramble and lock onto the picture,
//!    rippling outward from the centre
//! 3. **full**     – the whole picture in coarse ASCII
//! 4. **sweep**    – a diagonal front refines it from coarse to fine cells
//! 5. **hold**     – the fine picture, with subtle random re-scrambles

use crate::atlas::density;
use crate::glyphs::indices;
use crate::grid::Grid;
use crate::looks::MatrixRain;
use crate::rng::{hash3, mix};
use serde::{Deserialize, Serialize};

pub const SCRAMBLE: &str = "!<>-_\\/[]{}=+*^?#%&$@0123456789abcdefxyz";
/// Seconds a re-scrambled glyph stays scrambled.
pub const RESCRAMBLE_SLOT: f32 = 0.12;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct IntroConfig {
    pub enabled: bool,
    /// Multiplies every stage's speed (2.0 plays the intro twice as fast).
    pub speed: f32,
    pub rain: f32,
    pub assemble: f32,
    pub full: f32,
    pub sweep: f32,
    pub hold: f32,
    /// Share of glyphs re-scrambled in each 0.12 s slot during the hold.
    pub rescramble: f32,
    /// Keep re-scrambling forever on still pictures.
    pub still_rescramble: bool,
}

impl Default for IntroConfig {
    fn default() -> Self {
        IntroConfig {
            enabled: true,
            speed: 1.0,
            rain: 1.2,
            assemble: 1.8,
            full: 0.5,
            sweep: 1.4,
            hold: 1.0,
            rescramble: 0.003,
            still_rescramble: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub enum Stage {
    Rain,
    Assemble,
    Full,
    Sweep,
    Hold,
    Done,
}

#[cfg_attr(not(test), allow(dead_code))]
impl IntroConfig {
    fn times(&self) -> [f32; 5] {
        let k = 1.0 / self.speed.max(0.05);
        let mut acc = 0.0;
        let mut out = [0.0; 5];
        for (i, d) in [self.rain, self.assemble, self.full, self.sweep, self.hold].iter().enumerate() {
            acc += d.max(0.0) * k;
            out[i] = acc;
        }
        out
    }
    /// Total length in seconds (0 when disabled).
    pub fn length(&self) -> f32 {
        if self.enabled {
            self.times()[4]
        } else {
            0.0
        }
    }
    pub fn stage_at(&self, t: f32) -> Stage {
        if !self.enabled {
            return Stage::Done;
        }
        let ts = self.times();
        [Stage::Rain, Stage::Assemble, Stage::Full, Stage::Sweep, Stage::Hold]
            .into_iter()
            .zip(ts)
            .find(|(_, end)| t < *end)
            .map_or(Stage::Done, |(s, _)| s)
    }
    /// A representative time inside a stage, for previews (the sweep is
    /// shown mid-way through its last, coarse-to-fine pass).
    pub fn middle_of(&self, stage: Stage) -> f32 {
        let ts = self.times();
        let i = [Stage::Rain, Stage::Assemble, Stage::Full, Stage::Sweep, Stage::Hold].iter().position(|s| *s == stage).unwrap_or(4);
        let start = if i == 0 { 0.0 } else { ts[i - 1] };
        let f = if stage == Stage::Sweep { 0.72 } else { 0.5 };
        start + (ts[i] - start) * f
    }
}

/// Builds a k×k-block version of `fine`: each block takes the ramp glyph
/// closest to the block's average ink and the ink-weighted average colour.
pub fn coarsen(fine: &Grid, k: usize, ramp: &[u8]) -> Grid {
    let d = density();
    let mut out = Grid::new(fine.cols, fine.rows);
    for by in (0..fine.rows).step_by(k) {
        for bx in (0..fine.cols).step_by(k) {
            let (mut ink, mut n) = (0.0f32, 0.0f32);
            let mut rgb = [0.0f32; 3];
            for y in by..(by + k).min(fine.rows) {
                for x in bx..(bx + k).min(fine.cols) {
                    let c = fine.get(x, y);
                    let w = d[c.g as usize];
                    ink += w;
                    n += 1.0;
                    for (acc, v) in rgb.iter_mut().zip(c.rgb) {
                        *acc += v as f32 * w;
                    }
                }
            }
            let avg = ink / n.max(1.0);
            let g = *ramp.iter().min_by(|a, b| (d[**a as usize] - avg).abs().total_cmp(&(d[**b as usize] - avg).abs())).unwrap_or(&0);
            let col = if ink > 0.0 { [(rgb[0] / ink) as u8, (rgb[1] / ink) as u8, (rgb[2] / ink) as u8] } else { [0, 0, 0] };
            out.set_block(bx, by, k, g, col);
        }
    }
    out
}

/// Swaps a few glyphs for random ones; which ones changes every 0.12 s.
pub fn rescramble(grid: &mut Grid, t: f32, rate: f32, scramble: &[u8]) {
    if rate <= 0.0 {
        return;
    }
    let slot = (t / RESCRAMBLE_SLOT).floor() as i32;
    for (i, c) in grid.cells.iter_mut().enumerate() {
        if c.g != 0 && c.scale == 1 && hash3(i as i32, slot, 41) < rate {
            let k = (hash3(i as i32, slot, 42) * scramble.len() as f32) as usize;
            c.g = scramble[k.min(scramble.len() - 1)];
        }
    }
}

pub struct Intro {
    cfg: IntroConfig,
    times: [f32; 5],
    rain: MatrixRain,
    /// Picture at each block size, coarsest first, ending with the fine one.
    levels: Vec<(usize, Grid)>,
    /// Per coarsest block: distance from the centre (0..1) and two jitters.
    blocks: Vec<(f32, f32, f32)>,
    scramble: Vec<u8>,
}

impl Intro {
    /// `ramp` is the set of glyphs coarse blocks may use.
    pub fn new(target: &Grid, ramp: &[u8], cfg: &IntroConfig) -> Intro {
        let kmax = if target.cols >= 96 && target.rows >= 24 {
            4
        } else if target.cols >= 24 && target.rows >= 8 {
            2
        } else {
            1
        };
        let mut levels = Vec::new();
        let mut k = kmax;
        while k > 1 {
            levels.push((k, coarsen(target, k, ramp)));
            k /= 2;
        }
        levels.push((1, target.clone()));
        let (bc, br) = (target.cols.div_ceil(kmax), target.rows.div_ceil(kmax));
        let mut blocks = Vec::with_capacity(bc * br);
        for y in 0..br {
            for x in 0..bc {
                // Distance in screen units (cells are twice as tall as wide).
                let dx = (x as f32 + 0.5) / bc as f32 - 0.5;
                let dy = ((y as f32 + 0.5) / br as f32 - 0.5) * (target.rows as f32 * 2.0 / target.cols as f32);
                let dmax = 0.5f32.hypot(0.5 * target.rows as f32 * 2.0 / target.cols as f32);
                let d = dx.hypot(dy) / dmax;
                blocks.push((d, hash3(x as i32, y as i32, 7), hash3(x as i32, y as i32, 8)));
            }
        }
        Intro {
            cfg: cfg.clone(),
            times: cfg.times(),
            rain: MatrixRain::new(target.cols, target.rows),
            levels,
            blocks,
            scramble: indices(SCRAMBLE),
        }
    }

    pub fn length(&self) -> f32 {
        self.times[4]
    }

    /// Renders the intro at time `t`. Returns false once it is over.
    pub fn render(&mut self, t: f32, out: &mut Grid) -> bool {
        let [t0, t1, t2, t3, t4] = self.times;
        let (kmax, _) = self.levels[0];
        if t < t1 {
            self.rain.draw(t, out, true);
            if t < t0 {
                return true;
            }
            let p = (t - t0) / (t1 - t0).max(1e-3);
            let coarse = &self.levels[0].1;
            let bc = out.cols.div_ceil(kmax);
            let slot = (t / 0.06).floor() as i32;
            for (b, &(d, j1, j2)) in self.blocks.iter().enumerate() {
                let start = d * 0.6 + j1 * 0.08;
                if p < start {
                    continue;
                }
                let lock = start + 0.18 + j2 * 0.1;
                let (x, y) = ((b % bc) * kmax, (b / bc) * kmax);
                let tc = coarse.get(x, y);
                if p < lock {
                    let gi = (hash3(b as i32, slot, 3) * self.scramble.len() as f32) as usize;
                    let rgb = if tc.g == 0 { [60, 200, 100] } else { mix(tc.rgb, [255, 255, 255], 0.35) };
                    out.set_block(x, y, kmax, self.scramble[gi.min(self.scramble.len() - 1)], rgb);
                } else {
                    let flash = 1.0 - ((p - lock) / 0.08).min(1.0);
                    out.set_block(x, y, kmax, tc.g, mix(tc.rgb, [255, 255, 255], flash * 0.7));
                }
            }
            return true;
        }
        if t < t2 {
            out.cells.copy_from_slice(&self.levels[0].1.cells);
            return true;
        }
        if t < t3 {
            let m = self.levels.len() - 1;
            if m == 0 {
                out.cells.copy_from_slice(&self.levels[0].1.cells);
                return true;
            }
            let p = (t - t2) / (t3 - t2).max(1e-3) * m as f32;
            let i = (p.floor() as usize).min(m - 1);
            let q = p - i as f32;
            let (k, ref from) = self.levels[i];
            let to = &self.levels[i + 1].1;
            out.cells.copy_from_slice(&from.cells);
            for by in (0..out.rows).step_by(k) {
                for bx in (0..out.cols).step_by(k) {
                    let u = ((bx as f32 + k as f32 / 2.0) / out.cols as f32 + (by as f32 + k as f32 / 2.0) / out.rows as f32) / 2.0;
                    let j = hash3(bx as i32, by as i32, 11 + i as i32);
                    if u * 0.85 + j * 0.15 < q {
                        for y in by..(by + k).min(out.rows) {
                            let r = y * out.cols;
                            out.cells[r + bx..r + (bx + k).min(out.cols)].copy_from_slice(&to.cells[r + bx..r + (bx + k).min(out.cols)]);
                        }
                    }
                }
            }
            return true;
        }
        if t < t4 {
            out.cells.copy_from_slice(&self.levels.last().unwrap().1.cells);
            rescramble(out, t, self.cfg.rescramble, &self.scramble);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs::{g, DEFAULT_RAMP};
    use crate::grid::Cell;

    fn target() -> Grid {
        let mut t = Grid::new(120, 40);
        for y in 10..30 {
            for x in 30..90 {
                t.set(x, y, Cell::new(g('@'), [200, 100, 50]));
            }
        }
        t
    }

    #[test]
    fn coarse_blocks_are_consistent() {
        let c = coarsen(&target(), 4, &indices(DEFAULT_RAMP));
        for y in 0..40 {
            for x in 0..120 {
                let cell = c.get(x, y);
                let anchor = x % 4 == 0 && y % 4 == 0;
                assert_eq!(cell.scale, if anchor { 4 } else { 0 });
            }
        }
        // the middle of the filled rectangle is dense, its outside empty
        assert_ne!(c.get(56, 20).g, 0);
        assert_eq!(c.get(0, 0).g, 0);
        assert_eq!(c.get(56, 20).rgb, [200, 100, 50]);
    }

    #[test]
    fn stages_run_in_order_and_end_on_the_picture() {
        let cfg = IntroConfig::default();
        let t = target();
        let mut intro = Intro::new(&t, &indices(DEFAULT_RAMP), &cfg);
        let mut out = Grid::new(t.cols, t.rows);
        let order = [Stage::Rain, Stage::Assemble, Stage::Full, Stage::Sweep, Stage::Hold];
        for s in order {
            let at = cfg.middle_of(s);
            assert_eq!(cfg.stage_at(at), s);
            assert!(intro.render(at, &mut out));
        }
        // just before the hold ends, almost every cell is the target
        let same = out.cells.iter().zip(&t.cells).filter(|(a, b)| a == b).count();
        assert!(same as f32 > 0.97 * t.cells.len() as f32, "{same}");
        assert!(!intro.render(intro.length() + 0.01, &mut out));
        assert_eq!(cfg.stage_at(intro.length() + 0.01), Stage::Done);
        // a full assemble locks every block to the coarse picture
        intro.render(cfg.middle_of(Stage::Full), &mut out);
        assert_eq!(out, coarsen(&t, 4, &indices(DEFAULT_RAMP)));
    }

    #[test]
    fn rescramble_is_subtle() {
        let t = target();
        let mut g2 = t.clone();
        rescramble(&mut g2, 1.0, 0.01, &indices(SCRAMBLE));
        let diff = g2.cells.iter().zip(&t.cells).filter(|(a, b)| a != b).count();
        assert!(diff > 0 && diff < 60, "{diff}");
    }
}
