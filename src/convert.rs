//! `lunascii convert`: decode once, map every frame to glyph levels and
//! colours, write a `.luna` clip.

use crate::clip::{ClipWriter, Header};
use crate::glyphs;
use crate::rng::bayer;
use std::io::{self, BufWriter, Read};
use std::path::Path;
use std::process::{Command, Stdio};

/// Hard limits from the design: at most 30 fps and 10 seconds.
pub const MAX_FPS: f32 = 30.0;
pub const MAX_SECS: f32 = 10.0;

#[derive(Clone, Debug)]
pub struct Options {
    /// Cell size in pixels at the target resolution.
    pub cell_w: u32,
    pub cell_h: u32,
    /// The screen size the clip is framed for (it is cover-cropped to it).
    pub target_w: u32,
    pub target_h: u32,
    pub ramp: String,
    pub colour: bool,
    pub fps: f32,
    pub max_secs: f32,
    /// Stretch the clip's luminance so its darkest and brightest 1 % fill the ramp.
    pub normalize: bool,
    /// Colour changes up to this (per channel) between frames are dropped
    /// when a cell's glyph stays the same: less flicker, smaller files.
    pub stability: u8,
    /// Ordered (Bayer) dither added before quantising, in ramp levels: flat
    /// areas become a fine mix of two neighbouring glyphs instead of one
    /// glyph repeated in rows. 0 turns it off.
    pub dither: f32,
    /// Outline sensitivity: 0 turns edge glyphs off; higher finds fainter
    /// edges (1 is the default).
    pub edges: f32,
    pub zstd_level: i32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            cell_w: 6,
            cell_h: 12,
            target_w: 1920,
            target_h: 1080,
            ramp: glyphs::DEFAULT_RAMP.into(),
            colour: true,
            fps: MAX_FPS,
            max_secs: MAX_SECS,
            normalize: true,
            stability: 12,
            dither: 0.6,
            edges: 1.0,
            zstd_level: 15,
        }
    }
}

impl Options {
    pub fn grid(&self) -> (usize, usize) {
        let cols = (self.target_w / self.cell_w.max(1)).clamp(4, 1000) as usize;
        let rows = (self.target_h / self.cell_h.max(1)).clamp(2, 1000) as usize;
        (cols, rows)
    }
}

/// Source frames, already reduced to one RGB triple per cell, with the
/// outline found in each cell (an index into [`EDGES`] plus one, or 0).
pub struct Frames {
    pub cols: usize,
    pub rows: usize,
    pub fps: f32,
    pub data: Vec<Vec<u8>>,
    pub edges: Vec<Vec<u8>>,
}

/// Outline glyphs, by the direction of the line: vertical, rising, flat
/// (low in the cell), falling, flat (mid cell).
pub const EDGES: &str = "|/_\\-";
/// Samples taken across and down each cell for colour and outlines.
pub const SUB_X: usize = 3;
pub const SUB_Y: usize = 6;

// ---------------------------------------------------------------- mapping --

/// Perceptual luminance of an sRGB colour in [0, 1].
#[inline]
pub fn luma(rgb: [u8; 3]) -> f32 {
    (0.2126 * rgb[0] as f32 + 0.7152 * rgb[1] as f32 + 0.0722 * rgb[2] as f32) / 255.0
}

/// Brightness used for colour clips: half luminance, half value (max
/// channel), so saturated colours like pure blue still get visible glyphs
/// (their colour carries the rest).
#[inline]
pub fn brightness(rgb: [u8; 3]) -> f32 {
    let v = rgb[0].max(rgb[1]).max(rgb[2]) as f32 / 255.0;
    0.5 * luma(rgb) + 0.5 * v
}

/// Maps a luminance to a ramp level, after stretching [lo, hi] to [0, 1].
#[inline]
pub fn level_for(l: f32, lo: f32, hi: f32, levels: usize) -> u8 {
    dithered_level(l, lo, hi, levels, 0.0)
}

