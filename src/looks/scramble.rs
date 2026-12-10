//! scramble: a decode effect. Each phrase breaks into flickering glyphs from
//! the left, and the next one settles out of them a letter at a time. On a
//! wallpaper several lines run at once, each out of step with the others.

use super::Look;
use crate::glyphs::{g, indices};
use crate::grid::{Cell, Grid};
use crate::rng::Mulberry;

const GLYPHS: &str = "!<>-_\\/[]{}=+*^?#%&$@0123456789abcdefxyz";
const OUT: f32 = 0.022;
const IN: f32 = 0.05;
const LEAD: f32 = 0.32;
const HOLD: f32 = 1.9;
const SETTLED: [u8; 3] = [215, 255, 225];
const FLICKER: [u8; 3] = [60, 200, 100];

struct Step {
    from: usize,
    to: usize,
    lo: usize,
    hi: usize,
    out: Vec<f32>,
    settle: Vec<f32>,
    end: f32,
}

struct Line {
    row: usize,
    steps: Vec<Step>,
    period: f32,
    offset: f32,
}

pub struct Scramble {
    cols: usize,
    placed: Vec<(Vec<u8>, usize)>,
    lines: Vec<Line>,
    glyphs: Vec<u8>,
}

impl Scramble {
    pub fn new(cols: usize, rows: usize, phrases: &[String]) -> Scramble {
        let list: Vec<String> = if phrases.is_empty() { vec![String::new()] } else { phrases.to_vec() };
        let placed: Vec<(Vec<u8>, usize)> = list
            .iter()
            .map(|p| {
                let s: String = p.chars().take(cols.saturating_sub(4).max(1)).collect();
                let gl = indices(&s);
                let x = (cols - gl.len().min(cols)) / 2;
                (gl, x)
            })
            .collect();
        // One line every three rows down the middle of the screen.
        let n = (rows / 3).clamp(1, 24);
        let top = rows.saturating_sub((n - 1) * 3) / 2;
        let mut lines = Vec::new();
        for l in 0..n {
            let mut rand = Mulberry::new(77 + l as u32 * 131);
            // Each line takes the phrases in its own order.
            let mut order: Vec<usize> = (0..placed.len()).collect();
            for i in (1..order.len()).rev() {
                order.swap(i, rand.below(i + 1));
            }
            let mut at = 0.0;
            let mut steps = Vec::new();
            for i in 0..order.len() {
                let to = order[i];
                let from = order[(i + order.len() - 1) % order.len()];
                let (fa, fb) = (&placed[from], &placed[to]);
                let lo = fa.1.min(fb.1);
                let hi = (fa.1 + fa.0.len()).max(fb.1 + fb.0.len());
                let mut out = Vec::new();
                let mut settle = Vec::new();
                for c in lo..hi {
                    out.push(at + (c - lo) as f32 * OUT + rand.next_f32() * 0.06);
                    settle.push(at + LEAD + (c - lo) as f32 * IN + rand.next_f32() * 0.14);
                }
                let last = settle.iter().cloned().fold(at + LEAD, f32::max);
                at = last + HOLD;
                steps.push(Step { from, to, lo, hi, out, settle, end: at });
            }
            let period = at.max(0.1);
            let offset = steps[0].end - 0.7 + l as f32 * 1.37;
            lines.push(Line { row: top + l * 3, steps, period, offset });
        }
        Scramble { cols, placed, lines, glyphs: indices(GLYPHS) }
    }
}

impl Look for Scramble {
    fn update(&mut self, t: f32, grid: &mut Grid) {
        grid.clear();
        let cols = self.cols;
        for (li, line) in self.lines.iter().enumerate() {
            if line.row >= grid.rows {
                continue;
            }
            let now = (t + line.offset).rem_euclid(line.period);
            let s = line.steps.iter().find(|st| now < st.end).unwrap_or(&line.steps[0]);
            let tick = (now * 20.0).floor() as i32 + li as i32 * 977;
            let char_at = |p: usize, c: usize| {
                let (gl, x) = &self.placed[p];
                if c >= *x && c < x + gl.len() {
                    gl[c - x]
                } else {
                    0
                }
            };
            for c in s.lo..s.hi.min(cols) {
                let k = c - s.lo;
                let (a, b) = (char_at(s.from, c), char_at(s.to, c));
                let cell = if now < s.out[k] {
                    Cell::new(a, SETTLED)
                } else if now >= s.settle[k] {
                    Cell::new(b, SETTLED)
                } else if a == 0 && b == 0 && now < s.out[k] + 0.12 {
                    Cell::BLANK
                } else {
                    let mut h = ((c as u32) ^ (tick as u32).wrapping_mul(0x27d4_eb2d)).wrapping_mul(0x9e37_79b1);
                    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca77);
                    Cell::new(self.glyphs[((h ^ (h >> 13)) as usize) % self.glyphs.len()], FLICKER)
                };
                grid.cells[line.row * cols + c] = cell;
            }
            // A cursor block after the settled text of the current phrase.
            let (gl, x) = &self.placed[s.to];
            let cur = x + gl.len() + 1;
            if now > s.end - HOLD && cur < cols && (now * 2.0) as i32 % 2 == 0 {
                grid.cells[line.row * cols + cur] = Cell::new(g('▌'), FLICKER);
            }
        }
    }
    fn fps(&self) -> f32 {
        20.0
    }
}
