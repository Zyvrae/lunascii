//! `lunascii convert`: decode once, map every frame to glyph levels and
//! colours, write a `.luna` clip.

use crate::clip::{ClipWriter, Header};
use crate::glyphs;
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
    pub zstd_level: i32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            cell_w: 8,
            cell_h: 16,
            target_w: 1920,
            target_h: 1080,
            ramp: glyphs::DEFAULT_RAMP.into(),
            colour: true,
            fps: MAX_FPS,
            max_secs: MAX_SECS,
            normalize: true,
            stability: 12,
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

/// Source frames, already reduced to one RGB triple per cell.
pub struct Frames {
    pub cols: usize,
    pub rows: usize,
    pub fps: f32,
    pub data: Vec<Vec<u8>>,
}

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
    let v = if hi - lo > 1e-4 { ((l - lo) / (hi - lo)).clamp(0.0, 1.0) } else { l.clamp(0.0, 1.0) };
    (v * (levels - 1) as f32).round() as u8
}

/// The colour a glyph is drawn in. A glyph covers only part of its cell, so
/// dark colours are lifted toward full value (keeping hue) to read on black,
/// and the result is quantised to 5 bits a channel.
#[inline]
pub fn glyph_colour(rgb: [u8; 3]) -> [u8; 3] {
    let m = rgb[0].max(rgb[1]).max(rgb[2]) as f32;
    if m < 1.0 {
        return [0, 0, 0];
    }
    let target = 90.0 + 165.0 * (m / 255.0);
    let k = target / m;
    let q = |c: u8| (((c as f32 * k).min(255.0)) as u8) & 0xF8;
    [q(rgb[0]), q(rgb[1]), q(rgb[2])]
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
    let header = Header {
        cols: frames.cols as u16,
        rows: frames.rows as u16,
        fps: frames.fps,
        frames: frames.data.len() as u32,
        colour: opts.colour,
        ramp: opts.ramp.clone(),
    };
    let (lo, hi) = if opts.normalize { percentiles(frames, opts.colour) } else { (0.0, 1.0) };
    let mut w = ClipWriter::new(out, header.clone(), opts.zstd_level)?;
    let mut levels = vec![0u8; n];
    let mut colours = vec![0u8; n * 3];
    let mut prev_levels = vec![u8::MAX; n];
    let mut prev_colours = vec![0u8; n * 3];
    for f in &frames.data {
        for i in 0..n {
            let rgb = [f[i * 3], f[i * 3 + 1], f[i * 3 + 2]];
            let l = if opts.colour { brightness(rgb) } else { luma(rgb) };
            let lv = level_for(l, lo, hi, ramp.len());
            levels[i] = lv;
            let mut c = if lv == 0 { [0, 0, 0] } else { glyph_colour(rgb) };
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

// --------------------------------------------------------------- decoding --

/// Box-filters an RGB image to `cols × rows` cells after cover-cropping it to
/// the aspect of the target screen.
pub fn reduce_image(img: &image::RgbImage, opts: &Options) -> Vec<u8> {
    let (cols, rows) = opts.grid();
    let (w, h) = (img.width() as f32, img.height() as f32);
    let screen_aspect = (cols as f32 * opts.cell_w as f32) / (rows as f32 * opts.cell_h as f32);
    let (cw, ch) = if w / h > screen_aspect { (h * screen_aspect, h) } else { (w, w / screen_aspect) };
    let (x0, y0) = ((w - cw) / 2.0, (h - ch) / 2.0);
    let mut out = vec![0u8; cols * rows * 3];
    for r in 0..rows {
        let ya = y0 + ch * r as f32 / rows as f32;
        let yb = y0 + ch * (r + 1) as f32 / rows as f32;
        let (ya, yb) = (ya as u32, (yb.ceil() as u32).max(ya as u32 + 1).min(img.height()));
        for c in 0..cols {
            let xa = x0 + cw * c as f32 / cols as f32;
            let xb = x0 + cw * (c + 1) as f32 / cols as f32;
            let (xa, xb) = (xa as u32, (xb.ceil() as u32).max(xa as u32 + 1).min(img.width()));
            let mut s = [0u64; 3];
            let mut k = 0u64;
            for y in ya..yb {
                for x in xa..xb {
                    let p = img.get_pixel(x, y).0;
                    s[0] += p[0] as u64;
                    s[1] += p[1] as u64;
                    s[2] += p[2] as u64;
                    k += 1;
                }
            }
            let k = k.max(1);
            let o = (r * cols + c) * 3;
            out[o] = (s[0] / k) as u8;
            out[o + 1] = (s[1] / k) as u8;
            out[o + 2] = (s[2] / k) as u8;
        }
    }
    out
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
/// piped out already cropped and area-scaled to one pixel per cell.
pub fn decode_video(path: &Path, opts: &Options) -> io::Result<Frames> {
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
    let vf = format!(
        "fps={fps},scale={tw}:{th}:force_original_aspect_ratio=increase,crop={tw}:{th},scale={cols}:{rows}:flags=area,format=rgb24"
    );
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-t", &format!("{secs}"), "-i"])
        .arg(path)
        .args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().unwrap();
    let size = cols * rows * 3;
    let max_frames = (secs * fps).round().max(1.0) as usize;
    let mut data = Vec::new();
    loop {
        let mut f = vec![0u8; size];
        match stdout.read_exact(&mut f) {
            Ok(()) => {
                if data.len() < max_frames {
                    data.push(f);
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
    Ok(Frames { cols, rows, fps, data })
}

pub fn decode_image(path: &Path, opts: &Options) -> io::Result<Frames> {
    let img = image::open(path).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?.to_rgb8();
    let (cols, rows) = opts.grid();
    Ok(Frames { cols, rows, fps: 1.0, data: vec![reduce_image(&img, opts)] })
}

pub fn decode(path: &Path, opts: &Options) -> io::Result<Frames> {
    if is_still_image(path) {
        decode_image(path, opts)
    } else {
        decode_video(path, opts)
    }
}

/// Converts `input` to a clip at `output`.
pub fn convert(input: &Path, output: &Path, opts: &Options) -> io::Result<Header> {
    let frames = decode(input, opts)?;
    let tmp = output.with_extension("luna.part");
    let file = BufWriter::new(std::fs::File::create(&tmp)?);
    let header = encode(&frames, opts, file)?;
    std::fs::rename(&tmp, output)?;
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::Clip;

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
        let w = glyph_colour([255, 255, 255]);
        assert_eq!(w, [248, 248, 248]);
        for ch in glyph_colour([123, 77, 201]) {
            assert_eq!(ch & 7, 0);
        }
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
        let frames = Frames { cols: 4, rows: 1, fps: 10.0, data: vec![mk(0), mk(4)] };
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
    fn grid_from_cell_size() {
        let o = Options::default();
        assert_eq!(o.grid(), (240, 67));
    }
}