/// [`level_for`] with an ordered-dither offset `d` (in levels, centred on 0)
/// added before rounding. Black stays black so dark areas don't sparkle.
#[inline]
pub fn dithered_level(l: f32, lo: f32, hi: f32, levels: usize, d: f32) -> u8 {
    let v = if hi - lo > 1e-4 { ((l - lo) / (hi - lo)).clamp(0.0, 1.0) } else { l.clamp(0.0, 1.0) };
    let top = (levels - 1) as f32;
    let x = v * top;
    let x = if x < 0.5 { x } else { x + d };
    x.round().clamp(0.0, top) as u8
}

/// Luminance bounds holding all but the darkest and brightest 1 % of cells.
pub fn percentiles(frames: &Frames, colour: bool) -> (f32, f32) {
    let mut hist = [0u64; 256];
    let mut total = 0u64;
    for f in &frames.data {
        for p in f.chunks_exact(3) {
            let rgb = [p[0], p[1], p[2]];
            let l = if colour { brightness(rgb) } else { luma(rgb) };
            hist[(l * 255.0) as usize] += 1;
            total += 1;
        }
    }
    let find = |frac: f64| {
        let want = (total as f64 * frac) as u64;
        let mut acc = 0;
        for (i, h) in hist.iter().enumerate() {
            acc += h;
            if acc > want {
                return i as f32 / 255.0;
            }
        }
        1.0
    };
    let (lo, hi) = (find(0.01), find(0.99));
    if hi - lo < 0.05 {
        (0.0, 1.0)
    } else {
        (lo, hi)
    }
}

/// Maps all frames and writes the clip. Returns its header.
pub fn encode<W: io::Write>(frames: &Frames, opts: &Options, out: W) -> io::Result<Header> {
    let ramp = glyphs::parse_ramp(&opts.ramp).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let n = frames.cols * frames.rows;
    let edges = if opts.edges > 0.0 { EDGES } else { "" };
    let header = Header::new(frames.cols as u16, frames.rows as u16, frames.fps, frames.data.len() as u32, opts.colour, &opts.ramp, edges);
    let (lo, hi) = if opts.normalize { percentiles(frames, opts.colour) } else { (0.0, 1.0) };
    let mut w = ClipWriter::new(out, header.clone(), opts.zstd_level)?;
    let mut levels = vec![0u8; n];
    let mut colours = vec![0u8; n * 3];
    let mut prev_levels = vec![u8::MAX; n];
    let mut prev_colours = vec![0u8; n * 3];
    let base = ramp.len() as u8;
    for (fi, f) in frames.data.iter().enumerate() {
        let fe = frames.edges.get(fi);
        for i in 0..n {
            let rgb = [f[i * 3], f[i * 3 + 1], f[i * 3 + 2]];
            let l = if opts.colour { brightness(rgb) } else { luma(rgb) };
            let d = if opts.dither > 0.0 { (bayer(i % frames.cols, i / frames.cols) - 0.5) * opts.dither } else { 0.0 };
            let mut lv = dithered_level(l, lo, hi, ramp.len(), d);
            // Outlines win over density, except in black where they'd float.
            if let Some(&e) = fe.map(|e| &e[i]) {
                if e > 0 && !edges.is_empty() && (lv > 0 || l > lo + 0.02) {
                    lv = base + e - 1;
                }
            }
            levels[i] = lv;
            // The source colour, at 5 bits a channel (players lift it for the
            // glyph and darken it for the background).
            let mut c = [rgb[0] & 0xF8, rgb[1] & 0xF8, rgb[2] & 0xF8];
            // Temporal hysteresis: keep the old colour for small changes.
            if lv == prev_levels[i] {
                let p = &prev_colours[i * 3..i * 3 + 3];
                let d = (0..3).map(|k| (c[k] as i16 - p[k] as i16).unsigned_abs()).max().unwrap();
                if d <= opts.stability as u16 {
                    c = [p[0], p[1], p[2]];
                }
            }
            colours[i * 3..i * 3 + 3].copy_from_slice(&c);
        }
        w.push(&levels, if opts.colour { Some(&colours) } else { None })?;
        prev_levels.copy_from_slice(&levels);
        prev_colours.copy_from_slice(&colours);
    }
    w.finish()?;
    Ok(header)
}

