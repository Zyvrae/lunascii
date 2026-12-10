//! Previews without lag. Everything slow happens off the UI thread:
//!
//! * **Stills**: every preview is a still by default, rendered once by a
//!   worker thread through the wallpaper's own scene and painter, cached as a
//!   PNG under `~/.cache/lunascii/previews` and uploaded once. While the worker
//!   renders a new still (a setting changed, the window was resized), the
//!   previous one stays on screen.
//! * **Hover animation**: only the preview under the pointer animates, in a
//!   thread of its own, at preview size and at most 30 fps. It sends only the
//!   rectangle that changed, and the UI thread uploads only that rectangle.
//!   When the worker renders a still it keeps the scene, already at the still's
//!   frame, so a hover starts from exactly the picture on screen without
//!   loading anything.

use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureId, TextureOptions};
use lunascii::config::{self, Config};
use lunascii::grid::{Cell, Grid};
use lunascii::layout;
use lunascii::render::Painter;
use lunascii::scene::{Scene, Spec};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Texture size of card previews (the GPU scales it to the card).
pub const CARD_PX: (u32, u32) = (480, 270);
/// The screen previews stand in for: looks get the grid it would get.
const SCREEN: (u32, u32) = (1920, 1080);
const MAX_FPS: f32 = 30.0;
/// Bump when the way stills look changes, to ignore old cached files.
const CACHE_VERSION: u32 = 3;
/// Scenes kept ready for a hover.
const MAX_PREPARED: usize = 16;

/// Bytes uploaded to the GPU, for the `--fps` overlay.
pub static UPLOADED: AtomicU64 = AtomicU64::new(0);

/// The scene a preview shows: the wallpaper's own, on the grid a 1920x1080
/// screen gets at the configured cell size (clips bring their own).
pub fn make_scene(spec: &Spec, cfg: &Config, intro: bool) -> Result<Scene, String> {
    let mut c = cfg.clone();
    c.intro.enabled = intro && cfg.intro.enabled;
    let (cols, rows) = layout::grid(SCREEN, 1.0, (cfg.display.cell_width, cfg.display.cell_height));
    Scene::new(spec, cols, rows, &c).map_err(|e| e.to_string())
}

/// Where a still catches its scene: a little way into clips (many open on
/// black) and a few seconds into looks (rain needs time to fall).
pub fn still_time(scene: &Scene) -> f32 {
    let start = scene.intro_length();
    match scene.content_length() {
        Some(len) => start + (len * 0.25).min(2.0),
        None if scene.is_still() => start,
        None => start + 4.0,
    }
}

/// Paints a scene's grid into an RGBA image of a given size. The painter
/// works on a buffer `k` times larger when the image is too small to give
/// every cell at least 3x6 pixels (cards), then box-filters it down, so a
/// preview never has 1-pixel cells and never paints a full-screen buffer.
pub struct Frame {
    painter: Painter,
    canvas: Vec<u32>,
    drawn: Vec<Cell>,
    damage: Vec<[i32; 4]>,
    k: u32,
    pub out: (u32, u32),
    pub pixels: Vec<Color32>,
}

impl Frame {
    pub fn new(cols: usize, rows: usize, cfg: &Config, out: (u32, u32)) -> Frame {
        let out = (out.0.clamp(16, 8192), out.1.clamp(9, 8192));
        let need = |cells: usize, px: u32, min: u32| (cells as u32 * min).div_ceil(px).max(1);
        let k = need(cols, out.0, 3).max(need(rows, out.1, 6)).min(4);
        let (iw, ih) = (out.0 * k, out.1 * k);
        let mut painter = Painter::new(iw, ih, cols, rows, cfg.background());
        painter.tone = cfg.tone();
        Frame {
            painter,
            canvas: vec![0; iw as usize * ih as usize],
            drawn: vec![Cell::INVALID; cols * rows],
            damage: Vec::new(),
            k,
            out,
            pixels: vec![Color32::BLACK; out.0 as usize * out.1 as usize],
        }
    }

