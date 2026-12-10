//! lunascii-app: the settings app. A separate process that opens on demand
//! and exits completely when its window closes; the wallpaper player runs
//! on its own and is only started, stopped or restarted from here.

mod live;
mod theme;

use eframe::egui::{self, pos2, vec2, Align, Color32, CornerRadius, Layout, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Ui};
use live::{scene_key, Live};
use lunascii::config::{self, Config};
use lunascii::scene::Spec;
use lunascii::{clip, convert, daemon, glyphs, intro, looks};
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

struct App {
    cfg: Config,
    saved: Config,
    page: Page,
    library: Vec<Item>,
    looks: Vec<Item>,
    selected: Spec,
    preview: Option<Live>,
    /// Card thumbnails by spec string: still for clips, animated for looks.
    thumbs: Vec<(String, Live)>,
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
    fn new(cc: &eframe::CreationContext, page: Page, select: Option<String>, files: Vec<PathBuf>) -> App {
        theme::install(&cc.egui_ctx);
        let cfg = Config::load().unwrap_or_else(|e| {
            eprintln!("lunascii-app: {e}; using defaults");
            Config::default()
        });
        let looks =
            looks::LOOKS.iter().map(|(n, _, d)| Item { spec: Spec::Look(n), name: spec_name(&Spec::Look(n)), meta: (*d).to_owned() }).collect();
        let library = scan_library();
        let current = cfg.wallpaper.current.as_deref().and_then(|s| Spec::parse(s).ok());
        let selected = select
            .and_then(|s| library.iter().map(|i: &Item| &i.spec).find(|sp| spec_name(sp).eq_ignore_ascii_case(&s)).cloned().or_else(|| Spec::parse(&s).ok()))
            .or(current)
            .or_else(|| library.first().map(|i| i.spec.clone()))
            .unwrap_or(Spec::Look("aurora"));
        let mut app = App {
            saved: cfg.clone(),
            cfg,
            page,
            library,
            looks,
            selected,
            preview: None,
            thumbs: Vec::new(),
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

    /// The texture of a card thumbnail, created on first use.
    fn thumb(&mut self, ctx: &egui::Context, spec: &Spec, w: u32, h: u32, animate: bool) -> (egui::TextureId, Option<f32>) {
        let key = spec.to_config_string();
        let skey = scene_key(&self.cfg, false);
        let i = match self.thumbs.iter().position(|(k, l)| *k == key && l.key() == skey && l.size() == (w, h)) {
            Some(i) => i,
            None => {
                self.thumbs.retain(|(k, _)| *k != key);
                match Live::new(spec, &self.cfg, w, h, false) {
                    Ok(l) => {
                        self.thumbs.push((key.clone(), l));
                        self.thumbs.len() - 1
                    }
                    Err(_) => return (egui::TextureId::default(), None),
                }
            }
        };
        let l = &mut self.thumbs[i].1;
        l.set_tone(&self.cfg);
        l.set_paused(!animate);
        l.tick(ctx, &format!("thumb:{key}"))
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
                let col = if live { ACCENT } else if on { TEXT } else { TEXT2 };
                ui.painter().text(rect.left_center() + vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, &it.name, regular(13.5), col);
                if live {
                    ui.painter().circle_filled(rect.right_center() - vec2(12.0, 0.0), 3.5, ACCENT);
                }
                if resp.clicked() {
                    pick = Some(it.spec.clone());
                }
            }
            if self.library.is_empty() {
                ui.label(RichText::new("Drop a video or photo on the window to add one.").color(TEXT2).size(12.5));
            }
        });
        if let Some(s) = pick {
            self.selected = s;
        }
    }

    fn now_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let spec = self.selected.clone();
        let h = ui.available_height();
        let applied = self.applied();
        let is_applied = applied.as_ref() == Some(&spec);
        let dirty = !is_applied || self.cfg_differs();
        ui.horizontal_centered(|ui| {
            // left: what is selected
            let left = ui.available_width() / 3.0;
            ui.allocate_ui_with_layout(vec2(left, h), Layout::left_to_right(Align::Center), |ui| {
                let (tid, _) = self.thumb(&ctx, &spec, 224, 126, false);
                let (r, _) = ui.allocate_exact_size(vec2(100.0, 56.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(6), CARD);
                egui::Image::from_texture(egui::load::SizedTexture::new(tid, r.size())).corner_radius(6).paint_at(ui, r);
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
                        ui.painter().rect_filled(Rect::from_center_size(c + vec2(dx, 0.0), vec2(4.0, 14.0)), CornerRadius::same(1), Color32::BLACK);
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
                if ui.add(Pill::primary("Apply").enabled(dirty || self.running.is_none())).on_hover_text("Save settings and show this as your wallpaper").clicked() {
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
        let h = (w * 9.0 / 16.0).min(ui.ctx().content_rect().height() * share).max(180.0);
        let w = h * 16.0 / 9.0;
        let ppp = ctx.pixels_per_point();
        let (pw, ph) = ((w * ppp) as u32, (h * ppp) as u32);
        let want = scene_key(&self.cfg, true);
        let rebuild = match &self.preview {
            Some(p) => p.spec != self.selected || p.key() != want || p.size() != (pw, ph),
            None => true,
        };
        if rebuild {
            self.preview = Live::new(&self.selected, &self.cfg, pw, ph, true).ok();
        }
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
        ui.painter().rect_filled(rect, CornerRadius::same(RADIUS), Color32::BLACK);
        if let Some(p) = &mut self.preview {
            p.set_tone(&self.cfg);
            let (tid, next) = p.tick(&ctx, "preview");
            egui::Image::from_texture(egui::load::SizedTexture::new(tid, rect.size())).corner_radius(RADIUS).paint_at(ui, rect);
            if let Some(n) = next {
                ctx.request_repaint_after(Duration::from_secs_f32(n.max(0.004)));
            }
            if resp.on_hover_text("Click to replay the intro").clicked() {
                self.preview = None;
            }
        } else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Can't preview this", regular(14.0), TEXT2);
        }
    }

    fn cards(&mut self, ui: &mut Ui, items: Vec<(Spec, String, String)>, animate: bool) {
        let ctx = ui.ctx().clone();
        let applied = self.applied();
        let gap = 16.0;
        let n = ((ui.available_width() + gap) / (220.0 + gap)).floor().max(1.0) as usize;
        let cw = (ui.available_width() - gap * (n - 1) as f32) / n as f32;
        let th = (cw - 24.0) * 9.0 / 16.0;
        let ppp = ctx.pixels_per_point();
        let mut next_repaint: Option<f32> = None;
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
                        let (tid, nx) = self.thumb(&ctx, spec, (tr.width() * ppp) as u32, (tr.height() * ppp) as u32, animate);
                        ui.painter().rect_filled(tr, CornerRadius::same(6), Color32::BLACK);
                        egui::Image::from_texture(egui::load::SizedTexture::new(tid, tr.size())).corner_radius(6).paint_at(ui, tr);
                        if let Some(nx) = nx {
                            next_repaint = Some(next_repaint.map_or(nx, |a| a.min(nx)).max(1.0 / 15.0));
                        }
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
        if let Some(n) = next_repaint {
            ctx.request_repaint_after(Duration::from_secs_f32(n));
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
                ui.label(RichText::new("or drop a video or photo anywhere").size(12.5).color(TEXT2));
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
                ui.painter().rect_filled(Rect::from_min_size(r.min, vec2(r.width() * p.clamp(0.0, 1.0), 4.0)), CornerRadius::same(2), ACCENT);
            });
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        if self.library.is_empty() && self.jobs.is_empty() {
            theme::card_frame(CARD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    ui.label(RichText::new("Nothing here yet").font(semibold(18.0)).color(TEXT));
                    ui.label(RichText::new("Drop a video or photo on this window and it becomes a live ASCII wallpaper.").color(TEXT2));
                    ui.add_space(24.0);
                });
            });
        }
        let items = self.library.iter().map(|i| (i.spec.clone(), i.name.clone(), i.meta.clone())).collect();
        self.cards(ui, items, false);
    }

    fn looks_page(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Looks").font(semibold(20.0)).color(TEXT));
        ui.label(RichText::new("Generative wallpapers that need no file.").color(TEXT2));
        ui.add_space(6.0);
        let items = self.looks.iter().map(|i| (i.spec.clone(), i.name.clone(), i.meta.clone())).collect();
        self.cards(ui, items, true);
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
                if ui.add(egui::Slider::new(&mut w, 4.0..=16.0).step_by(1.0).custom_formatter(|v, _| format!("{v:.0} × {:.0} px", v * 2.0))).changed() {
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
                    (cfg.display.brightness, cfg.display.contrast, cfg.display.saturation, cfg.display.tint) = (d.brightness, d.contrast, d.saturation, d.tint);
                }
            });
        });
        section(ui, "Intro", &mut |ui| {
            row(ui, "Play an intro", "On every start", &mut |ui| {
                toggle(ui, &mut cfg.intro.enabled);
            });
            if cfg.intro.enabled {
                row(ui, "Animation", "", &mut |ui| {
                    let mut opts: Vec<(&str, &str)> = vec![("random", "Random")];
                    opts.extend(intro::KINDS.iter().map(|k| (*k, *k)));
                    let label = |k: &str| {
                        let mut c = k.chars();
                        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                    };
                    egui::ComboBox::from_id_salt("intro").width(220.0).selected_text(label(&cfg.intro.style)).show_ui(ui, |ui| {
                        for (k, _) in &opts {
                            ui.selectable_value(&mut cfg.intro.style, (*k).to_string(), label(k));
                        }
                    });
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
        ui.label(RichText::new("Changes show in the preview right away. Apply saves them and restarts the wallpaper.").size(12.5).color(TEXT2));
    }
}

/// A file chooser from the desktop, if one is installed.
fn pick_file() -> Option<PathBuf> {
    let tries: [(&str, &[&str]); 2] = [
        ("zenity", &["--file-selection", "--title=Add a video or photo", "--file-filter=Media | *.mp4 *.mkv *.webm *.mov *.gif *.png *.jpg *.jpeg *.webp *.bmp *.luna"]),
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
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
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
        egui::CentralPanel::default().frame(egui::Frame::new().fill(BG).inner_margin(Margin { left: 28, right: 28, top: 24, bottom: 0 })).show(ui, |ui| {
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
        if hovering {
            let r = ctx.content_rect();
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("lunascii-drop-overlay")));
            p.rect_filled(r, CornerRadius::ZERO, Color32::from_black_alpha(200));
            p.rect_stroke(r.shrink(16.0), CornerRadius::same(12), Stroke::new(2.0, ACCENT), StrokeKind::Inside);
            p.text(r.center(), egui::Align2::CENTER_CENTER, "Drop to add to your library", semibold(24.0), TEXT);
        }
    }
}

fn main() -> eframe::Result<()> {
    let mut page = Page::Library;
    let mut select = None;
    let mut files = Vec::new();
    let mut wayland = false;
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
            "-h" | "--help" => {
                println!("lunascii-app [--page library|looks|settings] [--select NAME] [--wayland] [FILE...]\n\nOpens the lunascii settings. Files given are converted into the library.\nOn Wayland desktops with XWayland the window opens through X11, where\ndrag and drop of files works; --wayland opens it natively instead.");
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
    // Winit can't take file drops on Wayland yet; XWayland can.
    let x11 = !wayland && std::env::var_os("DISPLAY").is_some() && std::env::var_os("LUNASCII_APP_WAYLAND").is_none();
    if x11 {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    eframe::run_native("lunascii", options, Box::new(move |cc| Ok(Box::new(App::new(cc, page, select, files)))))
}
