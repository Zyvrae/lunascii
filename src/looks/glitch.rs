//! glitch: a word set in a blocky pixel face holds clean, then breaks up in
//! short digital bursts: slices slide sideways and lose registration, cells
//! corrupt. Scaled up so the word spans most of the screen.

use super::Look;
use crate::glyphs::{g, indices};
use crate::grid::{Cell, Grid};
use crate::rng::Mulberry;
use std::f32::consts::PI;

// 5x7 glyphs: the character, then one base-32 digit per row (bit 4 is the left pixel).
const PACKED: &str = concat!(
    "0ehjlphe14c4444e2eh1248v3v2421he426aiv225vgu11he668guhhe7v1248888ehhehhe9ehhf12c",
    "AehhvhhhBuhhuhhuCehgggheDuhhhhhuEvgguggvFvggugggGehgnhhfHhhhvhhhIe44444eJ72222ic",
    "KhikokihLggggggvMhrllhhhNhhpljhhOehhhhhePuhhugggQehhhlidRuhhukihSfgge11uTv444444",
    "UhhhhhheVhhhhha4WhhhlllaXhha4ahhYhha4444Zv1248gv.0000004,0000048:0040040!4444404",
    "?eh12404-000e000'4400000\"aa00000/11248gg&cik8lid+044v440·0004000*04lel40#aavavaa",
    "(2488842)8422248@ehnlngf%op248j3=00v0v00_000000v 0000000"
);

const PERIOD: f32 = 7.0;
const STEPS: f32 = 15.0;
const BURSTS: [(f32, f32, f32); 3] = [(0.8, 1.2, 0.55), (2.75, 3.3, 1.0), (4.85, 5.3, 0.75)];
const NOISE: &str = "▓▒░▚▞▙▟▛▜#%=+";
const INK: [u8; 3] = [235, 236, 242];
const GHOST: [u8; 3] = [255, 70, 96];
const SMEAR: [u8; 3] = [80, 220, 255];
const CORRUPT: [u8; 3] = [255, 80, 200];

fn font_glyph(ch: char) -> Option<[u8; 7]> {
    let cs: Vec<char> = PACKED.chars().collect();
    cs.chunks(8).find(|c| c[0] == ch).map(|c| {
        let mut rows = [0u8; 7];
        for (i, d) in c[1..8].iter().enumerate() {
            rows[i] = d.to_digit(32).unwrap_or(0) as u8;
        }
        rows
    })
}

fn bitmap(text: &str) -> Vec<Vec<u8>> {
    let mut px: Vec<Vec<u8>> = vec![Vec::new(); 7];
    for ch in text.to_uppercase().chars() {
        let gl = font_glyph(ch).or_else(|| font_glyph('?')).unwrap();
        let (mut lo, mut hi) = (4, 0);
        for x in 0..5 {
            if gl.iter().any(|b| b & (16 >> x) != 0) {
                lo = lo.min(x);
                hi = hi.max(x);
            }
        }
        if ch == ' ' {
            lo = 0;
            hi = 2;
        }
        if !px[0].is_empty() {
            px.iter_mut().for_each(|row| row.push(0));
        }
        for y in 0..7 {
            for x in lo..=hi {
                px[y].push(u8::from(gl[y] & (16 >> x) != 0));
            }
        }
    }
    px
}

pub struct Glitch {
    cols: usize,
    rows: usize,
    clean: Vec<u8>,
    y0: i32,
    q: i32,
    out: Vec<Cell>,
    main: Vec<Cell>,
    shift: Vec<i32>,
    noise: Vec<u8>,
}

impl Glitch {
    pub fn new(cols: usize, rows: usize, text: &str) -> Glitch {
        let text = if text.trim().is_empty() { "noise" } else { text };
        let px = bitmap(text);
        let w = px[0].len().max(1);
        // Square pixels: q rows tall and 2q columns wide.
        let q = ((cols as f32 * 0.8 / (2 * w) as f32).min(rows as f32 * 0.55 / 7.0).floor() as usize).max(1);
        let sx = if 2 * q * w <= cols { 2 * q } else { (cols / w).max(1) };
        let x0 = cols.saturating_sub(w * sx) / 2;
        let y0 = rows.saturating_sub(7 * q) / 2;
        let mut clean = vec![0u8; cols * rows];
        for y in 0..7 * q {
            for c in 0..cols {
                let x = c.wrapping_sub(x0) / sx;
                if c >= x0 && x < w && px[y / q][x] == 1 && y0 + y < rows {
                    clean[(y0 + y) * cols + c] = 1;
                }
            }
        }
        Glitch {
            cols,
            rows,
            clean,
            y0: y0 as i32,
            q: q as i32,
            out: vec![Cell::BLANK; cols * rows],
            main: vec![Cell::BLANK; cols * rows],
            shift: vec![0; rows],
            noise: indices(NOISE),
        }
    }

    fn ink(&self, r: i32, c: i32) -> bool {
        r >= 0 && r < self.rows as i32 && c >= 0 && c < self.cols as i32 && self.clean[r as usize * self.cols + c as usize] == 1
    }
}

fn strength(u: f32) -> f32 {
    for (s, e, peak) in BURSTS {
        if u >= s && u < e {
            return peak * (0.35 + 0.65 * (PI * (u - s) / (e - s)).sin());
        }
    }
    0.0
}

