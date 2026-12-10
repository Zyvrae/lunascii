//! The `.luna` clip format.
//!
//! ```text
//! header (little endian)
//!   magic      "LUNA"
//!   version    u8   = 1
//!   flags      u8   bit 0: colour
//!   cols, rows u16, u16
//!   fps        f32
//!   frames     u32
//!   ramp       u16 byte length + UTF-8 (darkest .. brightest)
//! then per frame
//!   length     u32
//!   data       zstd frame
//! ```
//!
//! A frame decompresses to planes of `cols*rows` bytes: the ramp level of each
//! cell, then (colour clips only) its red, green and blue. Each frame is stored
//! XOR'd against the previous one (frame 0 against zeros), so unchanged cells
//! are runs of zeros that zstd squeezes to almost nothing. Playback decodes one
//! frame at a time into a single reusable buffer.

use crate::glyphs;
use crate::grid::{Cell, Grid};
use std::io::{self, Read, Write};
use std::path::Path;

pub const MAGIC: &[u8; 4] = b"LUNA";
pub const VERSION: u8 = 1;
const FLAG_COLOUR: u8 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub cols: u16,
    pub rows: u16,
    pub fps: f32,
    pub frames: u32,
    pub colour: bool,
    pub ramp: String,
}

impl Header {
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
    /// Glyph-table index for each ramp level.
    pub ramp_glyphs: Vec<u8>,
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
        if vf[0] != VERSION {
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
        if cols == 0 || rows == 0 || frames == 0 || !(fps > 0.0 && fps <= 240.0) {
            return Err(bad("clip header is out of range"));
        }
        let ramp_glyphs = glyphs::parse_ramp(&ramp).map_err(bad)?;
        let mut offsets = Vec::with_capacity(frames as usize);
        for _ in 0..frames {
            let len = u32::from_le_bytes(take(&mut p, 4)?.try_into().unwrap());
            let start = p;
            take(&mut p, len as usize)?;
            offsets.push((start as u32, len));
        }
        let header = Header { cols, rows, fps, frames, colour, ramp };
        let raw = vec![0; header.frame_bytes()];
        let scratch = raw.clone();
        Ok(Clip { header, data, offsets, ramp_glyphs, raw, scratch, current: None, dec: zstd::bulk::Decompressor::new()? })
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
    pub fn to_grid(&self, grid: &mut Grid, mono: [u8; 3]) {
        let top = self.ramp_glyphs.len() - 1;
        for (i, (cell, &lv)) in grid.cells.iter_mut().zip(self.levels()).enumerate() {
            let g = self.ramp_glyphs[(lv as usize).min(top)];
            *cell = Cell::new(g, self.rgb(i).unwrap_or(mono));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(colour: bool, frames: u32) -> Header {
        Header { cols: 7, rows: 3, fps: 24.0, frames, colour, ramp: " .:#".into() }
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
        clip.to_grid(&mut g, [1, 2, 3]);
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
        let bytes = encode(&h, &[f.clone()]);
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
}
