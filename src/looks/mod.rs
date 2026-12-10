//! Looks that need no input file. The algorithms are ported from
//! bas3line/ascii (MIT, see THIRD_PARTY.md), generalised from their fixed
//! terminal sizes to any grid, and given colour.

use crate::grid::Grid;

mod aurora;
mod fire;
mod glitch;
mod matrix;
mod plasma;
mod scramble;
mod starfield;
mod tunnel;
mod tvstatic;

pub use matrix::MatrixRain;

pub trait Look: Send {
    /// Renders the look at time `t` (seconds since it started) into `grid`.
    /// Times only move forward.
    fn update(&mut self, t: f32, grid: &mut Grid);
    /// How often the picture changes, in frames a second.
    fn fps(&self) -> f32;
}

#[derive(Clone, Debug)]
pub struct LookOptions {
    /// Word shown by `glitch`.
    pub text: String,
    /// Phrases cycled by `scramble`.
    pub phrases: Vec<String>,
}

impl Default for LookOptions {
    fn default() -> Self {
        LookOptions {
            text: "lunascii".into(),
            phrases: [
                "hello, world",
                "decoding the signal",
                "nothing is lost",
                "see you on the other side",
                "convert once, play forever",
                "all is ascii",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        }
    }
}

/// Name, aliases and one-line description of every look.
pub const LOOKS: &[(&str, &[&str], &str)] = &[
    ("matrix", &["matrix-rain", "rain"], "streams of glyphs falling, heavy at the head, thin behind"),
    ("fire", &["doom-fire", "doom"], "the PSX doom fire spread, tongues climbing off a white-hot bed"),
    ("aurora", &[], "an aurora curtain rippling over a treeline under stars"),
    ("plasma", &[], "soft demo-scene interference blobs drifting and pulsing"),
    ("starfield", &["stars", "warp"], "stars rush out from the centre and streak at the edges"),
    ("tunnel", &[], "flying down a tiled tube that bends and twists"),
    ("static", &["tv-static", "tv"], "snow on an old set that tunes into a test card and loses it"),
    ("glitch", &[], "a pixel word that tears into sliding slices in short bursts"),
    ("scramble", &["decode"], "phrases decoding left to right out of flickering glyphs"),
];

/// Resolves a look name or alias to its canonical name.
pub fn canonical(name: &str) -> Option<&'static str> {
    let n = name.trim().to_ascii_lowercase().replace([' ', '_'], "-");
    LOOKS.iter().find(|(k, al, _)| *k == n || al.contains(&n.as_str())).map(|(k, _, _)| *k)
}

pub fn make(name: &str, cols: usize, rows: usize, opts: &LookOptions) -> Option<Box<dyn Look>> {
    Some(match canonical(name)? {
        "matrix" => Box::new(MatrixRain::new(cols, rows)),
        "fire" => Box::new(fire::DoomFire::new(cols, rows)),
        "aurora" => Box::new(aurora::Aurora::new(cols, rows)),
        "plasma" => Box::new(plasma::Plasma::new(cols, rows)),
        "starfield" => Box::new(starfield::Starfield::new(cols, rows)),
        "tunnel" => Box::new(tunnel::Tunnel::new(cols, rows)),
        "static" => Box::new(tvstatic::TvStatic::new(cols, rows)),
        "glitch" => Box::new(glitch::Glitch::new(cols, rows, &opts.text)),
        "scramble" => Box::new(scramble::Scramble::new(cols, rows, &opts.phrases)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_look_renders_something_at_odd_sizes() {
        for (name, _, _) in LOOKS {
            for &(c, r) in &[(64, 20), (240, 67), (37, 11), (8, 4)] {
                let mut look = make(name, c, r, &LookOptions::default()).unwrap();
                let mut g = Grid::new(c, r);
                let mut inked = 0;
                for i in 0..40 {
                    look.update(i as f32 * 0.25, &mut g);
                    inked += g.cells.iter().filter(|c| c.g != 0).count();
                }
                assert!(inked > 0, "{name} at {c}x{r} drew nothing");
            }
        }
    }
    #[test]
    fn aliases_resolve() {
        assert_eq!(canonical("Doom Fire"), Some("fire"));
        assert_eq!(canonical("tv_static"), Some("static"));
        assert_eq!(canonical("nope"), None);
    }
}
