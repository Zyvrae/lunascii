//! `~/.config/lunascii/config.toml`. Every key is optional.

use crate::convert;
use crate::intro::IntroConfig;
use crate::looks::LookOptions;
use crate::render::Tone;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub wallpaper: Wallpaper,
    pub display: Display,
    pub intro: IntroConfig,
    pub convert: ConvertConfig,
    pub look: LookConfig,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    /// What `lunascii run` plays with no argument: a clip path or `look:<name>`.
    /// `lunascii set` and `lunascii look` update it.
    pub current: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Display {
    /// Cell size for looks, in logical pixels (multiplied by the output scale).
    pub cell_width: u32,
    pub cell_height: u32,
    pub background: String,
    /// Glyph colour for mono clips.
    pub foreground: String,
    /// Buffer format: "auto" (RGB565 from about 1440p up, to stay
    /// light), "xrgb8888" or "rgb565".
    pub pixel_format: String,
    /// "colour" (glyphs in colour over a darkened tint of the same colour, so
    /// the picture reads even where glyphs are sparse), "classic" (coloured
    /// glyphs on the plain background) or "mono" (the foreground colour).
    pub style: String,
    /// In "colour" style, how bright the cell backgrounds are, as a share of
    /// the cell's own colour.
    pub tint: f32,
    /// Glyphs for clips, darkest first, replacing the ones a clip was
    /// converted with: a preset name (see `glyphs::PRESETS`) or the glyphs
    /// themselves. Empty keeps the clip's own.
    pub charset: String,
    /// Colour grading applied while drawing (1.0 leaves colours alone).
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Default for Display {
    fn default() -> Self {
        Display {
            cell_width: 6,
            cell_height: 12,
            background: "#000000".into(),
            foreground: "#c8d0c8".into(),
            pixel_format: "auto".into(),
            style: "colour".into(),
            tint: 0.3,
            charset: String::new(),
            brightness: 1.05,
            contrast: 1.15,
            saturation: 1.25,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ConvertConfig {
    pub cell_width: u32,
    pub cell_height: u32,
    /// Screen size clips are framed for.
    pub width: u32,
    pub height: u32,
    pub ramp: String,
    pub colour: bool,
    pub fps: f32,
    pub max_seconds: f32,
    /// Ordered-dither strength in ramp levels (0 turns it off).
    pub dither: f32,
}

impl Default for ConvertConfig {
    fn default() -> Self {
        let o = convert::Options::default();
        ConvertConfig {
            cell_width: o.cell_w,
            cell_height: o.cell_h,
            width: o.target_w,
            height: o.target_h,
            ramp: o.ramp,
            colour: o.colour,
            fps: o.fps,
            max_seconds: o.max_secs,
            dither: o.dither,
        }
    }
}

impl ConvertConfig {
    pub fn options(&self) -> convert::Options {
        convert::Options {
            cell_w: self.cell_width.max(1),
            cell_h: self.cell_height.max(1),
            target_w: self.width.max(16),
            target_h: self.height.max(16),
            ramp: self.ramp.clone(),
            colour: self.colour,
            fps: self.fps.clamp(1.0, convert::MAX_FPS),
            max_secs: self.max_seconds.clamp(0.1, convert::MAX_SECS),
            dither: self.dither.clamp(0.0, 2.0),
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LookConfig {
    pub text: String,
    pub phrases: Vec<String>,
}

impl Default for LookConfig {
    fn default() -> Self {
        let o = LookOptions::default();
        LookConfig { text: o.text, phrases: o.phrases }
    }
}

impl LookConfig {
    pub fn options(&self) -> LookOptions {
        LookOptions { text: self.text.clone(), phrases: self.phrases.clone() }
    }
}

pub fn parse_colour(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
        .join("lunascii")
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(".local/share"))
        .join("lunascii")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

impl Config {
    pub fn load() -> Result<Config, String> {
        let p = config_path();
        match std::fs::read_to_string(&p) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("{}: {e}", p.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {e}", p.display())),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let p = config_path();
        std::fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
        let s = toml::to_string(self).map_err(|e| e.to_string())?;
        std::fs::write(&p, s).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn background(&self) -> [u8; 3] {
        parse_colour(&self.display.background).unwrap_or([0, 0, 0])
    }
    pub fn foreground(&self) -> [u8; 3] {
        parse_colour(&self.display.foreground).unwrap_or([200, 208, 200])
    }
    pub fn mono(&self) -> bool {
        self.display.style.eq_ignore_ascii_case("mono")
    }
    /// Background tint for clips: zero unless the style is "colour".
    pub fn tint(&self) -> f32 {
        let s = &self.display.style;
        if s.eq_ignore_ascii_case("colour") || s.eq_ignore_ascii_case("color") {
            if self.display.tint.is_finite() {
                self.display.tint.clamp(0.0, 1.0)
            } else {
                0.3
            }
        } else {
            0.0
        }
    }
    pub fn tone(&self) -> Tone {
        let d = &self.display;
        let k = |v: f32| if v.is_finite() { v.clamp(0.0, 3.0) } else { 1.0 };
        Tone {
            brightness: k(d.brightness),
            contrast: k(d.contrast),
            saturation: k(d.saturation),
            mono: self.mono().then(|| self.foreground()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_config_fills_defaults() {
        let c: Config = toml::from_str("[intro]\nspeed = 2.0\n[display]\nbackground = \"#101010\"\n").unwrap();
        assert_eq!(c.intro.speed, 2.0);
        assert!(c.intro.enabled);
        assert_eq!(c.background(), [16, 16, 16]);
        assert_eq!(c.convert.cell_width, 6);
        let s = toml::to_string(&c).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(back.intro.speed, 2.0);
    }
    #[test]
    fn tone_defaults_are_bright_and_saturated() {
        let t = Config::default().tone();
        assert!(t.brightness > 1.0 && t.contrast > 1.0 && t.saturation > 1.0);
        assert!(t.mono.is_none());
        let m: Config = toml::from_str("[display]\nstyle = \"mono\"\nbrightness = -4.0\n").unwrap();
        assert_eq!(m.tone().mono, Some(m.foreground()));
        assert_eq!(m.tone().brightness, 0.0);
    }
    #[test]
    fn colours_parse() {
        assert_eq!(parse_colour("#ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_colour("nope"), None);
    }
}
