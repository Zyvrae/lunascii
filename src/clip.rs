//! The `.luna` clip format.
//!
//! ```text
//! header (little endian)
//!   magic      "LUNA"
//!   version    u8   = 2 (1 is still read)
//!   flags      u8   bit 0: colour
//!   cols, rows u16, u16
//!   fps        f32
//!   frames     u32
//!   ramp       u16 byte length + UTF-8 (darkest .. brightest)
//!   edges      u16 byte length + UTF-8 (v2 only): outline glyphs
//! then per frame
//!   length     u32
//!   data       zstd frame
//! ```
//!
//! A frame decompresses to planes of `cols*rows` bytes: the glyph of each
//! cell, then (colour clips only) its red, green and blue. A glyph byte below
//! the ramp's length is a density level; `ramp length + k` is edge glyph k,
//! drawn along outlines. In v2 the colour is the source colour (players lift
//! it for the glyph and darken it for the cell background); in v1 it was the
//! glyph colour already. Each frame is stored
//! XOR'd against the previous one (frame 0 against zeros), so unchanged cells
//! are runs of zeros that zstd squeezes to almost nothing. Playback decodes one
//! frame at a time into a single reusable buffer.

use crate::glyphs;
use crate::grid::{Cell, Grid};
use std::io::{self, Read, Write};
use std::path::Path;

pub const MAGIC: &[u8; 4] = b"LUNA";
pub const VERSION: u8 = 2;
const FLAG_COLOUR: u8 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub cols: u16,
    pub rows: u16,
    pub fps: f32,
    pub frames: u32,
    pub colour: bool,
    pub ramp: String,
    /// Outline glyphs (v2); empty for none.
    pub edges: String,
    /// Clip format version the header was read from (written: always 2).
    pub version: u8,
}

impl Header {
    pub fn new(cols: u16, rows: u16, fps: f32, frames: u32, colour: bool, ramp: &str, edges: &str) -> Header {
        Header { cols, rows, fps, frames, colour, ramp: ramp.into(), edges: edges.into(), version: VERSION }
    }
    pub fn cells(&self) -> usize {
        self.cols as usize * self.rows as usize
    }
    pub fn frame_bytes(&self) -> usize {
        self.cells() * if self.colour { 4 } else { 1 }
    }
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Streams frames into a `.luna` file.
pub struct ClipWriter<W: Write> {
    out: W,
    header: Header,
    prev: Vec<u8>,
    delta: Vec<u8>,
    level: i32,
    written: u32,
}

impl<W: Write> ClipWriter<W> {
    /// Writes the header; `header.frames` must be the number of frames that
    /// will follow.
    pub fn new(mut out: W, header: Header, level: i32) -> io::Result<Self> {
        if header.cols == 0 || header.rows == 0 || header.frames == 0 {
            return Err(bad("empty clip"));
        }
        let ramp = header.ramp.as_bytes();
        out.write_all(MAGIC)?;
        out.write_all(&[VERSION, if header.colour { FLAG_COLOUR } else { 0 }])?;
        out.write_all(&header.cols.to_le_bytes())?;
        out.write_all(&header.rows.to_le_bytes())?;
        out.write_all(&header.fps.to_le_bytes())?;
        out.write_all(&header.frames.to_le_bytes())?;
        out.write_all(&(ramp.len() as u16).to_le_bytes())?;
        out.write_all(ramp)?;
        let edges = header.edges.as_bytes();
        out.write_all(&(edges.len() as u16).to_le_bytes())?;
        out.write_all(edges)?;
        let n = header.frame_bytes();
        Ok(ClipWriter { out, header, prev: vec![0; n], delta: vec![0; n], level, written: 0 })
    }

