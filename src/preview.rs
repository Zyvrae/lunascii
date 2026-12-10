//! Headless rendering to PNG, for testing without a compositor.

use crate::config::Config;
use crate::grid::Cell;
use crate::render::Painter;
use crate::scene::{Scene, Spec};
use std::path::Path;

pub struct PreviewOptions {
    pub width: u32,
    pub height: u32,
    /// Content frame to show (after the intro).
    pub frame: u32,
    /// Show an intro (an `[intro] style`: one kind, a comma list, `random`),
    /// this far through (0..1), instead of a content frame.
    pub intro: Option<(String, f32)>,
    /// Show the timeline at this many seconds since start (intro included).
    pub time: Option<f32>,
}

/// Renders one frame and returns it as RGB pixels.
pub fn render(spec: &Spec, cfg: &Config, o: &PreviewOptions) -> Result<image::RgbImage, String> {
    let mut cfg = cfg.clone();
    cfg.intro.enabled = cfg.intro.enabled && o.time.is_some();
    if let Some((style, _)) = &o.intro {
        cfg.intro.enabled = true;
        cfg.intro.style = style.clone();
    }
    let cols = (o.width / cfg.display.cell_width.max(2)).max(4) as usize;
    let rows = (o.height / cfg.display.cell_height.max(2)).max(2) as usize;
    let mut scene = Scene::new(spec, cols, rows, &cfg).map_err(|e| e.to_string())?;
    let target = match (o.intro.as_ref(), o.time) {
        (Some((_, at)), _) => *at * scene.intro_length() * 0.9999,
        (None, Some(t)) => t,
        // A content frame: step at the content's own rate.
        (None, None) => scene.intro_length() + o.frame as f32 * scene.interval(scene.intro_length() + 1e-3),
    };
    // Step there at the scene's pace so stateful looks (fire) evolve normally.
    let mut t = 0.0f32;
    while t < target {
        scene.update(t).map_err(|e| e.to_string())?;
        t += scene.interval(t).min(target - t).max(1e-4);
    }
    scene.update(target).map_err(|e| e.to_string())?;
    let mut painter = Painter::new(o.width, o.height, scene.cols(), scene.rows(), cfg.background());
    painter.tone = cfg.tone();
    let mut canvas = vec![0u32; (o.width * o.height) as usize];
    let mut drawn = vec![Cell::INVALID; scene.cols() * scene.rows()];
    painter.paint(&mut canvas, o.width as usize, scene.grid(), &mut drawn, &mut Vec::new());
    let mut img = image::RgbImage::new(o.width, o.height);
    for (p, &c) in img.pixels_mut().zip(&canvas) {
        p.0 = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    }
    Ok(img)
}

pub fn write(spec: &Spec, cfg: &Config, o: &PreviewOptions, out: &Path) -> Result<(), String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let img = render(spec, cfg, o)?;
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", out.display());
    let file = std::io::BufWriter::new(std::fs::File::create(out).map_err(|e| err(&e))?);
    PngEncoder::new_with_quality(file, CompressionType::Best, FilterType::Adaptive)
        .write_image(img.as_raw(), img.width(), img.height(), image::ExtendedColorType::Rgb8)
        .map_err(|e| err(&e))
}
