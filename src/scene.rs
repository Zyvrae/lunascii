//! What one surface shows over time: the intro, then a clip or a look.

use crate::clip::{CellStyle, Clip};
use crate::config::Config;
use crate::glyphs::{self, indices, DEFAULT_RAMP};
use crate::grid::Grid;
use crate::intro::{rescramble, session_seed, Sequence, RESCRAMBLE_SLOT, SCRAMBLE};
use crate::looks::{self, Look};
use std::path::{Path, PathBuf};

/// What to play.
#[derive(Clone, Debug, PartialEq)]
pub enum Spec {
    Clip(PathBuf),
    Look(&'static str),
}

impl Spec {
    /// Parses `look:<name>`, a bare look name, or a clip path.
    pub fn parse(s: &str) -> Result<Spec, String> {
        if let Some(n) = s.strip_prefix("look:") {
            return looks::canonical(n).map(Spec::Look).ok_or_else(|| format!("unknown look {n:?}"));
        }
        let p = Path::new(s);
        if p.exists() {
            return Ok(Spec::Clip(p.to_path_buf()));
        }
        looks::canonical(s).map(Spec::Look).ok_or_else(|| format!("{s}: no such clip or look"))
    }
    pub fn to_config_string(&self) -> String {
        match self {
            Spec::Clip(p) => p.display().to_string(),
            Spec::Look(n) => format!("look:{n}"),
        }
    }
}

enum Content {
    Clip { clip: Box<Clip>, style: CellStyle },
    Look(Box<dyn Look>),
}

pub struct Scene {
    content: Content,
    intro: Option<Sequence>,
    intro_len: f32,
    grid: Grid,
    still: bool,
    still_rate: f32,
    scramble: Vec<u8>,
    first: Grid,
}

impl Scene {
    /// A scene for `spec`; looks fill `cols × rows`, clips use their own grid.
    pub fn new(spec: &Spec, cols: usize, rows: usize, cfg: &Config) -> std::io::Result<Scene> {
        let (content, mut grid, ramp) = match spec {
            Spec::Clip(p) => {
                let mut clip = Clip::open(p)?;
                if !cfg.display.charset.trim().is_empty() {
                    match glyphs::charset(&cfg.display.charset) {
                        Ok(gl) => clip.use_glyphs(&gl),
                        Err(e) => eprintln!("lunascii: display.charset: {e}; using the clip's own"),
                    }
                }
                let (c, r) = (clip.header.cols as usize, clip.header.rows as usize);
                let mut g = Grid::new(c, r);
                clip.seek(0)?;
                let style = cfg.cell_style();
                clip.to_grid(&mut g, &style);
                let ramp = clip.ramp_glyphs.clone();
                (Content::Clip { clip: Box::new(clip), style }, g, ramp)
            }
            Spec::Look(name) => {
                let mut look = looks::make(name, cols.max(4), rows.max(2), &cfg.look.options()).expect("canonical look");
                let mut g = Grid::new(cols.max(4), rows.max(2));
                look.update(0.0, &mut g);
                (Content::Look(look), g, indices(DEFAULT_RAMP))
            }
        };
        let still = matches!(&content, Content::Clip { clip, .. } if clip.frames() == 1);
        let first = grid.clone();
        let kinds = cfg.intro.sequence(session_seed());
        let intro = (!kinds.is_empty()).then(|| Sequence::new(&first, &ramp, &cfg.intro, &kinds));
        if intro.is_some() {
            grid.clear();
        }
        Ok(Scene {
            intro_len: intro.as_ref().map_or(0.0, |i| i.length()),
            content,
            intro,
            grid,
            still,
            still_rate: if cfg.intro.still_rescramble { cfg.intro.rescramble } else { 0.0 },
            scramble: indices(SCRAMBLE),
            first,
        })
    }

    pub fn cols(&self) -> usize {
        self.grid.cols
    }
    pub fn rows(&self) -> usize {
        self.grid.rows
    }
    pub fn grid(&self) -> &Grid {
        &self.grid
    }
    /// Seconds of content before it loops: a clip's length, `None` for
    /// looks (endless) and stills.
    pub fn content_length(&self) -> Option<f32> {
        match &self.content {
            Content::Clip { clip, .. } if !self.still => Some(clip.frames() as f32 / clip.header.fps),
            _ => None,
        }
    }
    pub fn is_still(&self) -> bool {
        self.still
    }
    pub fn intro_length(&self) -> f32 {
        self.intro_len
    }

