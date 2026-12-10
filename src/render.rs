//! Paints a grid into an XRGB8888 pixel buffer, touching only cells that
//! differ from what that buffer already shows.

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
}

#[inline]
fn pack(c: [u8; 3]) -> u32 {
    0xff00_0000 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32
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
        Painter { cols, rows, xs, ys, cw, ch, atlases: Vec::new(), bg }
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
    pub fn paint(&mut self, canvas: &mut [u32], stride: usize, grid: &Grid, drawn: &mut [Cell], damage: &mut Vec<Rect>) -> usize {
        debug_assert_eq!(grid.cols, self.cols);
        debug_assert_eq!(grid.rows, self.rows);
        let bg = pack(self.bg);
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
                draw_cell(canvas, stride, [x0, y0, x1, y1], mask, aw, ah, pack(cell.rgb), bg, k == 1);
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

/// Fills a cell box with the background and blends the glyph mask on top,
/// centred in the box. Glyphs larger than the box are clipped.
#[allow(clippy::too_many_arguments)]
fn draw_cell(canvas: &mut [u32], stride: usize, b: [u32; 4], mask: &[u8], aw: u32, ah: u32, fg: u32, bg: u32, _fine: bool) {
    let [x0, y0, x1, y1] = b;
    let (bw, bh) = (x1 - x0, y1 - y0);
    let ox = (bw as i32 - aw as i32) / 2;
    let oy = (bh as i32 - ah as i32) / 2;
    let (fr, fgc, fb) = ((fg >> 16) & 255, (fg >> 8) & 255, fg & 255);
    let (br, bgc, bb) = ((bg >> 16) & 255, (bg >> 8) & 255, bg & 255);
    for y in 0..bh {
        let row = &mut canvas[(y0 + y) as usize * stride + x0 as usize..][..bw as usize];
        let my = y as i32 - oy;
        if my < 0 || my >= ah as i32 {
            row.fill(bg);
            continue;
        }
        let mrow = &mask[my as usize * aw as usize..][..aw as usize];
        for (x, px) in row.iter_mut().enumerate() {
            let mx = x as i32 - ox;
            let a = if mx >= 0 && mx < aw as i32 { mrow[mx as usize] as u32 } else { 0 };
            *px = match a {
                0 => bg,
                255 => fg,
                a => {
                    let n = 255 - a;
                    let r = (fr * a + br * n) / 255;
                    let g = (fgc * a + bgc * n) / 255;
                    let bl = (fb * a + bb * n) / 255;
                    0xff00_0000 | r << 16 | g << 8 | bl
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
}