impl Look for Glitch {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        let (cols, rows, q, y0) = (self.cols as i32, self.rows as i32, self.q, self.y0);
        let u = t.rem_euclid(PERIOD);
        let step = (u * STEPS + 1e-6).floor();
        let mut rand = Mulberry::new((step as u32).wrapping_mul(7919).wrapping_add(17));
        let mut rnd = || rand.next_f32();
        let mut s = strength(step / STEPS);
        if s > 0.0 && rnd() < 0.12 {
            s = 0.0;
        }
        self.out.fill(Cell::BLANK);
        self.shift.fill(0);
        let block = Cell::new(g('█'), INK);
        if s == 0.0 {
            for (o, &k) in self.out.iter_mut().zip(&self.clean) {
                if k == 1 {
                    *o = block;
                }
            }
            grid.cells.copy_from_slice(&self.out);
            return;
        }
        let bands = 1 + (rnd() * (1.0 + 2.0 * s)) as i32;
        for _ in 0..bands {
            let top = y0 - q + (rnd() * 8.0 * q as f32) as i32;
            let h = (1 + (rnd() * 3.0) as i32) * q;
            let dx = if rnd() < 0.5 { -1 } else { 1 } * (3 + (rnd() * (2.0 + 8.0 * s)) as i32) * q;
            for r in top.max(0)..(top + h).min(rows) {
                self.shift[r as usize] += dx;
            }
        }
        let split = rnd() < 0.4 + 0.5 * s;
        let sub = 0.02 + 0.08 * s * rnd();
        let holes = 0.01 + 0.04 * s;
        for r in 0..rows {
            for c in 0..cols {
                let k = (r * cols + c) as usize;
                if self.ink(r, c - self.shift[r as usize]) {
                    let v = rnd();
                    self.out[k] = if v < sub {
                        Cell::new(self.noise[(rnd() * self.noise.len() as f32) as usize % self.noise.len()], CORRUPT)
                    } else if v < sub + holes {
                        Cell::BLANK
                    } else {
                        block
                    };
                }
            }
        }
        self.main.copy_from_slice(&self.out);
        let bare =
            |main: &[Cell], k: usize, c: i32| main[k].g == 0 && (c == 0 || main[k - 1].g == 0) && (c == cols - 1 || main[k + 1].g == 0);
        if split {
            for r in 0..rows {
                if self.shift[r as usize].abs() < 5 * q {
                    continue;
                }
                for c in 0..cols {
                    let k = (r * cols + c) as usize;
                    if bare(&self.main, k, c) && self.ink(r, c) {
                        self.out[k] = Cell::new(g('▒'), GHOST);
                    }
                }
            }
        }
        let smears = if rnd() < 0.45 * s { 1 + (rnd() * 2.0) as i32 } else { 0 };
        for _ in 0..smears {
            let r = (y0 + (rnd() * 7.0 * q as f32) as i32).clamp(0, rows - 1);
            let mut c = (rnd() * cols as f32) as i32;
            while c < cols - 1 && self.out[(r * cols + c) as usize].g != g('█') {
                c += 1;
            }
            let len = (4 + (rnd() * 14.0 * s) as i32) * q;
            for j in 1..=len {
                if c + j >= cols {
                    break;
                }
                let ch = if j > len - 2 * q {
                    '░'
                } else if j > len - 5 * q {
                    '▒'
                } else {
                    '▓'
                };
                for dr in 0..q {
                    if r + dr < rows {
                        self.out[((r + dr) * cols + c + j) as usize] = Cell::new(g(ch), SMEAR);
                    }
                }
            }
        }
        let blocks = if rnd() < 0.5 * s { 1 + (rnd() * 2.0) as i32 } else { 0 };
        for _ in 0..blocks {
            let bw = (3 + (rnd() * 10.0) as i32) * q;
            let bh = (1 + (rnd() * 2.0) as i32) * q;
            let br = y0 + (rnd() * 7.0 * q as f32) as i32;
            let bc = (rnd() * (cols - bw).max(1) as f32) as i32;
            let dr = ((rnd() * 5.0) as i32 - 2) * q;
            let dc = ((rnd() * 21.0) as i32 - 10) * q;
            for r in br.max(0)..(br + bh).min(rows) {
                for c in bc.max(0)..(bc + bw).min(cols) {
                    let from = self.ink(r + dr, c + dc);
                    self.out[(r * cols + c) as usize] = if from {
                        if rnd() < 0.3 {
                            Cell::new(g('▓'), INK)
                        } else {
                            block
                        }
                    } else if rnd() < 0.15 * s {
                        Cell::new(g('░'), SMEAR)
                    } else {
                        Cell::BLANK
                    };
                }
            }
        }
        if rnd() < 0.5 * s {
            let r = y0 - q + (rnd() * 9.0 * q as f32) as i32;
            let a = (rnd() * cols as f32 * 0.6) as i32;
            let len = 6 + (rnd() * cols as f32 * 0.5) as i32;
            let ch = ['▀', '▄', '─', '═'][(rnd() * 4.0) as usize % 4];
            if r >= 0 && r < rows {
                for c in a..(a + len).min(cols) {
                    let k = (r * cols + c) as usize;
                    if self.out[k].g == 0 || rnd() < 0.5 {
                        self.out[k] = Cell::new(g(ch), SMEAR);
                    }
                }
            }
        }
        if s > 0.7 && rnd() < 0.25 {
            let dir = if rnd() < 0.5 { q } else { -q };
            self.main.copy_from_slice(&self.out);
            for r in 0..rows {
                let from = r - dir;
                for c in 0..cols {
                    self.out[(r * cols + c) as usize] =
                        if from >= 0 && from < rows { self.main[(from * cols + c) as usize] } else { Cell::BLANK };
                }
            }
        }
        grid.cells.copy_from_slice(&self.out);
    }
    fn fps(&self) -> f32 {
        STEPS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pixel_font_parses() {
        assert_eq!(font_glyph('A'), Some([14, 17, 17, 31, 17, 17, 17]));
        assert!(font_glyph(' ').is_some());
        let b = bitmap("hi");
        assert_eq!(b.len(), 7);
        assert!(b[0].len() >= 5);
    }
}