    /// True once nothing will change any more: a still picture after the
    /// intro with idle flicker off.
    pub fn is_static(&self, t: f32) -> bool {
        self.still && self.still_rate <= 0.0 && t >= self.intro_len && self.intro.is_none()
    }

    /// Seconds between updates worth drawing at time `t`.
    pub fn interval(&self, t: f32) -> f32 {
        if t < self.intro_len {
            return 1.0 / 30.0;
        }
        match &self.content {
            _ if self.still => {
                if self.still_rate > 0.0 {
                    RESCRAMBLE_SLOT
                } else {
                    1.0
                }
            }
            Content::Clip { clip, .. } => 1.0 / clip.header.fps,
            Content::Look(l) => 1.0 / l.fps(),
        }
    }

    /// Advances to time `t` (seconds since start) and updates the grid.
    pub fn update(&mut self, t: f32) -> std::io::Result<()> {
        if let Some(intro) = &mut self.intro {
            if t < self.intro_len && intro.render(t, &mut self.grid) {
                return Ok(());
            }
            // The intro is over for good: free it.
            self.intro = None;
        }
        let tc = (t - self.intro_len).max(0.0);
        match &mut self.content {
            Content::Clip { clip, style } => {
                if self.still {
                    self.grid.cells.copy_from_slice(&self.first.cells);
                    rescramble(&mut self.grid, t, self.still_rate, &self.scramble);
                } else {
                    let i = (tc * clip.header.fps).floor() as u64 % clip.frames() as u64;
                    clip.seek(i as u32)?;
                    clip.to_grid(&mut self.grid, style);
                }
            }
            Content::Look(l) => l.update(tc, &mut self.grid),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::{ClipWriter, Header};

    fn still_clip(name: &str) -> PathBuf {
        let (c, r) = (16u16, 8u16);
        let n = c as usize * r as usize;
        let h = Header::new(c, r, 30.0, 1, true, DEFAULT_RAMP, "|/_\\-");
        let p = std::env::temp_dir().join(format!("lunascii-scene-{}-{name}.luna", std::process::id()));
        let f = std::fs::File::create(&p).unwrap();
        let mut w = ClipWriter::new(f, h, 1).unwrap();
        let levels: Vec<u8> = (0..n).map(|i| (i % 20) as u8 + 1).collect();
        let rgb: Vec<u8> = (0..n * 3).map(|i| (i * 37 % 256) as u8).collect();
        w.push(&levels, Some(&rgb)).unwrap();
        w.finish().unwrap();
        p
    }

    #[test]
    fn stills_are_static_after_the_intro_unless_flicker_is_on() {
        let p = still_clip("static");
        let mut cfg = Config::default();
        let mut s = Scene::new(&Spec::Clip(p.clone()), 16, 8, &cfg).unwrap();
        let end = s.intro_length();
        assert!(end > 0.0 && !s.is_static(0.0));
        s.update(end + 0.01).unwrap();
        let a = s.grid().cells.clone();
        assert!(s.is_static(end + 0.01));
        for t in [end + 0.5, end + 7.3, end + 600.0] {
            s.update(t).unwrap();
            assert!(s.grid().cells == a, "a still changed at {t}");
        }
        cfg.intro.still_rescramble = true;
        cfg.intro.rescramble = 0.5;
        let mut s = Scene::new(&Spec::Clip(p.clone()), 16, 8, &cfg).unwrap();
        let end = s.intro_length();
        s.update(end + 0.01).unwrap();
        assert!(!s.is_static(end + 0.01));
        let a = s.grid().cells.clone();
        let changed = (1..40).any(|k| {
            s.update(end + k as f32 * RESCRAMBLE_SLOT).unwrap();
            s.grid().cells != a
        });
        assert!(changed, "opt-in flicker never changed a glyph");
        std::fs::remove_file(p).ok();
    }
}