    /// Paints what changed in `grid`. Returns the changed area of `pixels`
    /// as [x0, y0, x1, y1], or None if nothing changed.
    pub fn paint(&mut self, grid: &Grid) -> Option<[u32; 4]> {
        self.damage.clear();
        let iw = self.out.0 * self.k;
        if self.painter.paint(&mut self.canvas, iw as usize, grid, &mut self.drawn, &mut self.damage) == 0 {
            return None;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
        for r in &self.damage {
            x0 = x0.min(r[0] as u32);
            y0 = y0.min(r[1] as u32);
            x1 = x1.max((r[0] + r[2]) as u32);
            y1 = y1.max((r[1] + r[3]) as u32);
        }
        let k = self.k;
        let (ox0, oy0) = (x0 / k, y0 / k);
        let (ox1, oy1) = (x1.div_ceil(k).min(self.out.0), y1.div_ceil(k).min(self.out.1));
        if ox0 >= ox1 || oy0 >= oy1 {
            return None;
        }
        let (ow, iw) = (self.out.0 as usize, iw as usize);
        let n = k * k;
        for oy in oy0..oy1 {
            for ox in ox0..ox1 {
                let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                for dy in 0..k {
                    let row = &self.canvas[(oy * k + dy) as usize * iw + (ox * k) as usize..][..k as usize];
                    for &p in row {
                        r += (p >> 16) & 255;
                        g += (p >> 8) & 255;
                        b += p & 255;
                    }
                }
                self.pixels[oy as usize * ow + ox as usize] = Color32::from_rgb((r / n) as u8, (g / n) as u8, (b / n) as u8);
            }
        }
        Some([ox0, oy0, ox1, oy1])
    }

    pub fn image(&self) -> ColorImage {
        ColorImage::new([self.out.0 as usize, self.out.1 as usize], self.pixels.clone())
    }
}

fn texture_options(size: (u32, u32)) -> TextureOptions {
    // Cards are drawn smaller than their texture: mipmaps keep them smooth.
    if size == CARD_PX {
        TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear))
    } else {
        TextureOptions::LINEAR
    }
}

/// Wakes the UI for one frame. A zero-delay request makes egui paint twice
/// ("to let things settle"); any non-zero delay paints once, which halves
/// the work while a preview animates.
fn repaint(ctx: &egui::Context) {
    ctx.request_repaint_after(Duration::from_nanos(1));
}

// ---------------------------------------------------------------- stills --

/// 64-bit FNV-1a: stable across builds, unlike `DefaultHasher`.
fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// What a scene depends on: the spec, the clip file's identity, and the
/// display settings.
fn scene_id(spec: &Spec, cfg: &Config) -> String {
    let stamp = match spec {
        Spec::Clip(p) => std::fs::metadata(p)
            .map(|m| {
                format!(
                    "{}:{}",
                    m.len(),
                    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
                )
            })
            .unwrap_or_default(),
        Spec::Look(_) => String::new(),
    };
    let display = toml::to_string(&cfg.display).unwrap_or_default();
    format!("{}|{stamp}|{display}|{}", spec.to_config_string(), toml::to_string(&cfg.look).unwrap_or_default())
}

fn still_key(spec: &Spec, cfg: &Config, out: (u32, u32)) -> u64 {
    fnv(&format!("v{CACHE_VERSION}|{}|{}x{}", scene_id(spec, cfg), out.0, out.1))
}

fn cache_path(key: u64) -> PathBuf {
    config::cache_dir().join("previews").join(format!("{key:016x}.png"))
}

enum Job {
    Still { key: u64, slot: String, spec: Spec, cfg: Box<Config>, out: (u32, u32), persist: bool },
    Prepare { spec: Spec, cfg: Box<Config> },
}

impl Job {
    fn slot(&self) -> String {
        match self {
            Job::Still { slot, .. } => slot.clone(),
            Job::Prepare { spec, cfg } => format!("prepare:{}", scene_id(spec, cfg)),
        }
    }
}

type Prepared = Arc<Mutex<Vec<(String, Scene, f32, Instant)>>>;
/// Finished stills: key and image (None: it can't be previewed).
type Done = Arc<Mutex<Vec<(u64, Option<ColorImage>)>>>;

pub struct Stills {
    tx: mpsc::Sender<Job>,
    done: Done,
    pending: HashSet<u64>,
    failed: HashSet<u64>,
    tex: HashMap<u64, (TextureHandle, Instant)>,
    /// The texture last shown in each slot, shown until its replacement is in.
    shown: HashMap<String, u64>,
    prepared: Prepared,
    preparing: HashSet<String>,
}

