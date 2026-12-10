//! Surface sizing, kept free of Wayland types so it can be tested: from a
//! layer surface's logical size and scale to buffer pixels and a look grid.

/// Buffer size in physical pixels and the effective scale, or `None` while
/// the surface has no usable size yet (a 0×0 configure means "you choose",
/// and lunascii waits for a real size rather than drawing into nothing).
/// `frac` is a wp_fractional_scale value in 120ths; without it the integer
/// output scale applies.
pub fn buffer(logical: (u32, u32), frac: Option<u32>, int_scale: i32) -> Option<((u32, u32), f32)> {
    let (lw, lh) = logical;
    if lw == 0 || lh == 0 {
        return None;
    }
    let (pw, ph, scale) = match frac {
        Some(f) if f > 0 => {
            let s = f as f32 / 120.0;
            ((lw as f32 * s).round() as u32, (lh as f32 * s).round() as u32, s)
        }
        _ => {
            let k = int_scale.max(1) as u32;
            (lw.saturating_mul(k), lh.saturating_mul(k), k as f32)
        }
    };
    (pw > 0 && ph > 0).then_some(((pw, ph), scale))
}

/// Columns and rows for a look on a `phys` buffer at `scale`, with cells of
/// `cell` logical pixels. Never fewer than 4×2, and never so many that a cell
/// is narrower than 2 or shorter than 3 physical pixels.
pub fn grid(phys: (u32, u32), scale: f32, cell: (u32, u32)) -> (usize, usize) {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let cw = (cell.0.max(2) as f32 * s).max(2.0);
    let ch = (cell.1.max(3) as f32 * s).max(3.0);
    let cols = ((phys.0 as f32 / cw) as usize).max(4);
    let rows = ((phys.1 as f32 / ch) as usize).max(2);
    (cols, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::grid::Cell;
    use crate::render::Painter;
    use crate::scene::{Scene, Spec};

    /// Lays out a 1920x1080 logical output at `scale` and paints a look plus
    /// every glyph onto it, as the wallpaper does after a configure.
    fn paint_at(logical: (u32, u32), frac: Option<u32>, int_scale: i32) -> (u32, u32) {
        let ((pw, ph), scale) = buffer(logical, frac, int_scale).expect("a size");
        let cfg = Config::default();
        let (cols, rows) = grid((pw, ph), scale, (cfg.display.cell_width, cfg.display.cell_height));
        let mut scene = Scene::new(&Spec::Look("plasma"), cols, rows, &cfg).unwrap();
        let mut p = Painter::new(pw, ph, scene.cols(), scene.rows(), [0, 0, 0]);
        let mut canvas = vec![0u32; pw as usize * ph as usize];
        let mut drawn = vec![Cell::INVALID; cols * rows];
        for t in [0.0, 0.5, 1.5, 5.0] {
            scene.update(t).unwrap();
            p.paint(&mut canvas, pw as usize, scene.grid(), &mut drawn, &mut Vec::new());
        }
        // and every glyph the atlas knows, at this cell size
        let mut g = crate::grid::Grid::new(cols, rows);
        for (i, c) in g.cells.iter_mut().enumerate() {
            c.g = (i % crate::glyphs::count()) as u8;
            c.rgb = [200, 100, 50];
        }
        p.paint(&mut canvas, pw as usize, &g, &mut drawn, &mut Vec::new());
        (pw, ph)
    }

    #[test]
    fn fractional_and_integer_scales_lay_out_and_paint() {
        assert_eq!(paint_at((1920, 1080), None, 1), (1920, 1080));
        assert_eq!(paint_at((1536, 864), Some(150), 2), (1920, 1080)); // 1.25
        assert_eq!(paint_at((1280, 720), Some(180), 2), (1920, 1080)); // 1.5
        assert_eq!(paint_at((1920, 1080), None, 2), (3840, 2160));
        assert_eq!(paint_at((1920, 1080), Some(240), 2), (3840, 2160));
        // odd sizes that don't divide evenly
        paint_at((1707, 960), Some(150), 2);
        paint_at((7, 5), Some(150), 2);
        paint_at((1, 1), None, 1);
    }

    #[test]
    fn zero_sized_configure_waits_for_a_real_size() {
        assert_eq!(buffer((0, 0), None, 1), None);
        assert_eq!(buffer((0, 1080), Some(150), 2), None);
        assert_eq!(buffer((1920, 0), None, 2), None);
        // a broken scale falls back to integer scaling instead of 0
        assert_eq!(buffer((1920, 1080), Some(0), 0), Some(((1920, 1080), 1.0)));
    }

    #[test]
    fn grids_keep_cells_at_least_2x3_pixels() {
        assert_eq!(grid((1920, 1080), 1.0, (6, 12)), (320, 90));
        assert_eq!(grid((1920, 1080), 1.25, (6, 12)), (256, 72));
        assert_eq!(grid((3840, 2160), 2.0, (6, 12)), (320, 90));
        assert_eq!(grid((1920, 1080), 1.0, (0, 0)), (960, 360));
        assert_eq!(grid((1920, 1080), f32::NAN, (6, 12)), (320, 90));
        assert_eq!(grid((1, 1), 1.0, (6, 12)), (4, 2));
    }
}
