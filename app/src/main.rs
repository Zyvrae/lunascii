//! lunascii-app: the settings app. A separate process that opens on demand
//! and exits completely when its window closes; the wallpaper player runs
//! on its own and is only started, stopped or restarted from here.

mod previews;
mod theme;

use eframe::egui::{self, pos2, vec2, Align, Color32, CornerRadius, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use lunascii::config::{self, Config};
use lunascii::scene::Spec;
use lunascii::{clip, convert, daemon, glyphs, intro, looks};
use previews::{Anim, Source, Stills, CARD_PX};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use theme::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Library,
    Looks,
    Settings,
}

struct Item {
    spec: Spec,
    name: String,
    meta: String,
}

struct Job {
    name: String,
    progress: Arc<AtomicU32>,
    result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
}

/// A preview the pointer is over this frame: the one to animate.
struct Hover {
    id: String,
    spec: Spec,
    out: (u32, u32),
    intro: bool,
}

/// What `--fps` shows.
#[derive(Default)]
struct FpsStats {
    frames: VecDeque<Instant>,
    uploaded: u64,
    upload_rate: VecDeque<(Instant, u64)>,
}

struct App {
    cfg: Config,
    saved: Config,
    /// The settings previews are drawn with: `cfg`, debounced while a slider moves.
    view_cfg: Config,
    cfg_changed: Option<Instant>,
    page: Page,
    library: Vec<Item>,
    looks: Vec<Item>,
    selected: Spec,
    stills: Stills,
    anim: Option<Anim>,
    hover: Option<Hover>,
    /// Bumped by a click on the big preview: replays the intro.
    replay: u32,
    fps: Option<FpsStats>,
    /// LUNASCII_APP_HOVER=x,y: treat that point (in points) as hovered, to
    /// measure an animating preview where no pointer can be simulated.
    fake_hover: Option<egui::Pos2>,
    /// Whether files can be dropped on the window (X11 only).
    drops: bool,
    jobs: Vec<Job>,
    message: Option<(String, bool, Instant)>,
    running: Option<i32>,
    last_poll: Instant,
}

