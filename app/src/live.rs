//! A live ASCII view: the wallpaper's own scene and painter, drawn into an
//! egui texture. Previews show the wallpaper exactly as the player would draw
//! it at 1920x1080, scaled to the view.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use lunascii::config::Config;
use lunascii::grid::Cell;
use lunascii::render::Painter;
use lunascii::scene::{Scene, Spec};
use std::time::Instant;

/// The screen previews stand in for.
const SCREEN: (u32, u32) = (1920, 1080);

pub struct Live {
    pub spec: Spec,
    scene: Scene,
    painter: Painter,
    canvas: Vec<u32>,
    drawn: Vec<Cell>,
    rgba: Vec<u8>,
    size: (u32, u32),
    t0: Instant,
    /// Scene time of the last update.
    last: f32,
    tex: Option<TextureHandle>,
    /// Settings this was built with (scene-shaping ones only).
    key: String,
    pub paused: bool,
    paused_at: f32,
    force_redraw: bool,
}

/// The settings that need a new scene when they change (the rest are
/// applied to the painter in place).
pub fn scene_key(cfg: &Config, intro: bool) -> String {
    let d = &cfg.display;
    format!(
        "{}|{}|{}|{}x{}|{}|{}|{}|{}|{}",
        d.style, d.tint, d.charset, d.cell_width, d.cell_height, intro && cfg.intro.enabled, cfg.intro.style, cfg.intro.rain_palette, cfg.intro.still_rescramble, d.foreground
    )
}

impl Live {
    /// A view of `spec`, `w × h` pixels, playing the intro first if `intro`.
    pub fn new(spec: &Spec, cfg: &Config, w: u32, h: u32, intro: bool) -> Result<Live, String> {
        let mut c = cfg.clone();
        c.intro.enabled = intro && cfg.intro.enabled;
        let cols = (SCREEN.0 / cfg.display.cell_width.max(2)).max(4) as usize;
        let rows = (SCREEN.1 / cfg.display.cell_height.max(2)).max(2) as usize;
        let scene = Scene::new(spec, cols, rows, &c).map_err(|e| e.to_string())?;
        let (w, h) = (w.max(16), h.max(9));
        let mut painter = Painter::new(w, h, scene.cols(), scene.rows(), cfg.background());
        painter.tone = cfg.tone();
        Ok(Live {
            spec: spec.clone(),
            drawn: vec![Cell::INVALID; scene.cols() * scene.rows()],
            scene,
            painter,
            canvas: vec![0; (w * h) as usize],
            rgba: vec![0; (w * h * 4) as usize],
            size: (w, h),
            t0: Instant::now(),
            last: -1.0,
            tex: None,
            key: scene_key(cfg, intro),
            paused: false,
            paused_at: 0.0,
            force_redraw: false,
        })
    }

    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Restyles in place (brightness, contrast, saturation, background).
    pub fn set_tone(&mut self, cfg: &Config) {
        let tone = cfg.tone();
        if tone != self.painter.tone || cfg.background() != self.painter.bg {
            self.painter.tone = tone;
            self.painter.bg = cfg.background();
            self.drawn.fill(Cell::INVALID);
            self.last = -1.0;
            self.force_redraw = true;
        }
    }

    pub fn set_paused(&mut self, p: bool) {
        if p && !self.paused {
            self.paused_at = self.t0.elapsed().as_secs_f32();
        } else if !p && self.paused {
            self.t0 = Instant::now() - std::time::Duration::from_secs_f32(self.paused_at);
        }
        self.paused = p;
    }

    fn now(&self) -> f32 {
        if self.paused {
            self.paused_at
        } else {
            self.t0.elapsed().as_secs_f32()
        }
    }

    /// Steps the scene if it is due and refreshes the texture. Returns the
    /// texture and how long until the next step (None: nothing will change).
    pub fn tick(&mut self, ctx: &egui::Context, name: &str) -> (egui::TextureId, Option<f32>) {
        let t = self.now();
        let due = self.last < 0.0 || t - self.last >= self.scene.interval(self.last.max(0.0)) * 0.98;
        if due && !(self.paused && self.last >= 0.0 && !self.force_redraw) {
            let _ = self.scene.update(t);
            self.last = t;
            let n = self.painter.paint(&mut self.canvas, self.size.0 as usize, self.scene.grid(), &mut self.drawn, &mut Vec::new());
            if n > 0 || self.tex.is_none() {
                for (o, &p) in self.rgba.chunks_exact_mut(4).zip(&self.canvas) {
                    o.copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
                }
                let img = ColorImage::from_rgba_unmultiplied([self.size.0 as usize, self.size.1 as usize], &self.rgba);
                match &mut self.tex {
                    Some(tex) => tex.set(img, TextureOptions::LINEAR),
                    None => self.tex = Some(ctx.load_texture(name, img, TextureOptions::LINEAR)),
                }
            }
            self.force_redraw = false;
        }
        let id = self.tex.as_ref().map(|t| t.id()).unwrap_or_default();
        if self.paused || self.scene.is_static(t) {
            return (id, None);
        }
        let next = (self.last + self.scene.interval(self.last) - t).max(0.0);
        (id, Some(next))
    }
}