    /// Adds a frame. `levels` holds one ramp level per cell; `rgb` (colour
    /// clips only) three bytes per cell.
    pub fn push(&mut self, levels: &[u8], rgb: Option<&[u8]>) -> io::Result<()> {
        let n = self.header.cells();
        if levels.len() != n {
            return Err(bad("frame has the wrong number of cells"));
        }
        if self.written >= self.header.frames {
            return Err(bad("more frames than the header says"));
        }
        let rgb = if self.header.colour {
            let rgb = rgb.ok_or_else(|| bad("colour clip needs colours"))?;
            if rgb.len() != n * 3 {
                return Err(bad("colour plane has the wrong size"));
            }
            Some(rgb)
        } else {
            None
        };
        let mut raw = std::mem::take(&mut self.delta);
        raw[..n].copy_from_slice(levels);
        if let Some(rgb) = rgb {
            for i in 0..n {
                raw[n + i] = rgb[i * 3];
                raw[2 * n + i] = rgb[i * 3 + 1];
                raw[3 * n + i] = rgb[i * 3 + 2];
            }
        }
        // XOR against the previous frame, keeping the plain frame for next time.
        for (r, p) in raw.iter_mut().zip(self.prev.iter_mut()) {
            let plain = *r;
            *r ^= *p;
            *p = plain;
        }
        let packed = zstd::bulk::compress(&raw, self.level)?;
        self.out.write_all(&(packed.len() as u32).to_le_bytes())?;
        self.out.write_all(&packed)?;
        self.delta = raw;
        self.written += 1;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        if self.written != self.header.frames {
            return Err(bad("fewer frames than the header says"));
        }
        self.out.flush()?;
        Ok(self.out)
    }
}

/// A loaded clip: the header plus the compressed frames, decoded one at a time.
pub struct Clip {
    pub header: Header,
    data: Vec<u8>,
    offsets: Vec<(u32, u32)>,
    /// Glyph-table index for each glyph byte: density levels, then edges.
    pub ramp_glyphs: Vec<u8>,
    /// Number of density levels at the start of `ramp_glyphs`.
    density: usize,
    raw: Vec<u8>,
    scratch: Vec<u8>,
    current: Option<u32>,
    dec: zstd::bulk::Decompressor<'static>,
}

impl Clip {
    pub fn open(path: &Path) -> io::Result<Clip> {
        let mut data = Vec::new();
        std::fs::File::open(path)?.read_to_end(&mut data)?;
        Clip::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> io::Result<Clip> {
        let mut p = 0usize;
        let take = |p: &mut usize, n: usize| -> io::Result<&[u8]> {
            let s = data.get(*p..*p + n).ok_or_else(|| bad("truncated clip"))?;
            *p += n;
            Ok(s)
        };
        if take(&mut p, 4)? != MAGIC {
            return Err(bad("not a .luna clip"));
        }
        let vf = take(&mut p, 2)?;
        let version = vf[0];
        if version != 1 && version != 2 {
            return Err(bad(format!("unsupported clip version {}", vf[0])));
        }
        let colour = vf[1] & FLAG_COLOUR != 0;
        let u16at = |s: &[u8]| u16::from_le_bytes([s[0], s[1]]);
        let cols = u16at(take(&mut p, 2)?);
        let rows = u16at(take(&mut p, 2)?);
        let fps = f32::from_le_bytes(take(&mut p, 4)?.try_into().unwrap());
        let frames = u32::from_le_bytes(take(&mut p, 4)?.try_into().unwrap());
        let rl = u16at(take(&mut p, 2)?) as usize;
        let ramp = std::str::from_utf8(take(&mut p, rl)?).map_err(|_| bad("ramp is not UTF-8"))?.to_string();
        let edges = if version >= 2 {
            let el = u16at(take(&mut p, 2)?) as usize;
            std::str::from_utf8(take(&mut p, el)?).map_err(|_| bad("edges are not UTF-8"))?.to_string()
        } else {
            String::new()
        };
        if cols == 0 || rows == 0 || frames == 0 || !(fps > 0.0 && fps <= 240.0) {
            return Err(bad("clip header is out of range"));
        }
        let mut ramp_glyphs = glyphs::parse_ramp(&ramp).map_err(bad)?;
        let density = ramp_glyphs.len();
        for c in edges.chars() {
            ramp_glyphs.push(glyphs::index_of(c).ok_or_else(|| bad("edge glyph not in the table"))?);
        }
        let mut offsets = Vec::with_capacity(frames as usize);
        for _ in 0..frames {
            let len = u32::from_le_bytes(take(&mut p, 4)?.try_into().unwrap());
            let start = p;
            take(&mut p, len as usize)?;
            offsets.push((start as u32, len));
        }
        let header = Header { cols, rows, fps, frames, colour, ramp, edges, version };
        let raw = vec![0; header.frame_bytes()];
        let scratch = raw.clone();
        Ok(Clip { header, data, offsets, ramp_glyphs, density, raw, scratch, current: None, dec: zstd::bulk::Decompressor::new()? })
    }

    pub fn frames(&self) -> u32 {
        self.header.frames
    }

    /// Makes frame `i` current, decoding forward (or from the start when
    /// going back). Cheap when `i` is the next frame, as in playback.
    pub fn seek(&mut self, i: u32) -> io::Result<()> {
        let i = i % self.header.frames;
        if self.current == Some(i) {
            return Ok(());
        }
        let mut next = match self.current {
            Some(c) if c < i => c + 1,
            _ => {
                self.raw.fill(0);
                0
            }
        };
        let n = self.raw.len();
        let mut buf = std::mem::take(&mut self.scratch);
        while next <= i {
            let (o, l) = self.offsets[next as usize];
            let got = self.dec.decompress_to_buffer(&self.data[o as usize..(o + l) as usize], &mut buf)?;
            if got != n {
                self.current = None;
                return Err(bad("frame has the wrong size"));
            }
            for (r, d) in self.raw.iter_mut().zip(buf.iter()) {
                *r ^= *d;
            }
            self.current = Some(next);
            next += 1;
        }
        self.scratch = buf;
        Ok(())
    }

    /// Ramp level of every cell in the current frame.
    pub fn levels(&self) -> &[u8] {
        &self.raw[..self.header.cells()]
    }

    /// Colour of cell `i` in the current frame (None for mono clips).
    #[inline]
    pub fn rgb(&self, i: usize) -> Option<[u8; 3]> {
        if !self.header.colour {
            return None;
        }
        let n = self.header.cells();
        Some([self.raw[n + i], self.raw[2 * n + i], self.raw[3 * n + i]])
    }

    /// Writes the current frame into a grid of the clip's size.
    /// Draws levels with `glyphs` instead of the clip's own ramp; levels are
    /// spread evenly over the new set, whatever its length.
    pub fn use_glyphs(&mut self, glyphs: &[u8]) {
        if glyphs.len() < 2 {
            return;
        }
        let n = self.density.max(2);
        let m = glyphs.len();
        for l in 0..self.density {
            self.ramp_glyphs[l] = glyphs[(l as f32 * (m - 1) as f32 / (n - 1) as f32).round() as usize];
        }
    }

    /// Writes the current frame into a grid of the clip's size. Mono clips
    /// draw in `style.mono`; colour clips are drawn as `style` says.
    pub fn to_grid(&self, grid: &mut Grid, style: &CellStyle) {
        let top = self.ramp_glyphs.len() - 1;
        let source = self.header.version >= 2;
        let dtop = self.density.saturating_sub(1).max(1) as f32;
        let space = self.ramp_glyphs[0];
        for (i, (cell, &lv)) in grid.cells.iter_mut().zip(self.levels()).enumerate() {
            let mut g = self.ramp_glyphs[(lv as usize).min(top)];
            // How bright the cell is, 0..1: its source colour's luma, or the
            // level for mono and v1 clips (edge glyphs count as bright).
            let level = if (lv as usize) < self.density { (lv as f32).min(dtop) / dtop } else { 1.0 };
            *cell = match self.rgb(i) {
                None => {
                    if level < style.black {
                        g = space;
                    }
                    Cell::new(g, style.mono)
                }
                Some(c) => {
                    let lum = if source { (0.2126 * c[0] as f32 + 0.7152 * c[1] as f32 + 0.0722 * c[2] as f32) / 255.0 } else { level };
                    if lum < style.black {
                        g = space;
                    }
                    let fg = if source && style.lift { glyph_colour(c) } else { c };
                    let mut cell = Cell::new(g, fg);
                    if style.tint > 0.0 {
                        // v1 stored lifted colours: estimate the source from the level.
                        let k = if source { style.tint } else { style.tint * (0.25 + 0.75 * level) };
                        cell.bg = darken(c, k);
                    }
                    cell
                }
            };
        }
    }
}

/// How a clip's cells are drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellStyle {
    /// Glyph colour of mono clips.
    pub mono: [u8; 3],
    /// Cell backgrounds: this share of the cell's colour (0: the screen background).
    pub tint: f32,
    /// Lift dark glyph colours toward full value ("colour" style, where the
    /// tinted background carries the picture). Off, glyphs keep the source
    /// colour and the painter's tone boosts it, so they glow on black.
    pub lift: bool,
    /// Cells darker than this (luma, 0..1) become spaces, so the picture
    /// floats out of black.
    pub black: f32,
}

impl CellStyle {
    /// Source colours, no background, no cut-off.
    pub const PLAIN: CellStyle = CellStyle { mono: [200, 208, 200], tint: 0.0, lift: false, black: 0.0 };
}

/// The colour a glyph is drawn in. A glyph covers only part of its cell, so
/// dark colours are lifted toward full value (keeping hue) to read.
#[inline]
pub fn glyph_colour(rgb: [u8; 3]) -> [u8; 3] {
    let m = rgb[0].max(rgb[1]).max(rgb[2]) as f32;
    if m < 1.0 {
        return [0, 0, 0];
    }
    let target = 90.0 + 165.0 * (m / 255.0);
    let k = target / m;
    let q = |c: u8| ((c as f32 * k).min(255.0)) as u8;
    [q(rgb[0]), q(rgb[1]), q(rgb[2])]
}

/// A colour scaled toward black, never quite reaching it (black means "the
/// screen background" to the painter).
#[inline]
pub fn darken(c: [u8; 3], k: f32) -> [u8; 3] {
    let d = [(c[0] as f32 * k) as u8, (c[1] as f32 * k) as u8, (c[2] as f32 * k) as u8];
    if d == [0, 0, 0] {
        [1, 1, 1]
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(colour: bool, frames: u32) -> Header {
        Header::new(7, 3, 24.0, frames, colour, " .:#", "")
    }

    fn frame(k: u8, n: usize) -> (Vec<u8>, Vec<u8>) {
        let levels = (0..n).map(|i| ((i as u8).wrapping_add(k)) % 4).collect();
        let rgb = (0..n * 3).map(|i| (i as u8).wrapping_mul(k + 1)).collect();
        (levels, rgb)
    }

    fn encode(h: &Header, frames: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
        let mut w = ClipWriter::new(Vec::new(), h.clone(), 3).unwrap();
        for (l, c) in frames {
            w.push(l, Some(c)).unwrap();
        }
        w.finish().unwrap()
    }

    #[test]
    fn round_trip_colour_sequential_and_random_access() {
        let h = header(true, 5);
        let frames: Vec<_> = (0..5).map(|k| frame(k, h.cells())).collect();
        let bytes = encode(&h, &frames);
        let mut clip = Clip::from_bytes(bytes).unwrap();
        assert_eq!(clip.header, h);
        // forwards, then backwards (forces a restart), then a wrap-around
        for &i in &[0u32, 1, 2, 3, 4, 2, 0, 4, 7] {
            clip.seek(i).unwrap();
            let k = (i % 5) as usize;
            assert_eq!(clip.levels(), &frames[k].0[..], "levels of frame {i}");
            for c in 0..h.cells() {
                let rgb = clip.rgb(c).unwrap();
                assert_eq!(&rgb[..], &frames[k].1[c * 3..c * 3 + 3]);
            }
        }
    }

    #[test]
    fn round_trip_mono_and_grid() {
        let h = header(false, 2);
        let n = h.cells();
        let mut w = ClipWriter::new(Vec::new(), h.clone(), 3).unwrap();
        let a: Vec<u8> = (0..n).map(|i| (i % 4) as u8).collect();
        w.push(&a, None).unwrap();
        w.push(&a, None).unwrap();
        let mut clip = Clip::from_bytes(w.finish().unwrap()).unwrap();
        clip.seek(1).unwrap();
        assert!(clip.rgb(0).is_none());
        let mut g = Grid::new(7, 3);
        clip.to_grid(&mut g, &CellStyle { mono: [1, 2, 3], ..CellStyle::PLAIN });
        assert_eq!(g.cells[3].g, glyphs::g('#'));
        assert_eq!(g.cells[1].g, glyphs::g('.'));
        assert_eq!(g.cells[0].rgb, [1, 2, 3]);
    }

    #[test]
    fn unchanged_frames_compress_to_almost_nothing() {
        let mut h = header(true, 30);
        h.cols = 200;
        h.rows = 60;
        let mut rng = crate::rng::Mulberry::new(1);
        let mut noise = |n: usize, m: u32| (0..n).map(|_| (rng.next_f32() * m as f32) as u8).collect::<Vec<u8>>();
        let f = (noise(h.cells(), 4), noise(h.cells() * 3, 256));
        let frames = vec![f; 30];
        let bytes = encode(&h, &frames);
        let first = Clip::from_bytes(bytes.clone()).unwrap().offsets[0].1;
        let rest = Clip::from_bytes(bytes).unwrap().offsets[1].1;
        assert!(rest < 64 && rest < first / 10, "repeat frame took {rest} bytes");
    }

    #[test]
    fn rejects_bad_input() {
        let h = header(true, 1);
        let f = frame(0, h.cells());
        let bytes = encode(&h, std::slice::from_ref(&f));
        assert!(Clip::from_bytes(b"NOPE".to_vec()).is_err());
        assert!(Clip::from_bytes(bytes[..bytes.len() - 3].to_vec()).is_err());
        let mut v = bytes.clone();
        v[4] = 9;
        assert!(Clip::from_bytes(v).is_err());
        // writer refuses wrong sizes and frame counts
        let mut w = ClipWriter::new(Vec::new(), h.clone(), 1).unwrap();
        assert!(w.push(&f.0[1..], Some(&f.1)).is_err());
        assert!(w.push(&f.0, None).is_err());
        w.push(&f.0, Some(&f.1)).unwrap();
        assert!(w.push(&f.0, Some(&f.1)).is_err());
        let w2 = ClipWriter::new(Vec::new(), header(true, 2), 1).unwrap();
        assert!(w2.finish().is_err());
    }

    #[test]
    fn glyph_override_spreads_levels() {
        let h = header(false, 1);
        let mut clip = Clip::from_bytes(encode(&h, &[frame(0, 21)])).unwrap();
        clip.use_glyphs(&glyphs::parse_ramp(" #").unwrap());
        assert_eq!(clip.ramp_glyphs, glyphs::parse_ramp("  ##").unwrap());
        clip.use_glyphs(&glyphs::parse_ramp(" .-=+*#%@").unwrap());
        assert_eq!(clip.ramp_glyphs, glyphs::parse_ramp(" =*@").unwrap());
    }
}
