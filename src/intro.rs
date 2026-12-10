//! The start-up sequence: two or three of six intros chained back to back
//! (or a single one), all drawn in characters and tinted with the picture's
//! own palette, ending on the wallpaper. Each intro but the last stops short
//! of the full picture and cross-dissolves, cell by cell, into the next.
//!
//! * **rain**     – character rain, then coarse blocks scramble and lock onto
//!   the picture rippling outward, and a sweep refines them to fine cells
//! * **bloom**    – the picture blooms open from its brightest point
//! * **scanline** – a scanline decodes it from top to bottom
//! * **decode**   – a scrambling field resolves left to right
//! * **dissolve** – palette static dissolves into it in soft patches
//! * **cascade**  – glyphs fall and settle row by row from the bottom up

use crate::atlas::density;
use crate::glyphs::{g, indices};
use crate::grid::{Cell, Grid};
use crate::looks::MatrixRain;
use crate::rng::{ease, hash3, mix, noise};
use serde::{Deserialize, Serialize};

pub const SCRAMBLE: &str = "!<>-_\\/[]{}=+*^?#%&$@0123456789abcdefxyz";
/// Seconds a re-scrambled glyph stays scrambled.
pub const RESCRAMBLE_SLOT: f32 = 0.12;
/// The intros, by name.
pub const KINDS: [&str; 6] = ["rain", "bloom", "scanline", "decode", "dissolve", "cascade"];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct IntroConfig {
    pub enabled: bool,
    /// "random" (2 or 3 intros chained, a new pick on each start),
    /// "random-one" (one random intro), one of [`KINDS`] (always that one),
    /// a comma-separated list such as "rain,decode,bloom" (that sequence), or
    /// "off".
    pub style: String,
    /// Multiplies every intro's speed (2.0 plays it twice as fast).
    pub speed: f32,
    /// Seconds for the whole intro, chained or single.
    pub length: f32,
    /// The rain intro's stages, in seconds (their proportions are kept when
    /// rain plays as part of a sequence).
    pub rain: f32,
    pub assemble: f32,
    pub full: f32,
    pub sweep: f32,
    pub hold: f32,
    /// Share of glyphs re-scrambled in each 0.12 s slot while flickering.
    pub rescramble: f32,
    /// Keep re-scrambling a few glyphs forever on still pictures (idle
    /// flicker). Off by default: a still wallpaper is then fully static
    /// after the intro, with no redraws at all.
    pub still_rescramble: bool,
    /// Colours of the intros: "wallpaper" (the picture's five dominant
    /// colours) or "green" (classic terminal green).
    pub rain_palette: String,
}

impl Default for IntroConfig {
    fn default() -> Self {
        IntroConfig {
            enabled: true,
            style: "random".into(),
            speed: 1.0,
            length: 5.0,
            rain: 0.9,
            assemble: 1.2,
            full: 0.25,
            sweep: 0.8,
            hold: 0.3,
            rescramble: 0.003,
            still_rescramble: false,
            rain_palette: "wallpaper".into(),
        }
    }
}

/// Which intro to play.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Rain,
    Bloom,
    Scanline,
    Decode,
    Dissolve,
    Cascade,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "rain" => Kind::Rain,
            "bloom" => Kind::Bloom,
            "scanline" | "scan" => Kind::Scanline,
            "decode" | "scramble" => Kind::Decode,
            "dissolve" | "noise" => Kind::Dissolve,
            "cascade" => Kind::Cascade,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        KINDS[self as usize]
    }
}

/// A seed for picking the intro, fixed for the life of the process (so every
/// monitor plays the same one) and different on each start.
pub fn session_seed() -> u32 {
    use std::sync::OnceLock;
    static S: OnceLock<u32> = OnceLock::new();
    *S.get_or_init(|| {
        let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() ^ d.as_secs() as u32);
        n ^ std::process::id().rotate_left(16)
    })
}

/// Stages of the rain intro.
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

impl IntroConfig {
    fn k(&self) -> f32 {
        1.0 / self.speed.max(0.05)
    }
    fn times(&self) -> [f32; 5] {
        let k = self.k();
        let mut acc = 0.0;
        let mut out = [0.0; 5];
        for (i, d) in [self.rain, self.assemble, self.full, self.sweep, self.hold].iter().enumerate() {
            acc += d.max(0.0) * k;
            out[i] = acc;
        }
        out
    }