// --------------------------------------------------------------- sampling --

fn srgb_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let v = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (v * 255.0 + 0.5) as u8
}

/// Reduces frames sampled at `SUB_X × SUB_Y` points per cell to one colour
/// per cell (averaged in linear light, so thin bright lines keep their
/// weight) and finds outlines: a Sobel filter over the lightly blurred
/// luminance, with each cell voting on the direction of its strong edges.
pub struct Sampler {
    cols: usize,
    rows: usize,
    lin: [f32; 256],
    lum: Vec<f32>,
    tmp: Vec<f32>,
    threshold: f32,
}

impl Sampler {
    pub fn new(cols: usize, rows: usize, sensitivity: f32) -> Sampler {
        let mut lin = [0.0; 256];
        for (i, l) in lin.iter_mut().enumerate() {
            *l = srgb_to_linear(i as u8);
        }
        let n = cols * SUB_X * rows * SUB_Y;
        // Sobel answers a luminance step of d with about 3d after the blur.
        // The default only takes strong contours, steps of a quarter of full
        // scale: everything else reads better as density glyphs. Kept squared.
        let step = if sensitivity > 0.0 { 0.25 / sensitivity } else { f32::INFINITY };
        let threshold = (3.0 * step) * (3.0 * step);
        Sampler { cols, rows, lin, lum: vec![0.0; n], tmp: vec![0.0; n], threshold }
    }

    pub fn sample_size(&self) -> (usize, usize) {
        (self.cols * SUB_X, self.rows * SUB_Y)
    }

    /// Reduces one RGB24 frame of `sample_size()`.
    pub fn reduce(&mut self, px: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (cols, rows) = (self.cols, self.rows);
        let (w, h) = self.sample_size();
        debug_assert_eq!(px.len(), w * h * 3);
        let mut out = vec![0u8; cols * rows * 3];
        let k = 1.0 / (SUB_X * SUB_Y) as f32;
        for r in 0..rows {
            for c in 0..cols {
                let mut s = [0.0f32; 3];
                for y in r * SUB_Y..(r + 1) * SUB_Y {
                    let row = &px[(y * w + c * SUB_X) * 3..][..SUB_X * 3];
                    for p in row.chunks_exact(3) {
                        s[0] += self.lin[p[0] as usize];
                        s[1] += self.lin[p[1] as usize];
                        s[2] += self.lin[p[2] as usize];
                    }
                }
                let o = (r * cols + c) * 3;
                out[o] = linear_to_srgb(s[0] * k);
                out[o + 1] = linear_to_srgb(s[1] * k);
                out[o + 2] = linear_to_srgb(s[2] * k);
            }
        }
        let edges = if self.threshold.is_finite() { self.outlines(px) } else { vec![0; cols * rows] };
        (out, edges)
    }