fn spec_name(spec: &Spec) -> String {
    match spec {
        Spec::Clip(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        Spec::Look(n) => {
            let mut c = n.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

fn scan_library() -> Vec<Item> {
    let mut v: Vec<(std::time::SystemTime, Item)> = std::fs::read_dir(config::data_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "luna"))
        .filter_map(|e| {
            let path = e.path();
            let modified = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            let h = clip::Clip::open(&path).ok()?.header;
            let meta = if h.frames == 1 {
                format!("Image · {}×{}", h.cols, h.rows)
            } else {
                format!("Video · {:.1} s · {}×{}", h.frames as f32 / h.fps, h.cols, h.rows)
            };
            let spec = Spec::Clip(path);
            Some((modified, Item { name: spec_name(&spec), spec, meta }))
        })
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.0));
    v.into_iter().map(|(_, i)| i).collect()
}

fn rss_mib(pid: i32) -> Option<f32> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb: f32 = s.lines().find(|l| l.starts_with("VmRSS:"))?.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

impl App {
    fn new(cc: &eframe::CreationContext, page: Page, select: Option<String>, files: Vec<PathBuf>, fps: bool, drops: bool) -> App {
        theme::install(&cc.egui_ctx);
        let cfg = Config::load().unwrap_or_else(|e| {
            eprintln!("lunascii-app: {e}; using defaults");
            Config::default()
        });
        let looks = looks::LOOKS
            .iter()
            .map(|(n, _, d)| Item { spec: Spec::Look(n), name: spec_name(&Spec::Look(n)), meta: (*d).to_owned() })
            .collect();
        let library = scan_library();
        let current = cfg.wallpaper.current.as_deref().and_then(|s| Spec::parse(s).ok());
        let selected = select
            .and_then(|s| {
                library
                    .iter()
                    .map(|i: &Item| &i.spec)
                    .find(|sp| spec_name(sp).eq_ignore_ascii_case(&s))
                    .cloned()
                    .or_else(|| Spec::parse(&s).ok())
            })
            .or(current)
            .or_else(|| library.first().map(|i| i.spec.clone()))
            .unwrap_or(Spec::Look("aurora"));
        let mut app = App {
            saved: cfg.clone(),
            view_cfg: cfg.clone(),
            cfg,
            cfg_changed: None,
            page,
            library,
            looks,
            selected,
            stills: Stills::new(&cc.egui_ctx),
            anim: None,
            hover: None,
            replay: 0,
            fps: fps.then(FpsStats::default),
            drops,
            fake_hover: std::env::var("LUNASCII_APP_HOVER").ok().and_then(|v| {
                let (x, y) = v.split_once(',')?;
                Some(pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
            }),
            jobs: Vec::new(),
            message: None,
            running: daemon::running(),
            last_poll: Instant::now(),
        };
        for f in files {
            app.import(f, &cc.egui_ctx);
        }
        app
    }

    fn applied(&self) -> Option<Spec> {
        self.saved.wallpaper.current.as_deref().and_then(|s| Spec::parse(s).ok())
    }

    fn flash(&mut self, text: impl Into<String>, error: bool) {
        self.message = Some((text.into(), error, Instant::now()));
    }

    /// Converts a dropped or chosen file into the library, in the background.
    fn import(&mut self, input: PathBuf, ctx: &egui::Context) {
        if input.extension().is_some_and(|e| e == "luna") {
            let dest = config::data_dir().join(input.file_name().unwrap());
            let _ = std::fs::create_dir_all(config::data_dir());
            match std::fs::copy(&input, &dest) {
                Ok(_) => {
                    self.library = scan_library();
                    self.selected = Spec::Clip(dest);
                }
                Err(e) => self.flash(format!("{}: {e}", input.display()), true),
            }
            return;
        }
        let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "clip".into());
        let out = config::data_dir().join(format!("{stem}.luna"));
        let mut opts = self.cfg.convert.options();
        opts.cell_w = self.cfg.display.cell_width.max(2);
        opts.cell_h = self.cfg.display.cell_height.max(2);
        let progress = Arc::new(AtomicU32::new(0));
        let result = Arc::new(Mutex::new(None));
        let (p, r, c) = (progress.clone(), result.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = std::fs::create_dir_all(config::data_dir());
            let res = convert::convert_with_progress(&input, &out, &opts, &mut |f| {
                p.store(f.to_bits(), Ordering::Relaxed);
                c.request_repaint();
            })
            .map(|_| out)
            .map_err(|e| format!("{}: {e}", input.display()));
            *r.lock().unwrap() = Some(res);
            c.request_repaint();
        });
        self.jobs.push(Job { name: stem, progress, result });
        self.page = Page::Library;
    }

    fn poll(&mut self) {
        let mut done = Vec::new();
        self.jobs.retain(|j| match j.result.lock().unwrap().take() {
            Some(r) => {
                done.push(r);
                false
            }
            None => true,
        });
        for r in done {
            match r {
                Ok(path) => {
                    self.library = scan_library();
                    self.flash(format!("Added {}", spec_name(&Spec::Clip(path.clone()))), false);
                    self.selected = Spec::Clip(path);
                }
                Err(e) => self.flash(e, true),
            }
        }
        if self.last_poll.elapsed() > Duration::from_secs(1) {
            self.running = daemon::running();
            self.last_poll = Instant::now();
        }
    }

    fn apply(&mut self) {
        self.cfg.wallpaper.current = Some(self.selected.to_config_string());
        match self.cfg.save() {
            Ok(()) => {
                self.saved = self.cfg.clone();
                match daemon::spawn(&self.selected.to_config_string()) {
                    Ok(pid) => {
                        self.running = Some(pid);
                        self.flash(format!("Now showing {}", spec_name(&self.selected)), false);
                    }
                    Err(e) => self.flash(format!("Saved, but couldn't start the wallpaper: {e}"), true),
                }
            }
            Err(e) => self.flash(e, true),
        }
    }

    fn toggle_play(&mut self) {
        if self.running.is_some() {
            daemon::stop();
            self.running = None;
        } else {
            let what = self.saved.wallpaper.current.clone().unwrap_or_else(|| self.selected.to_config_string());
            match daemon::spawn(&what) {
                Ok(pid) => self.running = Some(pid),
                Err(e) => self.flash(e, true),
            }
        }
    }

    /// Draws the preview of `spec` into `rect`: its cached still, or the
    /// live animation while the pointer is over it. `out` is the texture size.
    #[allow(clippy::too_many_arguments)]
    fn preview(&mut self, ui: &Ui, rect: Rect, slot: &str, spec: &Spec, out: (u32, u32), hovered: bool, intro: bool) {
        let ctx = ui.ctx().clone();
        let radius = if out == CARD_PX { 6 } else { RADIUS };
        let hovered = hovered || self.fake_hover.is_some_and(|p| rect.contains(p));
        ui.painter().rect_filled(rect, CornerRadius::same(radius), Color32::BLACK);
        let id = format!("{slot}|{}|{}x{}|{}", spec.to_config_string(), out.0, out.1, if intro { self.replay } else { 0 });
        let mut tex = None;
        if hovered {
            self.hover = Some(Hover { id: id.clone(), spec: spec.clone(), out, intro });
            if let Some(a) = self.anim.as_mut().filter(|a| a.id == id) {
                tex = a.texture(&ctx);
            }
        }
        // Each preview keeps its own fallback still: slot plus spec.
        let persist = !ui.ctx().input(|i| i.pointer.any_down());
        let still = self.stills.get(&format!("{slot}:{}", spec.to_config_string()), spec, &self.view_cfg, out, persist);
        if still.is_some() {
            self.stills.prepare(spec, &self.view_cfg);
        }
        match tex.or(still) {
            Some(t) => {
                egui::Image::from_texture(egui::load::SizedTexture::new(t, rect.size())).corner_radius(radius).paint_at(ui, rect);
            }
            None if self.stills.failed(spec, &self.view_cfg, out) => {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Can't preview this", regular(13.0), TEXT2);
            }
            None => {}
        }
    }

    /// Starts or stops the hover animation to match what the pointer is over.
    fn sync_animation(&mut self, ctx: &egui::Context) {
        let want = self.hover.take();
        match (want, self.anim.as_ref()) {
            (None, Some(_)) => self.anim = None,
            (Some(h), a) if a.is_none_or(|a| a.id != h.id) => {
                let cfg = self.view_cfg.clone();
                let source = if h.intro {
                    Source::Build { spec: h.spec.clone(), cfg: Box::new(cfg.clone()), intro: true }
                } else {
                    match self.stills.take_prepared(&h.spec, &cfg) {
                        Some((scene, t)) => {
                            self.stills.used(&h.spec, &cfg);
                            Source::Ready(Box::new(scene), t)
                        }
                        None => Source::Build { spec: h.spec.clone(), cfg: Box::new(cfg.clone()), intro: false },
                    }
                };
                self.anim = Some(Anim::start(h.id, source, &cfg, h.out, ctx));
            }
            _ => {}
        }
        if self.anim.as_ref().is_some_and(|a| a.failed()) {
            self.anim = None;
        }
    }

    /// Lets previews follow the settings: at once for a click, a typed value
    /// or a released slider, and at most every 100 ms while a slider is dragged.
    fn debounce(&mut self, ctx: &egui::Context) {
        let differs = toml::to_string(&self.cfg).ok() != toml::to_string(&self.view_cfg).ok();
        if !differs {
            self.cfg_changed = None;
            return;
        }
        let since = *self.cfg_changed.get_or_insert_with(Instant::now);
        let wait = Duration::from_millis(100);
        // A held button means a slider is being dragged right now.
        if !ctx.input(|i| i.pointer.any_down()) || since.elapsed() >= wait {
            self.view_cfg = self.cfg.clone();
            self.cfg_changed = None;
            self.anim = None;
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(wait - since.elapsed());
        }
    }

    fn fps_overlay(&mut self, ctx: &egui::Context, cpu: Option<f32>) {
        let Some(f) = &mut self.fps else { return };
        let now = Instant::now();
        f.frames.push_back(now);
        while f.frames.front().is_some_and(|t| now - *t > Duration::from_secs(1)) {
            f.frames.pop_front();
        }
        let up = previews::UPLOADED.load(Ordering::Relaxed);
        f.upload_rate.push_back((now, up));
        while f.upload_rate.front().is_some_and(|(t, _)| now - *t > Duration::from_secs(1)) {
            f.upload_rate.pop_front();
        }
        let per_s = up - f.upload_rate.front().map_or(up, |(_, u)| *u);
        f.uploaded = up;
        let dt =
            if f.frames.len() >= 2 { (f.frames[f.frames.len() - 1] - f.frames[f.frames.len() - 2]).as_secs_f32() * 1000.0 } else { 0.0 };
        let text = format!(
            "{} fps · frame every {:.1} ms · CPU {:.2} ms/frame · upload {:.0} KB/s · {}",
            f.frames.len(),
            dt,
            cpu.unwrap_or(0.0) * 1000.0,
            per_s as f32 / 1024.0,
            match &self.anim {
                Some(a) => match a.start_latency() {
                    (Some(d), prep) =>
                        format!("animating (first frame {:.1} ms{})", d.as_secs_f32() * 1000.0, if prep { ", preloaded" } else { "" }),
                    (None, _) => "animating".into(),
                },
                None => "idle".into(),
            }
        );
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("fps-overlay")));
        let r = ctx.content_rect();
        let g = p.layout_no_wrap(text, egui::FontId::monospace(12.0), Color32::from_rgb(0xA8, 0xFF, 0xB8));
        let pos = pos2(r.right() - g.size().x - 14.0, r.top() + 8.0);
        p.rect_filled(
            Rect::from_min_size(pos - vec2(6.0, 4.0), g.size() + vec2(12.0, 8.0)),
            CornerRadius::same(6),
            Color32::from_black_alpha(200),
        );
        p.galley(pos, g, Color32::WHITE);
    }

    // ------------------------------------------------------------- layout --

    fn sidebar(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        wordmark_ui(ui);
        ui.add_space(24.0);
        for (page, label) in [(Page::Library, "Library"), (Page::Looks, "Looks"), (Page::Settings, "Settings")] {
            let on = self.page == page;
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
            if resp.hovered() || on {
                ui.painter().rect_filled(rect, CornerRadius::same(RADIUS), if on { HOVER } else { CARD });
            }
            let fg = if on { TEXT } else { TEXT2 };
            nav_icon(ui, page, rect.left_center() + vec2(22.0, 0.0), if on { ACCENT } else { fg });
            ui.painter().text(rect.left_center() + vec2(44.0, 0.0), egui::Align2::LEFT_CENTER, label, semibold(15.0), fg);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.page = page;
            }
        }
        ui.add_space(20.0);
        ui.label(RichText::new("YOUR WALLPAPERS").font(semibold(11.0)).color(TEXT2));
        ui.add_space(4.0);
        let applied = self.applied();
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("side-lib").show(ui, |ui| {
            for it in &self.library {
                let on = it.spec == self.selected;
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                if resp.hovered() || on {
                    ui.painter().rect_filled(rect, CornerRadius::same(6), if on { HOVER } else { CARD });
                }
                let live = applied.as_ref() == Some(&it.spec);
                let col = if live {
                    ACCENT
                } else if on {
                    TEXT
                } else {
                    TEXT2
                };
                ui.painter().text(rect.left_center() + vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, &it.name, regular(13.5), col);
                if live {
                    ui.painter().circle_filled(rect.right_center() - vec2(12.0, 0.0), 3.5, ACCENT);
                }
                if resp.clicked() {
                    pick = Some(it.spec.clone());
                }
            }
            if self.library.is_empty() {
                ui.label(RichText::new("Add a video or photo from the Library page.").color(TEXT2).size(12.5));
            }
        });
        if let Some(s) = pick {
            self.selected = s;
        }
    }

    fn now_bar(&mut self, ui: &mut Ui) {
        let spec = self.selected.clone();
        let h = ui.available_height();
        let applied = self.applied();
        let is_applied = applied.as_ref() == Some(&spec);
        let dirty = !is_applied || self.cfg_differs();
        ui.horizontal_centered(|ui| {
            // left: what is selected
            let left = ui.available_width() / 3.0;
            ui.allocate_ui_with_layout(vec2(left, h), Layout::left_to_right(Align::Center), |ui| {
                let (r, _) = ui.allocate_exact_size(vec2(100.0, 56.0), Sense::hover());
                if let Some(t) = self.stills.get("now", &spec, &self.view_cfg, CARD_PX, !ui.ctx().input(|i| i.pointer.any_down())) {
                    egui::Image::from_texture(egui::load::SizedTexture::new(t, r.size())).corner_radius(6).paint_at(ui, r);
                }
                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.label(RichText::new(spec_name(&spec)).font(semibold(15.0)).color(TEXT));
                    let sub = match (is_applied, self.running.is_some()) {
                        (true, true) => "Now showing".to_string(),
                        (true, false) => "Applied · paused".to_string(),
                        (false, _) => match &applied {
                            Some(a) => format!("Previewing · showing {}", spec_name(a)),
                            None => "Previewing".into(),
                        },
                    };
                    ui.label(RichText::new(sub).size(12.5).color(if is_applied { ACCENT } else { TEXT2 }));
                });
            });
            // middle: play / pause the wallpaper
            let mid = ui.available_width() / 2.0;
            ui.allocate_ui_with_layout(vec2(mid, h), Layout::top_down(Align::Center), |ui| {
                ui.add_space((h - 62.0).max(0.0) / 2.0);
                let (r, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
                let s = if resp.hovered() { 21.0 } else { 20.0 };
                ui.painter().circle_filled(r.center(), s, TEXT);
                let c = r.center();
                if self.running.is_some() {
                    for dx in [-4.5, 4.5] {
                        ui.painter().rect_filled(
                            Rect::from_center_size(c + vec2(dx, 0.0), vec2(4.0, 14.0)),
                            CornerRadius::same(1),
                            Color32::BLACK,
                        );
                    }
                } else {
                    let pts = vec![c + vec2(-4.0, -8.0), c + vec2(-4.0, 8.0), c + vec2(9.0, 0.0)];
                    ui.painter().add(egui::Shape::convex_polygon(pts, Color32::BLACK, Stroke::NONE));
                }
                if resp.on_hover_text(if self.running.is_some() { "Stop the wallpaper" } else { "Start the wallpaper" }).clicked() {
                    self.toggle_play();
                }
                let status = match self.running {
                    Some(pid) => match rss_mib(pid) {
                        Some(m) => format!("Wallpaper running · {m:.0} MB"),
                        None => "Wallpaper running".into(),
                    },
                    None => "Wallpaper stopped".into(),
                };
                ui.label(RichText::new(status).size(11.5).color(TEXT2));
            });
            // right: apply
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if ui
                    .add(Pill::primary("Apply").enabled(dirty || self.running.is_none()))
                    .on_hover_text("Save settings and show this as your wallpaper")
                    .clicked()
                {
                    self.apply();
                }
                if let Some((m, err, at)) = &self.message {
                    if at.elapsed() < Duration::from_secs(6) {
                        ui.label(RichText::new(m).size(12.5).color(if *err { Color32::from_rgb(0xF1, 0x5E, 0x6C) } else { TEXT2 }));
                    }
                }
            });
        });
    }

    fn cfg_differs(&self) -> bool {
        toml::to_string(&self.cfg).ok() != toml::to_string(&self.saved).ok()
    }

    fn big_preview(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let w = ui.available_width();
        let share = if self.page == Page::Settings { 0.34 } else { 0.56 };
        let h = (w * 9.0 / 16.0).min(ctx.content_rect().height() * share).max(180.0);
        let w = h * 16.0 / 9.0;
        let ppp = ctx.pixels_per_point();
        // Round the texture size so small window resizes reuse the same still.
        let snap = |v: f32| ((v * ppp / 16.0).round() as u32 * 16).max(64);
        let out = (snap(w), snap(h));
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
        let hovered = resp.hovered();
        let spec = self.selected.clone();
        let intro = self.replay > 0;
        self.preview(ui, rect, "big", &spec, out, hovered, intro);
        if resp.on_hover_text("Hover to play · click to replay the intro").clicked() {
            self.replay += 1;
        }
        if !hovered && self.replay > 0 && self.anim.is_none() {
            self.replay = 0;
        }
    }

    fn cards(&mut self, ui: &mut Ui, items: Vec<(Spec, String, String)>) {
        let applied = self.applied();
        let gap = 16.0;
        let n = ((ui.available_width() + gap) / (220.0 + gap)).floor().max(1.0) as usize;
        let cw = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
        let th = (cw - 24.0) * 9.0 / 16.0;
        for row in items.chunks(n) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (spec, name, meta) in row {
                    let (rect, resp) = ui.allocate_exact_size(vec2(cw, th + 24.0 + 52.0), Sense::click());
                    let on = *spec == self.selected;
                    let fill = if resp.hovered() || on { HOVER } else { CARD };
                    ui.painter().rect_filled(rect, CornerRadius::same(RADIUS), fill);
                    if on {
                        ui.painter().rect_stroke(rect, CornerRadius::same(RADIUS), Stroke::new(1.5, ACCENT), StrokeKind::Inside);
                    }
                    let tr = Rect::from_min_size(rect.min + vec2(12.0, 12.0), vec2(cw - 24.0, th));
                    if ui.is_rect_visible(tr) {
                        self.preview(ui, tr, "card", spec, CARD_PX, resp.hovered(), false);
                    }
                    let ty = tr.bottom() + 12.0;
                    ui.painter().text(pos2(rect.left() + 12.0, ty), egui::Align2::LEFT_TOP, name, semibold(14.5), TEXT);
                    let meta = ui.painter().layout(meta.clone(), regular(12.0), TEXT2, cw - 24.0);
                    let clip_rect = Rect::from_min_max(pos2(rect.left() + 12.0, ty + 22.0), pos2(rect.right() - 12.0, rect.bottom() - 6.0));
                    ui.painter().with_clip_rect(clip_rect).galley(clip_rect.min, meta, TEXT2);
                    if applied.as_ref() == Some(spec) {
                        let b = Rect::from_min_size(tr.min + vec2(8.0, 8.0), vec2(64.0, 20.0));
                        ui.painter().rect_filled(b, CornerRadius::same(10), ACCENT);
                        ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, "SHOWING", semibold(10.0), ON_ACCENT);
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.selected = spec.clone();
                    }
                }
            });
            ui.add_space(gap - 10.0);
        }
    }

    fn library_page(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Your wallpapers").font(semibold(20.0)).color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add(Pill::secondary("Add file…")).on_hover_text("Choose a video or photo to convert").clicked() {
                    if let Some(p) = pick_file() {
                        let ctx = ui.ctx().clone();
                        self.import(p, &ctx);
                    } else {
                        self.flash("No file chooser found (zenity or kdialog): drop the file on the window instead", true);
                    }
                }
                let hint = if self.drops { "or drop a video or photo anywhere" } else { "drag and drop: start with --x11" };
                ui.label(RichText::new(hint).size(12.5).color(TEXT2));
            });
        });
        ui.add_space(6.0);
        for j in &self.jobs {
            theme::card_frame(CARD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let p = f32::from_bits(j.progress.load(Ordering::Relaxed));
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Converting {}", j.name)).font(semibold(14.0)).color(TEXT));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", p * 100.0)).color(TEXT2));
                    });
                });
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(2), HOVER);
                ui.painter().rect_filled(
                    Rect::from_min_size(r.min, vec2(r.width() * p.clamp(0.0, 1.0), 4.0)),
                    CornerRadius::same(2),
                    ACCENT,
                );
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.library.is_empty() && self.jobs.is_empty() {
            theme::card_frame(CARD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    ui.label(RichText::new("Nothing here yet").font(semibold(18.0)).color(TEXT));
                    ui.label(
                        RichText::new(
                            "Add a video or photo (Add file…, or drop it here with --x11) and it becomes a live ASCII wallpaper.",
                        )
                        .color(TEXT2),
                    );
                    ui.add_space(24.0);
                });
            });
        }
        let items = self.library.iter().map(|i| (i.spec.clone(), i.name.clone(), i.meta.clone())).collect();
        self.cards(ui, items);
    }

    fn looks_page(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Looks").font(semibold(20.0)).color(TEXT));
        ui.label(RichText::new("Generative wallpapers that need no file.").color(TEXT2));
        ui.add_space(6.0);
        let items = self.looks.iter().map(|i| (i.spec.clone(), i.name.clone(), i.meta.clone())).collect();
        self.cards(ui, items);
    }

    fn settings_page(&mut self, ui: &mut Ui) {
        let row = |ui: &mut Ui, label: &str, hint: &str, add: &mut dyn FnMut(&mut Ui)| {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(vec2(240.0, 36.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_min_width(240.0);
                    ui.set_max_width(240.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(label).font(semibold(14.0)).color(TEXT));
                    if !hint.is_empty() {
                        ui.label(RichText::new(hint).size(12.0).color(TEXT2));
                    }
                });
                add(ui);
            });
            ui.add_space(6.0);
        };
        let section = |ui: &mut Ui, title: &str, body: &mut dyn FnMut(&mut Ui)| {
            ui.add_space(6.0);
            ui.label(RichText::new(title).font(semibold(20.0)).color(TEXT));
            ui.add_space(4.0);
            theme::card_frame(CARD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
        };
        let cfg = &mut self.cfg;
        section(ui, "Appearance", &mut |ui| {
            row(ui, "Style", "", &mut |ui| {
                segmented(ui, &mut cfg.display.style, &[("colour", "Colour"), ("classic", "Classic"), ("mono", "Mono")]);
            });
            if cfg.display.style.eq_ignore_ascii_case("colour") {
                row(ui, "Background tint", "Each cell's own colour, darkened", &mut |ui| {
                    ui.add(egui::Slider::new(&mut cfg.display.tint, 0.0..=0.6).fixed_decimals(2));
                });
            }
            row(ui, "Character set", "Glyphs from dark to bright", &mut |ui| {
                let current = if cfg.display.charset.is_empty() { "As converted".to_string() } else { cfg.display.charset.clone() };
                egui::ComboBox::from_id_salt("charset").width(220.0).selected_text(current).show_ui(ui, |ui| {
                    ui.selectable_value(&mut cfg.display.charset, String::new(), "As converted");
                    for (name, ramp) in glyphs::PRESETS {
                        let label = format!("{name}   {}", ramp.chars().take(14).collect::<String>());
                        ui.selectable_value(&mut cfg.display.charset, (*name).to_string(), label);
                    }
                });
            });
            row(ui, "Cell size", "Looks and new imports", &mut |ui| {
                let mut w = cfg.display.cell_width as f32;
                if ui
                    .add(egui::Slider::new(&mut w, 4.0..=16.0).step_by(1.0).custom_formatter(|v, _| format!("{v:.0} × {:.0} px", v * 2.0)))
                    .changed()
                {
                    cfg.display.cell_width = w as u32;
                    cfg.display.cell_height = w as u32 * 2;
                    cfg.convert.cell_width = cfg.display.cell_width;
                    cfg.convert.cell_height = cfg.display.cell_height;
                }
            });
        });
        section(ui, "Colour", &mut |ui| {
            row(ui, "Brightness", "", &mut |ui| {
                ui.add(egui::Slider::new(&mut cfg.display.brightness, 0.5..=2.0).fixed_decimals(2));
            });
            row(ui, "Contrast", "", &mut |ui| {
                ui.add(egui::Slider::new(&mut cfg.display.contrast, 0.5..=2.0).fixed_decimals(2));
            });
            row(ui, "Saturation", "", &mut |ui| {
                ui.add(egui::Slider::new(&mut cfg.display.saturation, 0.0..=2.5).fixed_decimals(2));
            });
            row(ui, "", "", &mut |ui| {
                if ui.add(Pill::secondary("Reset colours")).clicked() {
                    let d = config::Config::default().display;
                    (cfg.display.brightness, cfg.display.contrast, cfg.display.saturation, cfg.display.tint) =
                        (d.brightness, d.contrast, d.saturation, d.tint);
                }
            });
        });
        section(ui, "Intro", &mut |ui| {
            row(ui, "Play an intro", "On every start", &mut |ui| {
                toggle(ui, &mut cfg.intro.enabled);
            });
            if cfg.intro.enabled {
                row(ui, "Animation", "2–3 intros chained, different every start", &mut |ui| {
                    let mut opts: Vec<(String, String)> =
                        vec![("random".into(), "Random sequence".into()), ("random-one".into(), "Random single".into())];
                    let cap = |k: &str| {
                        let mut c = k.chars();
                        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                    };
                    opts.extend(intro::KINDS.iter().map(|k| (k.to_string(), format!("{} only", cap(k)))));
                    let cur = cfg.intro.style.trim().to_ascii_lowercase();
                    let label = match opts.iter().find(|(k, _)| *k == cur || (cur == "single" && k == "random-one")) {
                        Some((_, l)) => l.clone(),
                        // a fixed chain from the config file, e.g. "rain, decode, bloom"
                        None => {
                            let kinds = cfg.intro.sequence(0);
                            let fixed = kinds.iter().map(|k| cap(k.name())).collect::<Vec<_>>().join(" → ");
                            let fixed = if fixed.is_empty() { "Random sequence".to_string() } else { fixed };
                            opts.push((cur.clone(), fixed.clone()));
                            fixed
                        }
                    };
                    egui::ComboBox::from_id_salt("intro").width(240.0).selected_text(label).show_ui(ui, |ui| {
                        for (k, l) in &opts {
                            ui.selectable_value(&mut cfg.intro.style, k.clone(), l);
                        }
                    });
                });
                row(ui, "Length", "Whole intro, in seconds", &mut |ui| {
                    ui.add(egui::Slider::new(&mut cfg.intro.length, 2.0..=8.0).step_by(0.5).suffix(" s"));
                });
                row(ui, "Colours", "", &mut |ui| {
                    segmented(ui, &mut cfg.intro.rain_palette, &[("wallpaper", "From the wallpaper"), ("green", "Green")]);
                });
            }
            row(ui, "Idle flicker", "Re-scramble a few glyphs on still images", &mut |ui| {
                toggle(ui, &mut cfg.intro.still_rescramble);
            });
        });
        ui.add_space(8.0);
        ui.label(
            RichText::new("Changes show in the preview right away. Apply saves them and restarts the wallpaper.").size(12.5).color(TEXT2),
        );
    }
}