impl Stills {
    pub fn new(ctx: &egui::Context) -> Stills {
        let (tx, rx) = mpsc::channel::<Job>();
        let done = Arc::new(Mutex::new(Vec::new()));
        let prepared: Prepared = Arc::new(Mutex::new(Vec::new()));
        let (d, p, c) = (done.clone(), prepared.clone(), ctx.clone());
        std::thread::Builder::new()
            .name("previews".into())
            .spawn(move || {
                prune_cache();
                while let Ok(first) = rx.recv() {
                    // Take everything queued and keep only the newest job per
                    // slot: while a slider moves, stale renders are skipped.
                    let mut jobs = vec![first];
                    jobs.extend(rx.try_iter());
                    let mut latest: Vec<Job> = Vec::new();
                    for j in jobs {
                        let s = j.slot();
                        latest.retain(|o| o.slot() != s);
                        latest.push(j);
                    }
                    for j in latest {
                        match j {
                            Job::Still { key, spec, cfg, out, persist, .. } => {
                                let img = render_still(key, &spec, &cfg, out, persist, &p);
                                d.lock().unwrap().push((key, img));
                                repaint(&c);
                            }
                            Job::Prepare { spec, cfg } => {
                                prepare(&spec, &cfg, &p);
                            }
                        }
                    }
                }
            })
            .expect("spawn preview thread");
        Stills {
            tx,
            done,
            pending: HashSet::new(),
            failed: HashSet::new(),
            tex: HashMap::new(),
            shown: HashMap::new(),
            prepared,
            preparing: HashSet::new(),
        }
    }

    /// Moves finished stills into textures. Call once per frame.
    pub fn ingest(&mut self, ctx: &egui::Context) {
        let done: Vec<_> = std::mem::take(&mut *self.done.lock().unwrap());
        for (key, img) in done {
            self.pending.remove(&key);
            match img {
                Some(img) => {
                    let size = (img.width() as u32, img.height() as u32);
                    UPLOADED.fetch_add((img.width() * img.height() * 4) as u64, Ordering::Relaxed);
                    let t = ctx.load_texture(format!("still:{key:x}"), img, texture_options(size));
                    self.tex.insert(key, (t, Instant::now()));
                }
                None => {
                    self.failed.insert(key);
                }
            }
        }
        // Drop textures nobody showed for a while.
        let keep: HashSet<u64> = self.shown.values().copied().collect();
        self.tex.retain(|k, (_, used)| keep.contains(k) || used.elapsed() < Duration::from_secs(20));
    }

    /// The still for `spec` at `out` in `slot`, asked for if it isn't there.
    /// While it renders, the slot's previous still is returned.
    /// `persist`: also write it to the disk cache (not for the in-between
    /// values of a slider being dragged).
    pub fn get(&mut self, slot: &str, spec: &Spec, cfg: &Config, out: (u32, u32), persist: bool) -> Option<TextureId> {
        let key = still_key(spec, cfg, out);
        if let Some((t, used)) = self.tex.get_mut(&key) {
            *used = Instant::now();
            let id = t.id();
            if let Some(old) = self.shown.insert(slot.to_string(), key).filter(|o| *o != key) {
                // The slot moved on: free what it showed, unless shown elsewhere.
                if !self.shown.values().any(|v| *v == old) {
                    self.tex.remove(&old);
                }
            }
            return Some(id);
        }
        if !self.pending.contains(&key) && !self.failed.contains(&key) {
            self.pending.insert(key);
            let _ = self.tx.send(Job::Still { key, slot: slot.to_string(), spec: spec.clone(), cfg: Box::new(cfg.clone()), out, persist });
        }
        let old = self.shown.get(slot)?;
        self.tex.get_mut(old).map(|(t, used)| {
            *used = Instant::now();
            t.id()
        })
    }

    pub fn failed(&self, spec: &Spec, cfg: &Config, out: (u32, u32)) -> bool {
        self.failed.contains(&still_key(spec, cfg, out))
    }

    /// A scene ready to animate from the still's frame, if one was prepared.
    pub fn take_prepared(&mut self, spec: &Spec, cfg: &Config) -> Option<(Scene, f32)> {
        let id = scene_id(spec, cfg);
        let mut p = self.prepared.lock().unwrap();
        let i = p.iter().position(|(k, ..)| *k == id)?;
        let (_, scene, t, _) = p.swap_remove(i);
        Some((scene, t))
    }

    /// Asks for a scene to be made ready for the next hover.
    pub fn prepare(&mut self, spec: &Spec, cfg: &Config) {
        let id = scene_id(spec, cfg);
        if self.prepared.lock().unwrap().iter().any(|(k, ..)| *k == id) {
            self.preparing.remove(&id);
            return;
        }
        if self.preparing.insert(id) {
            let _ = self.tx.send(Job::Prepare { spec: spec.clone(), cfg: Box::new(cfg.clone()) });
        }
    }