    /// The intros to play, in order: what `style` names, or 2–3 different
    /// ones picked by `seed`. Empty when intros are off.
    pub fn sequence(&self, seed: u32) -> Vec<Kind> {
        let style = self.style.trim().to_ascii_lowercase();
        if !self.enabled || style == "off" || style == "none" {
            return Vec::new();
        }
        let pick = |salt: i32, from: &[Kind]| from[((hash3(seed as i32, 77, salt) * from.len() as f32) as usize).min(from.len() - 1)];
        let all: Vec<Kind> = KINDS.iter().filter_map(|k| Kind::parse(k)).collect();
        if style == "random-one" || style == "single" {
            return vec![pick(5, &all)];
        }
        let listed: Vec<Kind> = style.split([',', ' ', '>']).filter(|w| !w.is_empty()).filter_map(Kind::parse).collect();
        if !listed.is_empty() {
            return listed;
        }
        // random: 2 or 3 different intros
        let n = if hash3(seed as i32, 78, 1) < 0.5 { 2 } else { 3 };
        let mut left = all;
        let mut out = Vec::new();
        for i in 0..n {
            let k = pick(10 + i, &left);
            left.retain(|x| *x != k);
            out.push(k);
        }
        out
    }

    /// The first intro of the sequence (for previews of one intro).
    pub fn kind(&self, seed: u32) -> Option<Kind> {
        self.sequence(seed).first().copied()
    }

    /// Seconds the whole intro takes.
    pub fn total_length(&self) -> f32 {
        let l = if self.length.is_finite() { self.length } else { 5.0 };
        l.clamp(0.5, 20.0) * self.k()
    }

    /// Natural length of one intro in seconds: its own timeline, which a
    /// sequence stretches to fit.
    pub fn length_of(&self, kind: Kind) -> f32 {
        match kind {
            Kind::Rain => self.times()[4].max(0.5),
            _ => 3.0 * self.k(),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn stage_at(&self, t: f32) -> Stage {
        let ts = self.times();
        [Stage::Rain, Stage::Assemble, Stage::Full, Stage::Sweep, Stage::Hold]
            .into_iter()
            .zip(ts)
            .find(|(_, end)| t < *end)
            .map_or(Stage::Done, |(s, _)| s)
    }
    /// A representative time inside a rain stage, for previews (the sweep is
    /// shown mid-way through its last, coarse-to-fine pass).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn middle_of(&self, stage: Stage) -> f32 {
        let ts = self.times();
        let i = [Stage::Rain, Stage::Assemble, Stage::Full, Stage::Sweep, Stage::Hold].iter().position(|s| *s == stage).unwrap_or(4);
        let start = if i == 0 { 0.0 } else { ts[i - 1] };
        let f = if stage == Stage::Sweep { 0.72 } else { 0.5 };
        start + (ts[i] - start) * f
    }
}

/// The picture's dominant colours, most common first: k-means over the
/// colours of its non-blank cells, lifted so each reads as a glyph colour.
pub fn palette(grid: &Grid, k: usize) -> Vec<[u8; 3]> {
    let pts: Vec<[f32; 3]> = grid
        .cells
        .iter()
        .filter(|c| c.g != 0 || c.bg != [0, 0, 0])
        .step_by((grid.cells.len() / 6000).max(1))
        .map(|c| {
            let v = if c.rgb != [0, 0, 0] { c.rgb } else { c.bg };
            [v[0] as f32, v[1] as f32, v[2] as f32]
        })
        .collect();
    if pts.is_empty() {
        return vec![[170, 185, 235], [120, 140, 210], [200, 210, 245], [90, 110, 180], [150, 160, 220]][..k.min(5)].to_vec();
    }
    // Seed with points spread through brightness order, then refine.
    let mut order: Vec<usize> = (0..pts.len()).collect();
    order.sort_by(|&a, &b| (pts[a][0] + pts[a][1] + pts[a][2]).total_cmp(&(pts[b][0] + pts[b][1] + pts[b][2])));
    let mut centres: Vec<[f32; 3]> = (0..k).map(|i| pts[order[(i * 2 + 1) * pts.len() / (2 * k)]]).collect();
    let mut counts = vec![0usize; k];
    for _ in 0..10 {
        let mut sums = vec![[0.0f32; 3]; k];
        counts.iter_mut().for_each(|c| *c = 0);
        for p in &pts {
            let j = (0..k)
                .min_by(|&a, &b| {
                    let d = |c: &[f32; 3]| (c[0] - p[0]).powi(2) + (c[1] - p[1]).powi(2) + (c[2] - p[2]).powi(2);
                    d(&centres[a]).total_cmp(&d(&centres[b]))
                })
                .unwrap();
            counts[j] += 1;
            for ch in 0..3 {
                sums[j][ch] += p[ch];
            }
        }
        for j in 0..k {
            if counts[j] > 0 {
                centres[j] = [sums[j][0] / counts[j] as f32, sums[j][1] / counts[j] as f32, sums[j][2] / counts[j] as f32];
            }
        }
    }
    let mut idx: Vec<usize> = (0..k).collect();
    idx.sort_by_key(|&j| std::cmp::Reverse(counts[j]));
    idx.iter()
        .map(|&j| {
            let c = centres[j];
            // Lift to a readable value, keeping hue.
            let m = c[0].max(c[1]).max(c[2]).max(1.0);
            let t = 150.0 + 105.0 * (m / 255.0);
            let f = |x: f32| (x * t / m).min(255.0) as u8;
            [f(c[0]), f(c[1]), f(c[2])]
        })
        .collect()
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
    kind: Kind,
    cfg: IntroConfig,
    length: f32,
    times: [f32; 5],
    target: Grid,
    palette: Vec<[u8; 3]>,
    scramble: Vec<u8>,
    rain: Option<MatrixRain>,
    /// Rain only: the picture at each block size, coarsest first, ending
    /// with the fine one, and per coarsest block its distance from the
    /// centre (0..1) and two jitters.
    levels: Vec<(usize, Grid)>,
    blocks: Vec<(f32, f32, f32)>,
    /// Bloom only: where it starts, in cells.
    origin: (f32, f32),
}

impl Intro {
    /// `ramp` is the set of glyphs coarse blocks may use.
    pub fn new(target: &Grid, ramp: &[u8], cfg: &IntroConfig, kind: Kind) -> Intro {
        let palette = if cfg.rain_palette.eq_ignore_ascii_case("green") {
            vec![[0, 215, 70], [110, 255, 140], [0, 170, 55], [60, 200, 100], [0, 130, 45]]
        } else {
            palette(target, 5)
        };
        let mut intro = Intro {
            kind,
            cfg: cfg.clone(),
            length: cfg.length_of(kind),
            times: cfg.times(),
            target: target.clone(),
            palette,
            scramble: indices(SCRAMBLE),
            rain: None,
            levels: Vec::new(),
            blocks: Vec::new(),
            origin: (0.0, 0.0),
        };
        match kind {
            Kind::Rain => intro.setup_rain(ramp),
            Kind::Bloom => intro.origin = brightest(target),
            _ => {}
        }
        intro
    }