/// A file chooser from the desktop, if one is installed.
fn pick_file() -> Option<PathBuf> {
    let tries: [(&str, &[&str]); 2] = [
        (
            "zenity",
            &[
                "--file-selection",
                "--title=Add a video or photo",
                "--file-filter=Media | *.mp4 *.mkv *.webm *.mov *.gif *.png *.jpg *.jpeg *.webp *.bmp *.luna",
            ],
        ),
        ("kdialog", &["--getopenfilename", ".", "video/* image/*"]),
    ];
    for (cmd, args) in tries {
        if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return (!s.is_empty()).then(|| PathBuf::from(s));
        }
    }
    None
}

fn nav_icon(ui: &Ui, page: Page, c: egui::Pos2, col: Color32) {
    let p = ui.painter();
    match page {
        Page::Library => {
            for (i, x) in [-6.0f32, -1.0, 4.0].iter().enumerate() {
                let h = [14.0, 14.0, 12.0][i];
                p.rect_filled(Rect::from_center_size(c + vec2(*x, (14.0 - h) / 2.0), vec2(3.0, h)), CornerRadius::same(1), col);
            }
            p.line_segment([c + vec2(7.0, -6.0), c + vec2(10.0, 7.0)], Stroke::new(2.5, col));
        }
        Page::Looks => {
            for (d, r) in [(vec2(-3.0, 2.0), 4.5), (vec2(5.0, -5.0), 2.5), (vec2(6.0, 5.0), 1.8)] {
                p.circle_filled(c + d, r, col);
            }
        }
        Page::Settings => {
            for (i, y) in [-5.0f32, 0.0, 5.0].iter().enumerate() {
                p.line_segment([c + vec2(-8.0, *y), c + vec2(8.0, *y)], Stroke::new(1.8, col));
                p.circle_filled(c + vec2([-3.0, 4.0, -1.0][i], *y), 2.6, col);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        self.stills.ingest(&ctx);
        // Files dropped on the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        for p in dropped {
            if p.as_os_str().is_empty() || !Path::new(&p).exists() {
                continue;
            }
            self.import(p, &ctx);
        }
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());

        egui::Panel::bottom("now")
            .exact_size(92.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin::symmetric(18, 10)).stroke(Stroke::new(1.0, HOVER)))
            .show(ui, |ui| self.now_bar(ui));
        egui::Panel::left("sidebar")
            .exact_size(240.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(Margin { left: 16, right: 16, top: 20, bottom: 12 }))
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 0 }))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false; 2]).show(ui, |ui| {
                    let title = match self.page {
                        Page::Library => "Library",
                        Page::Looks => "Looks",
                        Page::Settings => "Settings",
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).font(semibold(30.0)).color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(spec_name(&self.selected)).font(semibold(14.0)).color(TEXT2));
                        });
                    });
                    ui.add_space(10.0);
                    self.big_preview(ui);
                    ui.add_space(22.0);
                    match self.page {
                        Page::Library => self.library_page(ui),
                        Page::Looks => self.looks_page(ui),
                        Page::Settings => self.settings_page(ui),
                    }
                    ui.add_space(24.0);
                });
            });
        let busy_before = self.anim.is_some() || self.cfg_changed.is_some();
        self.debounce(&ctx);
        self.sync_animation(&ctx);
        if busy_before && self.anim.is_none() && self.cfg_changed.is_none() {
            // Back to idle: give freed preview buffers back to the system.
            // SAFETY: malloc_trim only releases free heap pages.
            unsafe {
                libc::malloc_trim(0);
            }
        }
        self.fps_overlay(&ctx, frame.info().cpu_usage);
        if std::env::var_os("LUNASCII_APP_DEBUG_REPAINT").is_some() {
            eprintln!("{:?} {:?}", Instant::now(), ctx.repaint_causes());
        }
        if hovering {
            let r = ctx.content_rect();
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("lunascii-drop-overlay")));
            p.rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(200));
            p.rect_stroke(r.shrink(16.0), CornerRadius::same(12), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
            p.text(r.center(), egui::Align2::CENTER_CENTER, "Drop to add to your library", semibold(24.0), TEXT);
        }
    }
}

