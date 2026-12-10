//! Paints a grid into a pixel buffer (XRGB8888 or RGB565), touching only
//! cells that differ from what that buffer already shows.

use crate::atlas::Atlas;
use crate::grid::{Cell, Grid};

pub type Rect = [i32; 4]; // x, y, w, h

pub struct Painter {
    pub cols: usize,
    pub rows: usize,
    xs: Vec<u32>,
    ys: Vec<u32>,
    cw: u32,
    ch: u32,
    atlases: Vec<(u8, Atlas)>,
    pub bg: [u8; 3],
    /// Colour grading applied to every glyph as it is drawn.
    pub tone: Tone,
}

/// Brightness, contrast and saturation, applied at draw time so they can be
/// changed without reconverting. `mono` draws every glyph in one colour,
/// shaded by the glyph's own brightness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub mono: Option<[u8; 3]>,
}

impl Default for Tone {
    fn default() -> Self {
        Tone { brightness: 1.0, contrast: 1.0, saturation: 1.0, mono: None }
    }
}

impl Tone {
    pub fn is_identity(&self) -> bool {
        *self == Tone::default()
    }

    /// The colour a cell background `c` is drawn in: graded like glyphs but
    /// without the contrast stretch, which would crush dark tints to black.
    pub fn apply_bg(&self, c: [u8; 3]) -> [u8; 3] {
        Tone { contrast: 1.0, ..*self }.apply(c)
    }

    /// The colour a glyph of colour `c` is drawn in.
    pub fn apply(&self, c: [u8; 3]) -> [u8; 3] {
        if self.is_identity() {
            return c;
        }
        let f = |x: u8| x as f32 / 255.0;
        let (mut r, mut g, mut b) = (f(c[0]), f(c[1]), f(c[2]));
        if let Some(m) = self.mono {
            let v = r.max(g).max(b);
            let k = 0.35 + 0.65 * v;
            (r, g, b) = (f(m[0]) * k, f(m[1]) * k, f(m[2]) * k);
        } else {
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let s = self.saturation;
            (r, g, b) = (l + (r - l) * s, l + (g - l) * s, l + (b - l) * s);
        }
        let k = self.contrast;
        let bri = self.brightness;
        let out = |x: f32| ((((x - 0.5) * k + 0.5) * bri).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        [out(r), out(g), out(b)]
    }
}

/// A pixel format the painter can write.
pub trait Pixel: Copy {
    fn rgb(r: u32, g: u32, b: u32) -> Self;
}

impl Pixel for u32 {
    #[inline]
    fn rgb(r: u32, g: u32, b: u32) -> u32 {
        0xff00_0000 | r << 16 | g << 8 | b
    }
}

/// RGB565: half the memory, and glyph colours are 5-bit already.
impl Pixel for u16 {
    #[inline]
    fn rgb(r: u32, g: u32, b: u32) -> u16 {
        ((r >> 3) << 11 | (g >> 2) << 5 | b >> 3) as u16
    }
}

impl Painter {
    /// A painter for a `width × height` pixel buffer showing `cols × rows`
    /// cells. Cells are spread over the whole buffer; their widths differ by
    /// at most one pixel when the sizes don't divide evenly.
    pub fn new(width: u32, height: u32, cols: usize, rows: usize, bg: [u8; 3]) -> Painter {
        let xs = (0..=cols).map(|c| (c as u64 * width as u64 / cols as u64) as u32).collect();
        let ys = (0..=rows).map(|r| (r as u64 * height as u64 / rows as u64) as u32).collect();
        let cw = (width / cols as u32).max(1);
        let ch = (height / rows as u32).max(1);
        Painter { cols, rows, xs, ys, cw, ch, atlases: Vec::new(), bg, tone: Tone::default() }
    }

    fn atlas(&mut self, k: u8) -> usize {
        if let Some(i) = self.atlases.iter().position(|(s, _)| *s == k) {
            return i;
        }
        self.atlases.push((k, Atlas::new(self.cw * k as u32, self.ch * k as u32)));
        self.atlases.len() - 1
    }

