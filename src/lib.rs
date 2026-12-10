//! lunascii: turn any video or photo into a live ASCII wallpaper.
//!
//! The library holds everything but the command line: the converter and clip
//! format, the renderer, intros and looks, and (with the `wayland` feature)
//! the wallpaper player. The `lunascii` binary and the `lunascii-app`
//! settings app are thin front ends over it.

pub mod atlas;
pub mod clip;
pub mod config;
pub mod convert;
pub mod daemon;
pub mod glyphs;
pub mod grid;
pub mod intro;
pub mod layout;
pub mod looks;
pub mod preview;
pub mod render;
pub mod rng;
pub mod scene;
#[cfg(feature = "wayland")]
pub mod wayland;