const HELP: &str = "\
lunascii-app [OPTIONS] [FILE...]

Opens the lunascii settings. Files given are converted into the library.

  --page library|looks|settings   page to open on
  --select NAME                   wallpaper or look to select
  --wayland                       open as a native Wayland window (the default
                                  on Wayland: sharp at fractional scales)
  --x11                           open through X11/XWayland, where files can be
                                  dragged onto the window (winit can't receive
                                  drops on native Wayland yet)
  --fps                           show frame rate, CPU time per frame and GPU
                                  upload rate in the top-right corner";

fn main() -> eframe::Result<()> {
    // libxkbcommon logs an error when the locale has no Compose table (common
    // with LANG=C or minimal locales). It's harmless: only dead-key compose
    // sequences are affected. Keep it quiet unless asked for.
    if std::env::var_os("XKB_LOG_LEVEL").is_none() {
        std::env::set_var("XKB_LOG_LEVEL", "critical");
    }
    let mut page = Page::Library;
    let mut select = None;
    let mut files = Vec::new();
    let mut wayland = false;
    let mut x11 = false;
    let mut fps = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--page" => {
                page = match args.next().as_deref() {
                    Some("looks") => Page::Looks,
                    Some("settings") => Page::Settings,
                    _ => Page::Library,
                }
            }
            "--select" => select = args.next(),
            "--wayland" => wayland = true,
            "--x11" => x11 = true,
            "--fps" => fps = true,
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            f => files.push(PathBuf::from(f)),
        }
    }
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("lunascii")
            .with_app_id("lunascii-app")
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([960.0, 640.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    // Native Wayland by default (sharp at fractional scales); X11 when asked
    // (file drops) or when there is no Wayland session.
    let on_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let x11 = !wayland && (x11 || std::env::var_os("LUNASCII_APP_X11").is_some() || !on_wayland) && std::env::var_os("DISPLAY").is_some();
    if x11 {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    eframe::run_native("lunascii", options, Box::new(move |cc| Ok(Box::new(App::new(cc, page, select, files, fps, x11)))))
}