    fn setup_rain(&mut self, ramp: &[u8]) {
        let target = &self.target;
        let kmax = if target.cols >= 96 && target.rows >= 24 {
            4
        } else if target.cols >= 24 && target.rows >= 8 {
            2
        } else {
            1
        };
        let mut k = kmax;
        while k > 1 {
            self.levels.push((k, coarsen(target, k, ramp)));
            k /= 2;
        }
        self.levels.push((1, target.clone()));
        let (bc, br) = (target.cols.div_ceil(kmax), target.rows.div_ceil(kmax));
        let aspect = target.rows as f32 * 2.0 / target.cols as f32;
        let dmax = 0.5f32.hypot(0.5 * aspect);
        for y in 0..br {
            for x in 0..bc {
                // Distance in screen units (cells are twice as tall as wide).
                let dx = (x as f32 + 0.5) / bc as f32 - 0.5;
                let dy = ((y as f32 + 0.5) / br as f32 - 0.5) * aspect;
                self.blocks.push((dx.hypot(dy) / dmax, hash3(x as i32, y as i32, 7), hash3(x as i32, y as i32, 8)));
            }
        }
        let mut rain = MatrixRain::new(target.cols, target.rows);
        if !self.cfg.rain_palette.eq_ignore_ascii_case("green") {
            rain.tint_with(&self.palette);
        }
        self.rain = Some(rain);
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn length(&self) -> f32 {
        self.length
    }

    /// A palette colour for cell `i` (stable per cell, or per `salt`).
    #[inline]
    fn tint(&self, i: usize, salt: i32) -> [u8; 3] {
        let n = self.palette.len();
        self.palette[((hash3(i as i32, salt, 91) * n as f32) as usize).min(n - 1)]
    }

    /// A scrambling glyph for cell `i`, changing every `slot` seconds.
    #[inline]
    fn noise_glyph(&self, i: usize, t: f32, slot: f32) -> u8 {
        let s = (t / slot).floor() as i32;
        let n = self.scramble.len();
        self.scramble[((hash3(i as i32, s, 3) * n as f32) as usize).min(n - 1)]
    }

    /// Renders the intro at time `t`. Returns false once it is over.
    pub fn render(&mut self, t: f32, out: &mut Grid) -> bool {
        if t >= self.length {
            return false;
        }
        let p = (t / self.length).clamp(0.0, 1.0);
        match self.kind {
            Kind::Rain => self.render_rain(t, out),
            Kind::Bloom => self.render_bloom(t, p, out),
            Kind::Scanline => self.render_scanline(t, p, out),
            Kind::Decode => self.render_decode(t, p, out),
            Kind::Dissolve => self.render_dissolve(t, p, out),
            Kind::Cascade => self.render_cascade(t, p, out),
        }
        true
    }

    fn render_rain(&mut self, t: f32, out: &mut Grid) {
        let [t0, t1, t2, t3, _] = self.times;
        let (kmax, _) = self.levels[0];
        if t < t1 {
            self.rain.as_mut().unwrap().draw(t, out, true);
            if t < t0 {
                return;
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
                    let rgb = if tc.g == 0 { self.tint(b, 0) } else { mix(tc.rgb, [255, 255, 255], 0.35) };
                    out.set_block(x, y, kmax, self.scramble[gi.min(self.scramble.len() - 1)], rgb);
                } else {
                    let flash = 1.0 - ((p - lock) / 0.08).min(1.0);
                    out.set_block(x, y, kmax, tc.g, mix(tc.rgb, [255, 255, 255], flash * 0.7));
                }
            }
            return;
        }
        if t < t2 {
            out.cells.copy_from_slice(&self.levels[0].1.cells);
            return;
        }
        if t < t3 {
            let m = self.levels.len() - 1;
            if m == 0 {
                out.cells.copy_from_slice(&self.levels[0].1.cells);
                return;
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
            return;
        }
        out.cells.copy_from_slice(&self.target.cells);
        rescramble(out, t, self.cfg.rescramble * 4.0, &self.scramble);
    }

    /// A glyph mid-decode: scrambling, in a palette colour pulled toward the
    /// target's as `k` (0..1) grows.
    fn decoding(&self, i: usize, t: f32, k: f32) -> Cell {
        let tc = self.target.cells[i];
        let base = if tc.g != 0 { mix(self.tint(i, 0), tc.rgb, k) } else { self.tint(i, 0) };
        Cell::new(self.noise_glyph(i, t, 0.05), mix(base, [255, 255, 255], 0.25 * (1.0 - k)))
    }

    fn render_bloom(&self, t: f32, p: f32, out: &mut Grid) {
        let (cols, rows) = (out.cols, out.rows);
        let (ox, oy) = self.origin;
        // Distances in screen units: a cell is twice as tall as wide.
        let far = [(0.0, 0.0), (cols as f32, 0.0), (0.0, rows as f32), (cols as f32, rows as f32)]
            .iter()
            .map(|(x, y)| (x - ox).hypot((y - oy) * 2.0))
            .fold(0.0, f32::max);
        let band = far * 0.14;
        let radius = ease((p / 0.88).min(1.0)) * (far + band);
        for r in 0..rows {
            for c in 0..cols {
                let i = r * cols + c;
                let d = (c as f32 + 0.5 - ox).hypot((r as f32 + 0.5 - oy) * 2.0);
                // A wobbly front, so the bloom isn't a perfect circle.
                let ang = (r as f32 * 2.0 - oy * 2.0).atan2(c as f32 - ox);
                let front = radius - d * (1.0 + 0.08 * (ang * 5.0 + t * 1.3).sin());
                out.cells[i] = if front >= band {
                    self.target.cells[i]
                } else if front >= 0.0 {
                    let k = front / band;
                    if hash3(i as i32, 5, 17) < k * k {
                        self.target.cells[i]
                    } else {
                        self.decoding(i, t, k)
                    }
                } else if front > -band * 0.6 && hash3(i as i32, (t / 0.08) as i32, 23) < 0.12 * (1.0 + front / (band * 0.6)) {
                    // sparks just ahead of the front
                    Cell::new(g(if hash3(i as i32, 1, 2) < 0.5 { '.' } else { '*' }), self.tint(i, 1))
                } else {
                    Cell::BLANK
                };
            }
        }
    }

    fn render_scanline(&self, t: f32, p: f32, out: &mut Grid) {
        let (cols, rows) = (out.cols, out.rows);
        let band = (rows as f32 * 0.12).max(2.0);
        let line = ease((p / 0.9).min(1.0)) * (rows as f32 + band + 1.0);
        let lr = line.floor() as isize;
        let slot = (t / 0.07) as i32;
        for r in 0..rows {
            let behind = line - r as f32; // rows the line has passed this one by
            for c in 0..cols {
                let i = r * cols + c;
                out.cells[i] = if behind >= band {
                    self.target.cells[i]
                } else if behind > 1.0 {
                    let k = (behind - 1.0) / (band - 1.0);
                    if hash3(i as i32, 9, 4) < k {
                        self.target.cells[i]
                    } else {
                        self.decoding(i, t, k)
                    }
                } else if r as isize == lr {
                    // the beam itself
                    let pc = self.palette[0];
                    Cell::new(g(if hash3(c as i32, slot, 8) < 0.85 { '═' } else { '─' }), mix(pc, [255, 255, 255], 0.55))
                } else if hash3(i as i32, slot, 12) < 0.035 * (1.0 - (r as f32 - line) / rows as f32) {
                    // faint static still to be decoded
                    Cell::new(g(if hash3(i as i32, slot, 13) < 0.6 { '.' } else { ':' }), mix(self.tint(i, 2), [0, 0, 0], 0.5))
                } else {
                    Cell::BLANK
                };
            }
        }
    }

    fn render_decode(&self, t: f32, p: f32, out: &mut Grid) {
        let (cols, rows) = (out.cols, out.rows);
        let spread = 0.3 * cols as f32;
        let front = ease((p / 0.92).min(1.0)) * (cols as f32 + spread + 4.0);
        // The field fades in during the first fifth.
        let fade = (p / 0.2).min(1.0);
        for r in 0..rows {
            let lag = hash3(r as i32, 3, 31) * 0.6 * spread + noise(r as f32 * 0.15, 1.0) * 0.4 * spread;
            for c in 0..cols {
                let i = r * cols + c;
                let x = front - lag - c as f32; // cols the front has passed this one by
                let tc = self.target.cells[i];
                out.cells[i] = if x >= 3.0 {
                    tc
                } else if x >= 0.0 {
                    // just locked: flash
                    Cell { rgb: mix(tc.rgb, [255, 255, 255], 0.6 * (1.0 - x / 3.0)), ..tc }
                } else if tc.g != 0 || hash3(i as i32, 2, 9) < 0.25 {
                    let mut cell = self.decoding(i, t, 0.0);
                    cell.rgb = mix([0, 0, 0], cell.rgb, fade * (0.45 + 0.35 * density()[tc.g as usize].min(1.0)));
                    cell
                } else {
                    Cell::BLANK
                };
            }
        }
    }

    fn render_dissolve(&self, t: f32, p: f32, out: &mut Grid) {
        let (cols, rows) = (out.cols, out.rows);
        let q = ease((p / 0.9).min(1.0)) * 1.25 - 0.1;
        let slot = (t / 0.05) as i32;
        for r in 0..rows {
            for c in 0..cols {
                let i = r * cols + c;
                // Patches dissolve first, then the speckle between them.
                let th = 0.65 * noise(c as f32 * 0.06, r as f32 * 0.12) + 0.35 * hash3(i as i32, 4, 4);
                out.cells[i] = if q > th + 0.06 {
                    self.target.cells[i]
                } else if q > th {
                    let k = (q - th) / 0.06;
                    Cell { rgb: mix([255, 255, 255], self.target.cells[i].rgb, k), ..self.target.cells[i] }
                } else if hash3(i as i32, slot, 6) < 0.55 {
                    let v = 0.35 + 0.5 * hash3(i as i32, slot, 7);
                    Cell::new(self.noise_glyph(i, t, 0.05), mix([0, 0, 0], self.tint(i, slot), v))
                } else {
                    Cell::BLANK
                };
            }
        }
    }

    fn render_cascade(&self, _t: f32, p: f32, out: &mut Grid) {
        let (cols, rows) = (out.cols, out.rows);
        out.clear();
        let fall = 0.16;
        for c in 0..cols {
            let jit = hash3(c as i32, 7, 7) * 0.07;
            for r in (0..rows).rev() {
                let i = r * cols + c;
                // Bottom row settles first, the top row last.
                let settle = (rows - 1 - r) as f32 / rows as f32 * 0.78 + jit + fall;
                let tc = self.target.cells[i];
                if p >= settle {
                    // landed: a brief flash, then the picture
                    let k = ((p - settle) / 0.05).min(1.0);
                    out.cells[i] = Cell { rgb: mix(mix(self.tint(i, 0), [255, 255, 255], 0.4), tc.rgb, k), ..tc };
                } else if p >= settle - fall && tc.g != 0 && hash3(i as i32, 11, 3) < 0.4 {
                    // falling from the top toward row r
                    let y = (r as f32 * (1.0 - (settle - p) / fall)).floor() as usize;
                    let j = y * cols + c;
                    if out.cells[j].g == 0 {
                        out.cells[j] = Cell::new(tc.g, mix(self.tint(i, 0), [255, 255, 255], 0.2));
                    }
                }
            }
        }
    }
}

/// The centre of the brightest patch of the picture, in cells.
fn brightest(target: &Grid) -> (f32, f32) {
    let d = density();
    let (bw, bh) = (8usize, 4usize);
    let mut best = (f32::MIN, (target.cols as f32 / 2.0, target.rows as f32 / 2.0));
    for by in (0..target.rows).step_by(bh) {
        for bx in (0..target.cols).step_by(bw) {
            let mut s = 0.0;
            for y in by..(by + bh).min(target.rows) {
                for x in bx..(bx + bw).min(target.cols) {
                    let c = target.get(x, y);
                    let v = c.rgb[0].max(c.rgb[1]).max(c.rgb[2]) as f32 / 255.0;
                    s += v * (0.3 + d[c.g as usize]);
                }
            }
            // Prefer the middle a little, so a bright edge doesn't win by a hair.
            let cx = (bx as f32 + bw as f32 / 2.0) / target.cols as f32 - 0.5;
            let cy = (by as f32 + bh as f32 / 2.0) / target.rows as f32 - 0.5;
            let s = s * (1.0 - 0.3 * cx.hypot(cy));
            if s > best.0 {
                best = (s, (bx as f32 + bw as f32 / 2.0, by as f32 + bh as f32 / 2.0));
            }
        }
    }
    best.1
}

/// Intros played back to back over [`IntroConfig::total_length`].
///
/// With n intros, each gets an equal share. All but the first start 20 %
/// into their own timeline (past their empty opening) and all but the last
/// stop at 80 % (before the full picture), and around each hand-over the two
/// cross-dissolve cell by cell, so the picture keeps building up.
pub struct Sequence {
    parts: Vec<Intro>,
    length: f32,
    spare: Grid,
}

/// Share of a segment spent cross-dissolving into the next one.
const OVERLAP: f32 = 0.35;

impl Sequence {
    pub fn new(target: &Grid, ramp: &[u8], cfg: &IntroConfig, kinds: &[Kind]) -> Sequence {
        Sequence {
            parts: kinds.iter().map(|&k| Intro::new(target, ramp, cfg, k)).collect(),
            length: cfg.total_length(),
            spare: Grid::new(target.cols, target.rows),
        }
    }
    pub fn length(&self) -> f32 {
        self.length
    }
    pub fn kinds(&self) -> Vec<Kind> {
        self.parts.iter().map(|p| p.kind()).collect()
    }