    fn outlines(&mut self, px: &[u8]) -> Vec<u8> {
        let (cols, rows) = (self.cols, self.rows);
        let (w, h) = self.sample_size();
        for (l, p) in self.lum.iter_mut().zip(px.chunks_exact(3)) {
            *l = luma([p[0], p[1], p[2]]);
        }
        // 1-2-1 blur, horizontal then vertical.
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let (a, b) = (self.lum[y * w + x.saturating_sub(1)], self.lum[y * w + (x + 1).min(w - 1)]);
                self.tmp[i] = (a + 2.0 * self.lum[i] + b) * 0.25;
            }
        }
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (self.tmp[y.saturating_sub(1) * w + x], self.tmp[(y + 1).min(h - 1) * w + x]);
                self.lum[y * w + x] = (a + 2.0 * self.tmp[y * w + x] + b) * 0.25;
            }
        }
        let at = |x: isize, y: isize| self.lum[(y.clamp(0, h as isize - 1) as usize) * w + x.clamp(0, w as isize - 1) as usize];
        let mut out = vec![0u8; cols * rows];
        let need = (SUB_X * SUB_Y) as f32 * 0.3;
        for r in 0..rows {
            for c in 0..cols {
                // Structure tensor of the strong edges: doubling the angle
                // lets opposite gradients (both sides of a line) agree.
                let (mut sxx, mut sxy, mut count, mut wsum, mut ysum, mut m2sum) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for sy in 0..SUB_Y {
                    for sx in 0..SUB_X {
                        let (x, y) = ((c * SUB_X + sx) as isize, (r * SUB_Y + sy) as isize);
                        let gx = at(x + 1, y - 1) + 2.0 * at(x + 1, y) + at(x + 1, y + 1)
                            - at(x - 1, y - 1)
                            - 2.0 * at(x - 1, y)
                            - at(x - 1, y + 1);
                        let gy = at(x - 1, y + 1) + 2.0 * at(x, y + 1) + at(x + 1, y + 1)
                            - at(x - 1, y - 1)
                            - 2.0 * at(x, y - 1)
                            - at(x + 1, y - 1);
                        let m2 = gx * gx + gy * gy;
                        if m2 > self.threshold {
                            m2sum += m2;
                            sxx += gx * gx - gy * gy;
                            sxy += 2.0 * gx * gy;
                            count += 1.0;
                            let m = m2.sqrt();
                            wsum += m;
                            ysum += m * (sy as f32 + 0.5) / SUB_Y as f32;
                        }
                    }
                }
                if count < need {
                    continue;
                }
                // Coherence: a clear direction, not texture or a corner.
                let coherence = sxx.hypot(sxy) / m2sum.max(1e-9);
                if coherence < 0.6 {
                    continue;
                }
                // Gradient angle in [0, 180), y pointing down.
                let a = (0.5 * sxy.atan2(sxx)).to_degrees().rem_euclid(180.0);
                out[r * cols + c] = if !(22.5..157.5).contains(&a) {
                    1 // gradient across: vertical line
                } else if a < 67.5 {
                    2 // gradient down-right: line rising to the right
                } else if a < 112.5 {
                    if ysum / wsum > 0.5 {
                        3
                    } else {
                        5
                    }
                } else {
                    4 // gradient down-left: line falling to the right
                };
            }
        }
        out
    }
}

// --------------------------------------------------------------- decoding --

/// Box-filters an RGB image, in linear light, to `w × h` samples after
/// cover-cropping it to the aspect of the target screen.
pub fn sample_image(img: &image::RgbImage, opts: &Options, w: usize, h: usize) -> Vec<u8> {
    let (cols, rows) = opts.grid();
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let screen_aspect = (cols as f32 * opts.cell_w as f32) / (rows as f32 * opts.cell_h as f32);
    let (cw, ch) = if iw / ih > screen_aspect { (ih * screen_aspect, ih) } else { (iw, iw / screen_aspect) };
    let (x0, y0) = ((iw - cw) / 2.0, (ih - ch) / 2.0);
    let mut lin = [0.0f32; 256];
    for (i, l) in lin.iter_mut().enumerate() {
        *l = srgb_to_linear(i as u8);
    }
    let xr: Vec<(u32, u32)> = (0..w)
        .map(|c| {
            let xa = (x0 + cw * c as f32 / w as f32) as u32;
            let xb = ((x0 + cw * (c + 1) as f32 / w as f32).ceil() as u32).max(xa + 1).min(img.width());
            (xa, xb)
        })
        .collect();
    let mut out = vec![0u8; w * h * 3];
    let raw = img.as_raw();
    let stride = img.width() as usize * 3;
    for r in 0..h {
        let ya = (y0 + ch * r as f32 / h as f32) as u32;
        let yb = ((y0 + ch * (r + 1) as f32 / h as f32).ceil() as u32).max(ya + 1).min(img.height());
        for (c, &(xa, xb)) in xr.iter().enumerate() {
            let mut s = [0.0f32; 3];
            for y in ya..yb {
                let row = &raw[y as usize * stride + xa as usize * 3..y as usize * stride + xb as usize * 3];
                for p in row.chunks_exact(3) {
                    s[0] += lin[p[0] as usize];
                    s[1] += lin[p[1] as usize];
                    s[2] += lin[p[2] as usize];
                }
            }
            let k = 1.0 / ((yb - ya) * (xb - xa)).max(1) as f32;
            let o = (r * w + c) * 3;
            out[o] = linear_to_srgb(s[0] * k);
            out[o + 1] = linear_to_srgb(s[1] * k);
            out[o + 2] = linear_to_srgb(s[2] * k);
        }
    }
    out
}