    /// Forgets that a scene was asked for (it was used), so it is prepared again.
    pub fn used(&mut self, spec: &Spec, cfg: &Config) {
        self.preparing.remove(&scene_id(spec, cfg));
    }
}

fn keep_prepared(p: &Prepared, id: String, scene: Scene, t: f32) {
    let mut v = p.lock().unwrap();
    v.retain(|(k, ..)| *k != id);
    v.push((id, scene, t, Instant::now()));
    if v.len() > MAX_PREPARED {
        // oldest first out
        let oldest = v.iter().enumerate().min_by_key(|(_, e)| e.3).map(|(i, _)| i).unwrap();
        v.swap_remove(oldest);
    }
}

fn prepare(spec: &Spec, cfg: &Config, p: &Prepared) {
    let id = scene_id(spec, cfg);
    if p.lock().unwrap().iter().any(|(k, ..)| *k == id) {
        return;
    }
    if let Ok(mut scene) = make_scene(spec, cfg, false) {
        let t = still_time(&scene);
        if scene.update(t).is_ok() {
            keep_prepared(p, id, scene, t);
        }
    }
}

fn render_still(key: u64, spec: &Spec, cfg: &Config, out: (u32, u32), persist: bool, p: &Prepared) -> Option<ColorImage> {
    let path = cache_path(key);
    if let Ok(img) = image::open(&path) {
        let rgb = img.to_rgb8();
        if (rgb.width(), rgb.height()) == out {
            let px = rgb.pixels().map(|q| Color32::from_rgb(q[0], q[1], q[2])).collect();
            prepare(spec, cfg, p);
            return Some(ColorImage::new([out.0 as usize, out.1 as usize], px));
        }
    }
    let mut scene = make_scene(spec, cfg, false).ok()?;
    let t = still_time(&scene);
    scene.update(t).ok()?;
    let mut f = Frame::new(scene.cols(), scene.rows(), cfg, out);
    f.paint(scene.grid());
    let img = f.image();
    if !persist {
        keep_prepared(p, scene_id(spec, cfg), scene, t);
        return Some(img);
    }
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    let bytes: Vec<u8> = f.pixels.iter().flat_map(|c| [c.r(), c.g(), c.b()]).collect();
    if let Some(buf) = image::RgbImage::from_raw(f.out.0, f.out.1, bytes) {
        let tmp = path.with_extension("png.part");
        if buf.save_with_format(&tmp, image::ImageFormat::Png).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    keep_prepared(p, scene_id(spec, cfg), scene, t);
    Some(img)
}

/// Keeps the disk cache to the 400 most recently written stills.
fn prune_cache() {
    let dir = config::cache_dir().join("previews");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> =
        rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if files.len() > 400 {
        files.sort();
        for (_, p) in &files[..files.len() - 300] {
            let _ = std::fs::remove_file(p);
        }
    }
}

// ------------------------------------------------------------- animation --

struct Shared {
    pixels: Vec<Color32>,
    size: (u32, u32),
    dirty: Option<[u32; 4]>,
    failed: bool,
    /// How long after the hover the first frame was ready.
    first: Option<Duration>,
}

/// Where the animation's scene comes from.
pub enum Source {
    /// Prepared by the still worker, at time `t`.
    Ready(Box<Scene>, f32),
    /// Built in the animation thread (replaying the intro).
    Build { spec: Spec, cfg: Box<Config>, intro: bool },
}

/// The one animated preview: a thread playing a scene at preview size.
pub struct Anim {
    pub id: String,
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    tex: Option<TextureHandle>,
    prepared: bool,
}

impl Anim {
    pub fn start(id: String, source: Source, cfg: &Config, out: (u32, u32), ctx: &egui::Context) -> Anim {
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Mutex::new(Shared { pixels: Vec::new(), size: (0, 0), dirty: None, failed: false, first: None }));
        let (st, sh, c, cfg) = (stop.clone(), shared.clone(), ctx.clone(), cfg.clone());
        let hovered_at = Instant::now();
        let prepared = matches!(source, Source::Ready(..));
        let _ = std::thread::Builder::new().name("preview-anim".into()).spawn(move || {
            let (mut scene, t0) = match source {
                Source::Ready(s, t) => (*s, t),
                Source::Build { spec, cfg, intro } => match make_scene(&spec, &cfg, intro) {
                    Ok(s) => (s, 0.0),
                    Err(_) => {
                        sh.lock().unwrap().failed = true;
                        return;
                    }
                },
            };
            let mut f = Frame::new(scene.cols(), scene.rows(), &cfg, out);
            {
                let mut s = sh.lock().unwrap();
                s.size = f.out;
                s.pixels = vec![Color32::BLACK; f.pixels.len()];
            }
            let start = Instant::now();
            while !st.load(Ordering::Relaxed) {
                let began = Instant::now();
                let t = t0 + start.elapsed().as_secs_f32();
                if scene.update(t).is_err() {
                    break;
                }
                if let Some(r) = f.paint(scene.grid()) {
                    let mut s = sh.lock().unwrap();
                    let w = f.out.0 as usize;
                    for y in r[1] as usize..r[3] as usize {
                        let a = y * w + r[0] as usize;
                        let b = y * w + r[2] as usize;
                        s.pixels[a..b].copy_from_slice(&f.pixels[a..b]);
                    }
                    s.first.get_or_insert_with(|| hovered_at.elapsed());
                    s.dirty = Some(match s.dirty {
                        Some(d) => [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])],
                        None => r,
                    });
                    drop(s);
                    repaint(&c);
                }
                if scene.is_static(t) {
                    // Nothing more will change: idle until stopped.
                    while !st.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    break;
                }
                let step = scene.interval(t).max(1.0 / MAX_FPS);
                if let Some(rest) = Duration::from_secs_f32(step).checked_sub(began.elapsed()) {
                    std::thread::sleep(rest);
                }
            }
        });
        Anim { id, stop, shared, tex: None, prepared }
    }

    /// Time from the hover to the first frame, and whether the scene was
    /// prepared in advance.
    pub fn start_latency(&self) -> (Option<Duration>, bool) {
        (self.shared.lock().unwrap().first, self.prepared)
    }

    /// Uploads what changed since the last call (only that rectangle) and
    /// returns the texture, once the first frame is in.
    pub fn texture(&mut self, ctx: &egui::Context) -> Option<TextureId> {
        let mut s = self.shared.lock().unwrap();
        if let Some([x0, y0, x1, y1]) = s.dirty.take() {
            let opts = texture_options(s.size);
            match &mut self.tex {
                None => {
                    let img = ColorImage::new([s.size.0 as usize, s.size.1 as usize], s.pixels.clone());
                    UPLOADED.fetch_add(s.pixels.len() as u64 * 4, Ordering::Relaxed);
                    self.tex = Some(ctx.load_texture("preview-anim", img, opts));
                }
                Some(t) => {
                    let (w, rw, rh) = (s.size.0 as usize, (x1 - x0) as usize, (y1 - y0) as usize);
                    let mut px = Vec::with_capacity(rw * rh);
                    for y in y0 as usize..y1 as usize {
                        px.extend_from_slice(&s.pixels[y * w + x0 as usize..][..rw]);
                    }
                    UPLOADED.fetch_add(px.len() as u64 * 4, Ordering::Relaxed);
                    t.set_partial([x0 as usize, y0 as usize], ColorImage::new([rw, rh], px), opts);
                }
            }
        }
        self.tex.as_ref().map(|t| t.id())
    }

    pub fn failed(&self) -> bool {
        self.shared.lock().unwrap().failed
    }
}