    /// Draws every cell of `grid` that differs from `drawn` (the buffer's
    /// current content, updated here) and appends damaged rectangles.
    /// Returns the number of cells drawn.
    pub fn paint<P: Pixel>(&mut self, canvas: &mut [P], stride: usize, grid: &Grid, drawn: &mut [Cell], damage: &mut Vec<Rect>) -> usize {
        debug_assert_eq!(grid.cols, self.cols);
        debug_assert_eq!(grid.rows, self.rows);
        let bg = self.bg;
        let mut count = 0;
        for r in 0..self.rows {
            for c in 0..self.cols {
                let i = r * self.cols + c;
                let cell = grid.cells[i];
                if drawn[i] == cell {
                    continue;
                }
                drawn[i] = cell;
                if cell.scale == 0 {
                    continue; // covered by a block anchored elsewhere
                }
                let k = cell.scale as usize;
                let (x0, x1) = (self.xs[c], self.xs[(c + k).min(self.cols)]);
                let (y0, y1) = (self.ys[r], self.ys[(r + k).min(self.rows)]);
                let ai = self.atlas(cell.scale);
                let atlas = &mut self.atlases[ai].1;
                let (aw, ah) = (atlas.w, atlas.h);
                let mask = atlas.mask(cell.g);
                let fg = self.tone.apply(cell.rgb);
                let cbg = if cell.bg == [0, 0, 0] { bg } else { self.tone.apply_bg(cell.bg) };
                draw_cell(canvas, stride, [x0, y0, x1, y1], mask, aw, ah, fg, cbg);
                count += 1;
                let rect = [x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32];
                match damage.last_mut() {
                    Some(l) if l[1] == rect[1] && l[3] == rect[3] && l[0] + l[2] == rect[0] => l[2] += rect[2],
                    _ => damage.push(rect),
                }
            }
        }
        count
    }
}

/// Blends the glyph mask over the background, centred in the cell box. Boxes
/// can be a pixel larger than the mask (when the screen doesn't divide
/// evenly); the mask's edge pixels are repeated into that slack so block
/// glyphs tile without seams.
#[allow(clippy::too_many_arguments)]
fn draw_cell<P: Pixel>(canvas: &mut [P], stride: usize, b: [u32; 4], mask: &[u8], aw: u32, ah: u32, fg: [u8; 3], bg: [u8; 3]) {
    let [x0, y0, x1, y1] = b;
    let (bw, bh) = (x1 - x0, y1 - y0);
    let ox = (bw as i32 - aw as i32) / 2;
    let oy = (bh as i32 - ah as i32) / 2;
    let (fr, fgc, fb) = (fg[0] as u32, fg[1] as u32, fg[2] as u32);
    let (br, bgc, bb) = (bg[0] as u32, bg[1] as u32, bg[2] as u32);
    let (fgp, bgp) = (P::rgb(fr, fgc, fb), P::rgb(br, bgc, bb));
    for y in 0..bh {
        let row = &mut canvas[(y0 + y) as usize * stride + x0 as usize..][..bw as usize];
        let my = (y as i32 - oy).clamp(0, ah as i32 - 1);
        let mrow = &mask[my as usize * aw as usize..][..aw as usize];
        for (x, px) in row.iter_mut().enumerate() {
            let mx = (x as i32 - ox).clamp(0, aw as i32 - 1);
            let a = mrow[mx as usize] as u32;
            *px = match a {
                0 => bgp,
                255 => fgp,
                a => {
                    let n = 255 - a;
                    P::rgb((fr * a + br * n) / 255, (fgc * a + bgc * n) / 255, (fb * a + bb * n) / 255)
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glyphs::g;

    #[test]
    fn paints_only_changed_cells_and_blocks() {
        let (w, h) = (40u32, 40u32);
        let mut p = Painter::new(w, h, 4, 2, [0, 0, 0]);
        let mut canvas = vec![0u32; (w * h) as usize];
        let mut drawn = vec![Cell::INVALID; 8];
        let mut grid = Grid::new(4, 2);
        let mut dmg = Vec::new();
        assert_eq!(p.paint(&mut canvas, w as usize, &grid, &mut drawn, &mut dmg), 8);
        assert_eq!(dmg.len(), 2, "rows merge into one rect each");
        dmg.clear();
        assert_eq!(p.paint(&mut canvas, w as usize, &grid, &mut drawn, &mut dmg), 0);
        assert!(dmg.is_empty());
        grid.set(1, 0, Cell::new(g('█'), [255, 0, 0]));
        assert_eq!(p.paint(&mut canvas, w as usize, &grid, &mut drawn, &mut dmg), 1);
        assert_eq!(dmg, vec![[10, 0, 10, 20]]);
        assert_eq!(canvas[5 * w as usize + 15], 0xffff0000);
        assert_eq!(canvas[5 * w as usize + 5], 0xff000000);
        // a 2x2 block drawn from one anchor
        grid.set_block(2, 0, 2, g('█'), [0, 255, 0]);
        dmg.clear();
        assert_eq!(p.paint(&mut canvas, w as usize, &grid, &mut drawn, &mut dmg), 1);
        assert_eq!(canvas[35 * w as usize + 35], 0xff00ff00);
    }

    #[test]
    fn uneven_boxes_have_no_seams_between_blocks() {
        // 3 rows over 50 px: boxes of 16 and 17 px around a 16 px mask
        let (w, h) = (10u32, 50u32);
        let mut p = Painter::new(w, h, 1, 3, [0, 0, 0]);
        let mut canvas = vec![0u32; (w * h) as usize];
        let mut grid = Grid::new(1, 3);
        for r in 0..3 {
            grid.set(0, r, Cell::new(g('█'), [9, 9, 9]));
        }
        p.paint(&mut canvas, w as usize, &grid, &mut vec![Cell::INVALID; 3], &mut Vec::new());
        assert!(canvas.iter().all(|&px| px == 0xff090909));
    }

    #[test]
    fn tone_grades_colours() {
        let id = Tone::default();
        assert_eq!(id.apply([10, 200, 30]), [10, 200, 30]);
        let sat = Tone { saturation: 1.5, ..id };
        let c = sat.apply([100, 150, 100]);
        assert!(c[1] > 150 && c[0] < 100, "{c:?}");
        let grey = Tone { saturation: 0.0, ..id }.apply([200, 50, 50]);
        assert!(grey[0] == grey[1] && grey[1] == grey[2]);
        let bright = Tone { brightness: 1.2, ..id }.apply([100, 100, 100]);
        assert_eq!(bright, [120, 120, 120]);
        let con = Tone { contrast: 2.0, ..id };
        assert!(con.apply([200, 200, 200])[0] > 200 && con.apply([60, 60, 60])[0] < 60);
        let mono = Tone { mono: Some([200, 100, 0]), ..id };
        assert_eq!(mono.apply([255, 0, 0]), [200, 100, 0]);
        assert!(mono.apply([40, 40, 40])[0] < 200);
    }

    #[test]
    fn rgb565_matches_xrgb_at_5_bits() {
        let (w, h) = (16u32, 32u32);
        let mut grid = Grid::new(2, 2);
        grid.set(0, 0, Cell::new(g('@'), [248, 128, 64]));
        grid.set(1, 1, Cell::new(g('█'), [255, 255, 255]));
        let mut a = vec![0u32; (w * h) as usize];
        let mut b = vec![0u16; (w * h) as usize];
        Painter::new(w, h, 2, 2, [0, 0, 0]).paint(&mut a, w as usize, &grid, &mut vec![Cell::INVALID; 4], &mut Vec::new());
        Painter::new(w, h, 2, 2, [0, 0, 0]).paint(&mut b, w as usize, &grid, &mut vec![Cell::INVALID; 4], &mut Vec::new());
        for (x, y) in a.iter().zip(&b) {
            let r = (x >> 16) & 255;
            let g = (x >> 8) & 255;
            let bl = x & 255;
            assert_eq!(<u16 as Pixel>::rgb(r, g, bl), *y);
        }
        assert_eq!(b[(w * h - 1) as usize], 0xffff);
    }
}