/// One colour per cell of an image (gamma-correct box filter), without outlines.
pub fn reduce_image(img: &image::RgbImage, opts: &Options) -> Vec<u8> {
    let (cols, rows) = opts.grid();
    sample_image(img, opts, cols, rows)
}

fn is_still_image(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp")
}

pub fn ffmpeg_available() -> bool {
    Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

fn source_fps(path: &Path) -> Option<f32> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=avg_frame_rate,r_frame_rate", "-of", "csv=p=0"])
        .arg(path)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter_map(|r| {
            let (a, b) = r.split_once('/').unwrap_or((r, "1"));
            let v = a.trim().parse::<f32>().ok()? / b.trim().parse::<f32>().ok()?;
            (v.is_finite() && v > 0.0).then_some(v)
        })
        .next()
}

/// Decodes a video (or GIF) with the system `ffmpeg` CLI: raw RGB frames are
/// piped out already cropped and area-scaled to the sample grid, and each is
/// reduced to cells as it arrives. `progress` gets the share done, 0..1.
pub fn decode_video(path: &Path, opts: &Options, progress: &mut dyn FnMut(f32)) -> io::Result<Frames> {
    if !ffmpeg_available() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "ffmpeg is needed to convert videos and was not found on PATH (on Arch: sudo pacman -S ffmpeg)",
        ));
    }
    let (cols, rows) = opts.grid();
    let cap = opts.fps.clamp(1.0, MAX_FPS);
    let fps = source_fps(path).map(|f| f.min(cap)).unwrap_or(cap);
    let secs = opts.max_secs.clamp(0.1, MAX_SECS);
    let (tw, th) = (cols as u32 * opts.cell_w, rows as u32 * opts.cell_h);
    let mut sampler = Sampler::new(cols, rows, opts.edges);
    let (sw, sh) = sampler.sample_size();
    let vf =
        format!("fps={fps},scale={tw}:{th}:force_original_aspect_ratio=increase,crop={tw}:{th},scale={sw}:{sh}:flags=area,format=rgb24");
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-t", &format!("{secs}"), "-i"])
        .arg(path)
        .args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let size = sw * sh * 3;
    let max_frames = (secs * fps).round().max(1.0) as usize;
    let (mut data, mut edges) = (Vec::new(), Vec::new());
    let mut f = vec![0u8; size];
    loop {
        match stdout.read_exact(&mut f) {
            Ok(()) => {
                if data.len() < max_frames {
                    let (d, e) = sampler.reduce(&f);
                    data.push(d);
                    edges.push(e);
                    progress(data.len() as f32 / max_frames as f32);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
    }
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let _ = e.read_to_string(&mut err);
    }
    let status = child.wait()?;
    if data.is_empty() {
        return Err(io::Error::other(format!("ffmpeg produced no frames ({status}): {}", err.trim())));
    }
    Ok(Frames { cols, rows, fps, data, edges })
}

pub fn frames_from_image(img: &image::RgbImage, opts: &Options) -> Frames {
    let (cols, rows) = opts.grid();
    let mut sampler = Sampler::new(cols, rows, opts.edges);
    let (sw, sh) = sampler.sample_size();
    let (d, e) = sampler.reduce(&sample_image(img, opts, sw, sh));
    Frames { cols, rows, fps: 1.0, data: vec![d], edges: vec![e] }
}

pub fn decode_image(path: &Path, opts: &Options) -> io::Result<Frames> {
    let img = image::open(path).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?.to_rgb8();
    Ok(frames_from_image(&img, opts))
}

pub fn decode(path: &Path, opts: &Options, progress: &mut dyn FnMut(f32)) -> io::Result<Frames> {
    if is_still_image(path) {
        let f = decode_image(path, opts)?;
        progress(1.0);
        Ok(f)
    } else {
        decode_video(path, opts, progress)
    }
}

/// Converts `input` to a clip at `output`.
pub fn convert(input: &Path, output: &Path, opts: &Options) -> io::Result<Header> {
    convert_with_progress(input, output, opts, &mut |_| {})
}

/// [`convert`], reporting the share decoded (0..1) as it goes.
pub fn convert_with_progress(input: &Path, output: &Path, opts: &Options, progress: &mut dyn FnMut(f32)) -> io::Result<Header> {
    let frames = decode(input, opts, progress)?;
    let tmp = output.with_extension("luna.part");
    let file = BufWriter::new(std::fs::File::create(&tmp)?);
    let header = encode(&frames, opts, file)?;
    std::fs::rename(&tmp, output)?;
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::{glyph_colour, Clip};

    #[test]
    fn luminance_maps_to_ramp_ends_and_is_monotonic() {
        assert_eq!(level_for(luma([0, 0, 0]), 0.0, 1.0, 22), 0);
        assert_eq!(level_for(luma([255, 255, 255]), 0.0, 1.0, 22), 21);
        let mut last = 0;
        for v in 0..=255u8 {
            let lv = level_for(luma([v, v, v]), 0.0, 1.0, 22);
            assert!(lv >= last, "level went down at {v}");
            last = lv;
        }
        // green weighs more than blue
        assert!(level_for(luma([0, 200, 0]), 0.0, 1.0, 10) > level_for(luma([0, 0, 200]), 0.0, 1.0, 10));
    }

    #[test]
    fn colour_brightness_keeps_saturated_blue_visible() {
        assert_eq!(level_for(luma([0, 0, 255]), 0.0, 1.0, 22), 2);
        assert!(level_for(brightness([0, 0, 255]), 0.0, 1.0, 22) >= 10);
        assert_eq!(brightness([255, 255, 255]), 1.0);
        assert_eq!(brightness([0, 0, 0]), 0.0);
        assert!(brightness([0, 255, 0]) > brightness([255, 0, 0]));
    }

    #[test]
    fn normalisation_stretches_a_narrow_range() {
        assert_eq!(level_for(0.4, 0.4, 0.6, 11), 0);
        assert_eq!(level_for(0.5, 0.4, 0.6, 11), 5);
        assert_eq!(level_for(0.6, 0.4, 0.6, 11), 10);
        assert_eq!(level_for(0.9, 0.4, 0.6, 11), 10);
        // a degenerate range falls back to the raw value
        assert_eq!(level_for(0.5, 0.5, 0.5, 11), 5);
    }

    #[test]
    fn glyph_colour_keeps_hue_and_lifts_dark() {
        assert_eq!(glyph_colour([0, 0, 0]), [0, 0, 0]);
        let c = glyph_colour([40, 10, 0]);
        assert!(c[0] > 80 && c[0] > c[1] && c[2] == 0, "{c:?}");
        assert_eq!(glyph_colour([255, 255, 255]), [255, 255, 255]);
    }

    #[test]
    fn reduce_image_averages_and_crops() {
        // left half black, right half white, 2:1 image into a 4x2 grid of 2:1 cells
        let img = image::RgbImage::from_fn(80, 40, |x, _| if x < 40 { image::Rgb([0, 0, 0]) } else { image::Rgb([255, 255, 255]) });
        let opts = Options { cell_w: 2, cell_h: 4, target_w: 8, target_h: 8, ..Default::default() };
        assert_eq!(opts.grid(), (4, 2));
        let out = reduce_image(&img, &opts);
        // screen is 1:1, so the image is cropped to its middle 40x40
        let lum: Vec<u8> = out.chunks(3).map(|p| p[0]).collect();
        assert_eq!(lum, vec![0, 0, 255, 255, 0, 0, 255, 255]);
    }

    #[test]
    fn encode_maps_gradient_and_stabilises_colour() {
        let opts = Options { normalize: false, ramp: " .:#".into(), stability: 16, ..Default::default() };
        let mk = |shift: u8| -> Vec<u8> {
            (0..4u8)
                .flat_map(|i| {
                    let v = (i as u16 * 85) as u8;
                    [v, v.saturating_sub(shift), v]
                })
                .collect()
        };
        let frames = Frames { cols: 4, rows: 1, fps: 10.0, data: vec![mk(0), mk(4)], edges: vec![] };
        let mut buf = Vec::new();
        let h = encode(&frames, &opts, &mut buf).unwrap();
        assert_eq!((h.cols, h.rows, h.frames), (4, 1, 2));
        let mut clip = Clip::from_bytes(buf).unwrap();
        clip.seek(0).unwrap();
        assert_eq!(clip.levels(), &[0, 1, 2, 3]);
        let first: Vec<_> = (0..4).map(|i| clip.rgb(i).unwrap()).collect();
        assert_eq!(first[0], [0, 0, 0]);
        clip.seek(1).unwrap();
        let second: Vec<_> = (0..4).map(|i| clip.rgb(i).unwrap()).collect();
        assert_eq!(first, second, "small colour drift should be held");
    }

    #[test]
    fn dither_breaks_up_flat_areas() {
        // A flat field halfway between two levels: without dither every cell
        // rounds the same way; with it, both neighbouring levels appear, in
        // roughly equal shares, and nothing else does.
        let (cols, rows) = (16, 8);
        let v = (0.5 + 4.5 / 9.0) / 2.0 * 255.0; // level 4.5 of 10 in brightness()
        let px = [v as u8, v as u8, v as u8];
        let data = vec![px.iter().copied().cycle().take(cols * rows * 3).collect::<Vec<u8>>()];
        let frames = Frames { cols, rows, fps: 1.0, data, edges: vec![] };
        let levels = |dither: f32| {
            let opts = Options { normalize: false, ramp: " .:-=+*#%@".into(), dither, ..Default::default() };
            let mut buf = Vec::new();
            encode(&frames, &opts, &mut buf).unwrap();
            let mut clip = Clip::from_bytes(buf).unwrap();
            clip.seek(0).unwrap();
            clip.levels().to_vec()
        };
        let flat = levels(0.0);
        assert!(flat.iter().all(|&l| l == flat[0]));
        let d = levels(0.8);
        let lo = d.iter().filter(|&&l| l == 4).count();
        let hi = d.iter().filter(|&&l| l == 5).count();
        assert_eq!(lo + hi, d.len(), "{d:?}");
        assert!(lo > d.len() / 4 && hi > d.len() / 4, "{lo} {hi}");
        // black never dithers up
        assert_eq!(dithered_level(0.0, 0.0, 1.0, 10, 0.45), 0);
    }

    /// Edge codes found in an image drawn by `f(x, y) -> bright?`, on a 20x10 grid.
    fn edges_of(f: impl Fn(f32, f32) -> bool) -> (Vec<u8>, usize) {
        let opts = Options { cell_w: 6, cell_h: 12, target_w: 120, target_h: 120, ..Default::default() };
        let img = image::RgbImage::from_fn(240, 240, |x, y| {
            if f(x as f32 / 240.0, y as f32 / 240.0) {
                image::Rgb([230, 200, 120])
            } else {
                image::Rgb([20, 30, 60])
            }
        });
        let fr = frames_from_image(&img, &opts);
        (fr.edges[0].clone(), fr.cols)
    }

    #[test]
    fn outlines_follow_edge_direction() {
        let count = |e: &[u8], code: u8| e.iter().filter(|&&v| v == code).count();
        // a vertical boundary: '|' cells along it, nothing else
        let (e, _) = edges_of(|x, _| x > 0.5);
        assert!(count(&e, 1) >= 8, "{e:?}");
        assert_eq!(count(&e, 1), e.iter().filter(|&&v| v != 0).count());
        // a horizontal boundary: flat glyphs
        let (e, _) = edges_of(|_, y| y > 0.52);
        assert!(count(&e, 3) + count(&e, 5) >= 15, "{e:?}");
        assert_eq!(count(&e, 1) + count(&e, 2) + count(&e, 4), 0);
        // the screen is square but cells are 1:2, so a 2:1 slope in samples
        // is the diagonal; a rising line (bottom-left to top-right) is '/'
        let (e, _) = edges_of(|x, y| y > 1.0 - x);
        assert!(count(&e, 2) > count(&e, 4) && count(&e, 2) >= 6, "{e:?}");
        let (e, _) = edges_of(|x, y| y > x);
        assert!(count(&e, 4) > count(&e, 2) && count(&e, 4) >= 6, "{e:?}");
        // flat colour has no outlines
        let (e, _) = edges_of(|_, _| true);
        assert!(e.iter().all(|&v| v == 0));
        // and edge glyphs land in the clip after the density ramp
        let opts = Options { cell_w: 6, cell_h: 12, target_w: 120, target_h: 120, normalize: false, ..Default::default() };
        let img = image::RgbImage::from_fn(240, 240, |x, _| if x > 120 { image::Rgb([230, 200, 120]) } else { image::Rgb([90, 90, 90]) });
        let mut buf = Vec::new();
        encode(&frames_from_image(&img, &opts), &opts, &mut buf).unwrap();
        let mut clip = Clip::from_bytes(buf).unwrap();
        clip.seek(0).unwrap();
        let n = glyphs::DEFAULT_RAMP.chars().count() as u8;
        assert!(clip.levels().contains(&n), "a '|' level");
        let mut g = crate::grid::Grid::new(20, 10);
        clip.to_grid(&mut g, &crate::clip::CellStyle { tint: 0.3, lift: true, ..crate::clip::CellStyle::PLAIN });
        assert!(g.cells.iter().any(|c| c.g == glyphs::g('|')));
        assert!(g.cells.iter().all(|c| c.bg != [0, 0, 0]), "tinted backgrounds");
    }

    #[test]
    fn dark_cells_become_spaces_and_glyphs_keep_source_colour() {
        // a dark-to-bright ramp across the image
        let img = image::RgbImage::from_fn(200, 40, |x, _| {
            let v = (x * 255 / 199) as u8;
            image::Rgb([v, v / 2, v / 4])
        });
        let opts = Options { cell_w: 10, cell_h: 20, target_w: 200, target_h: 40, edges: 0.0, dither: 0.0, ..Default::default() };
        let mut buf = Vec::new();
        encode(&frames_from_image(&img, &opts), &opts, &mut buf).unwrap();
        let mut clip = Clip::from_bytes(buf).unwrap();
        clip.seek(0).unwrap();
        let mut g = crate::grid::Grid::new(20, 2);
        let style = crate::config::Config::default().cell_style();
        clip.to_grid(&mut g, &style);
        let row: Vec<_> = g.cells[..20].to_vec();
        let space = glyphs::g(' ');
        // the darkest ~quarter of the ramp (luma under 0.15) is empty
        assert!(row[..4].iter().all(|c| c.g == space), "{:?}", row.iter().map(|c| glyphs::char_of(c.g)).collect::<String>());
        assert!(row[10..].iter().all(|c| c.g != space));
        // classic: no tinted background, and the glyph keeps the source hue unlifted
        assert!(row.iter().all(|c| c.bg == [0, 0, 0]));
        let c = row[12];
        assert!(c.rgb[0] < 200 && c.rgb[0] > c.rgb[1] && c.rgb[1] > c.rgb[2], "{:?}", c.rgb);
    }

    #[test]
    fn sampling_is_gamma_correct() {
        // a fine black/white checker averages to sRGB ~188, not 128
        let img = image::RgbImage::from_fn(64, 64, |x, y| if (x + y) % 2 == 0 { image::Rgb([255; 3]) } else { image::Rgb([0; 3]) });
        let opts = Options { cell_w: 2, cell_h: 4, target_w: 8, target_h: 8, ..Default::default() };
        let out = reduce_image(&img, &opts);
        assert!(out.iter().all(|&v| (186..=189).contains(&v)), "{out:?}");
    }

    #[test]
    fn grid_from_cell_size() {
        let o = Options::default();
        assert_eq!(o.grid(), (320, 90));
    }
}