impl Drop for Anim {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_previews_supersample_and_only_report_what_changed() {
        let cfg = Config::default();
        let mut scene = make_scene(&Spec::Look("plasma"), &cfg, false).unwrap();
        assert_eq!((scene.cols(), scene.rows()), (320, 90));
        scene.update(1.0).unwrap();
        let mut f = Frame::new(scene.cols(), scene.rows(), &cfg, CARD_PX);
        assert_eq!(f.k, 2, "a 480 px card gets a 960 px canvas: 3 px cells");
        assert_eq!(f.paint(scene.grid()), Some([0, 0, 480, 270]));
        assert_eq!(f.paint(scene.grid()), None, "nothing changed, nothing to upload");
        // tiny and odd sizes never panic
        for out in [(0, 0), (1, 1), (100, 56), (1301, 731)] {
            let mut f = Frame::new(scene.cols(), scene.rows(), &cfg, out);
            f.paint(scene.grid());
        }
    }

    #[test]
    fn still_keys_change_with_settings_and_size() {
        let spec = Spec::Look("aurora");
        let a = Config::default();
        let mut b = a.clone();
        b.display.brightness = 1.3;
        assert_ne!(still_key(&spec, &a, CARD_PX), still_key(&spec, &b, CARD_PX));
        assert_ne!(still_key(&spec, &a, CARD_PX), still_key(&spec, &a, (1280, 720)));
        assert_eq!(still_key(&spec, &a, CARD_PX), still_key(&spec, &a.clone(), CARD_PX));
    }
}