    /// Where part `i` is active, and the part of its own timeline it plays.
    fn window(&self, i: usize) -> (f32, f32, f32, f32) {
        let n = self.parts.len();
        let d = self.length / n as f32;
        let x = d * OVERLAP;
        let start = if i == 0 { 0.0 } else { i as f32 * d - x / 2.0 };
        let end = if i + 1 == n { self.length } else { (i + 1) as f32 * d + x / 2.0 };
        let p0 = if i == 0 { 0.0 } else { 0.2 };
        let p1 = if i + 1 == n { 1.0 } else { 0.8 };
        (start, end, p0, p1)
    }

    fn render_part(&mut self, i: usize, t: f32, out: &mut Grid) {
        let (start, end, p0, p1) = self.window(i);
        let p = p0 + (p1 - p0) * ((t - start) / (end - start).max(1e-3)).clamp(0.0, 1.0);
        let part = &mut self.parts[i];
        // stay just inside the part's own timeline, so it keeps drawing
        let tt = (p * part.length()).min(part.length() * 0.9999);
        part.render(tt, out);
    }

    /// Draws the sequence at `t` seconds. Returns false once it is over.
    pub fn render(&mut self, t: f32, out: &mut Grid) -> bool {
        if t >= self.length || self.parts.is_empty() {
            return false;
        }
        let n = self.parts.len();
        let d = self.length / n as f32;
        let x = d * OVERLAP;
        let i = ((t / d) as usize).min(n - 1);
        // the hand-over nearest t, if t is inside its cross-dissolve
        let (a, b, f) = if i + 1 < n && t > (i + 1) as f32 * d - x / 2.0 {
            (i, i + 1, (t - ((i + 1) as f32 * d - x / 2.0)) / x)
        } else if i > 0 && t < i as f32 * d + x / 2.0 {
            (i - 1, i, (t - (i as f32 * d - x / 2.0)) / x)
        } else {
            self.render_part(i, t, out);
            return true;
        };
        let mut spare = std::mem::replace(&mut self.spare, Grid::new(0, 0));
        if spare.cols != out.cols || spare.rows != out.rows {
            spare = Grid::new(out.cols, out.rows);
        }
        self.render_part(a, t, out);
        self.render_part(b, t, &mut spare);
        let f = ease(f.clamp(0.0, 1.0));
        let cols = out.cols;
        for (k, (o, s)) in out.cells.iter_mut().zip(&spare.cells).enumerate() {
            // A blotchy dissolve decided per 4x4 tile: rain's coarse blocks
            // (up to 4x4, aligned) then always come from one side whole.
            let (tx, ty) = ((k % cols) / 4, (k / cols) / 4);
            let th = 0.7 * noise(tx as f32 * 0.35 + 41.0, ty as f32 * 0.7) + 0.3 * hash3(tx as i32, ty as i32, 4);
            if th < f {
                *o = *s;
            }
        }
        self.spare = spare;
        true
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
        let mut intro = Intro::new(&t, &indices(DEFAULT_RAMP), &cfg, Kind::Rain);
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

    #[test]
    fn rain_takes_the_wallpaper_palette_unless_green() {
        let t = target();
        let mut out = Grid::new(t.cols, t.rows);
        let greenish = |g: &Grid| g.cells.iter().filter(|c| c.g != 0).all(|c| c.rgb[1] > c.rgb[0] && c.rgb[1] > c.rgb[2]);
        let cfg = IntroConfig { rain_palette: "green".into(), ..Default::default() };
        Intro::new(&t, &indices(DEFAULT_RAMP), &cfg, Kind::Rain).render(0.5, &mut out);
        assert!(out.cells.iter().any(|c| c.g != 0));
        assert!(greenish(&out));
        Intro::new(&t, &indices(DEFAULT_RAMP), &IntroConfig::default(), Kind::Rain).render(0.5, &mut out);
        assert!(out.cells.iter().any(|c| c.g != 0));
        assert!(!greenish(&out), "the picture is orange: no green rain");
    }

    #[test]
    fn palette_finds_dominant_colours() {
        let mut t = target(); // orange block on blank
        for y in 0..5 {
            for x in 0..120 {
                t.set(x, y, Cell::new(g('#'), [20, 60, 200]));
            }
        }
        let p = palette(&t, 5);
        assert_eq!(p.len(), 5);
        let orange = |c: &[u8; 3]| c[0] > c[1] && c[1] > c[2];
        let blue = |c: &[u8; 3]| c[2] > c[0] && c[2] > c[1];
        assert!(orange(&p[0]), "the biggest area comes first: {p:?}");
        assert!(p.iter().any(blue));
        assert!(p.iter().all(|c| c.iter().any(|&v| v >= 150)), "lifted to read: {p:?}");
    }

    #[test]
    fn every_intro_plays_2_to_4_seconds_and_ends_on_the_picture() {
        let t = target();
        let cfg = IntroConfig::default();
        for name in KINDS {
            let k = Kind::parse(name).unwrap();
            assert_eq!(k.name(), name);
            let mut intro = Intro::new(&t, &indices(DEFAULT_RAMP), &cfg, k);
            assert!((2.0..=4.0).contains(&intro.length()), "{name}: {}", intro.length());
            let mut out = Grid::new(t.cols, t.rows);
            let mut changes = 0;
            let mut last = out.clone();
            let mut tt = 0.0;
            while tt < intro.length() {
                assert!(intro.render(tt, &mut out), "{name} at {tt}");
                changes += (out != last) as usize;
                last = out.clone();
                tt += 1.0 / 30.0;
            }
            assert!(changes > 30, "{name} animates ({changes} changed frames)");
            // it never shows green when the picture has none
            assert!(!out.cells.iter().any(|c| c.g != 0 && c.rgb[1] > 150 && c.rgb[0] < 100 && c.rgb[2] < 100), "{name}");
            // close to the end, the picture is (nearly) all there
            intro.render(intro.length() * 0.995, &mut out);
            let same = out.cells.iter().zip(&t.cells).filter(|(a, b)| a.g == b.g).count();
            assert!(same as f32 > 0.9 * t.cells.len() as f32, "{name}: {same}");
            assert!(!intro.render(intro.length(), &mut out));
        }
    }

    #[test]
    fn random_sequences_chain_2_or_3_different_intros_over_4_to_6_seconds() {
        let cfg = IntroConfig::default();
        assert!((4.0..=6.0).contains(&cfg.total_length()));
        let mut lens = std::collections::HashSet::new();
        let mut firsts = std::collections::HashSet::new();
        for seed in 0..300 {
            let seq = cfg.sequence(seed);
            assert!((2..=3).contains(&seq.len()), "{seq:?}");
            let set: std::collections::HashSet<_> = seq.iter().collect();
            assert_eq!(set.len(), seq.len(), "no repeats: {seq:?}");
            lens.insert(seq.len());
            firsts.insert(seq[0]);
        }
        assert_eq!(lens.len(), 2);
        assert_eq!(firsts.len(), 6, "any intro can open");
        let fixed = IntroConfig { style: "rain, decode, bloom".into(), ..Default::default() };
        assert_eq!(fixed.sequence(9), vec![Kind::Rain, Kind::Decode, Kind::Bloom]);
        let one = IntroConfig { style: "random-one".into(), ..Default::default() };
        assert!((0..50).all(|s| one.sequence(s).len() == 1));
        assert_eq!(IntroConfig { style: "scanline".into(), ..Default::default() }.sequence(3), vec![Kind::Scanline]);
    }

    #[test]
    fn a_sequence_builds_up_continuously_and_ends_on_the_picture() {
        let t = target();
        let cfg = IntroConfig { style: "rain,decode,bloom".into(), ..Default::default() };
        let kinds = cfg.sequence(1);
        let mut seq = Sequence::new(&t, &indices(DEFAULT_RAMP), &cfg, &kinds);
        assert_eq!(seq.kinds(), kinds);
        let mut out = Grid::new(t.cols, t.rows);
        let (mut tt, mut changed, mut last) = (0.0, 0, out.clone());
        let mut matching = Vec::new();
        while tt < seq.length() {
            assert!(seq.render(tt, &mut out));
            changed += (out != last) as usize;
            last = out.clone();
            matching.push(out.cells.iter().zip(&t.cells).filter(|(a, b)| a.g == b.g).count() as f32 / t.cells.len() as f32);
            tt += 1.0 / 30.0;
        }
        assert!(changed > 100, "animates all the way ({changed} changed frames)");
        // never a full picture before the end: the parts hand over before resolving
        let n = matching.len();
        assert!(matching[..n * 3 / 5].iter().all(|&m| m < 0.98), "{:?}", &matching[..n * 3 / 5]);
        assert!(matching[n - 2] > 0.9);
        assert!(!seq.render(seq.length(), &mut out));
    }

    #[test]
    fn style_picks_random_fixed_or_none() {
        let cfg = IntroConfig::default();
        let picks: std::collections::HashSet<_> = (0..200).map(|s| cfg.kind(s).unwrap()).collect();
        assert_eq!(picks.len(), 6, "random reaches every intro");
        let fixed = IntroConfig { style: "bloom".into(), ..Default::default() };
        assert!((0..20).all(|s| fixed.kind(s) == Some(Kind::Bloom)));
        assert_eq!(IntroConfig { style: "off".into(), ..Default::default() }.kind(1), None);
        assert_eq!(IntroConfig { enabled: false, ..Default::default() }.kind(1), None);
    }
}
