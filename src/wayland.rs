//! The wallpaper runtime: one wlr-layer-shell surface on the background layer
//! per output, software-rendered into a wl_shm double buffer.
//!
//! Pacing: a timer wakes at the content's frame rate. A surface is only drawn
//! when its previous frame callback has fired, so a wallpaper the compositor
//! isn't showing costs nothing; only cells that changed since the buffer was
//! last drawn are repainted and damaged.

use crate::config::Config;
use crate::grid::Cell;
use crate::layout;
use crate::render::{Painter, Rect};
use crate::scene::{Scene, Spec};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    dispatch2::Dispatch2,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            timer::{TimeoutAction, Timer},
            EventLoop,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_output, wl_shm, wl_surface},
            Connection, QueueHandle,
        },
        protocols::wp::{
            fractional_scale::v1::client::{wp_fractional_scale_manager_v1 as fsm, wp_fractional_scale_v1 as fs},
            viewporter::client::{wp_viewport, wp_viewporter},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        WaylandSurface,
    },
    shm::{
        slot::{Buffer, SlotPool},
        Shm, ShmHandler,
    },
};
use std::time::{Duration, Instant};

struct Buf {
    buffer: Buffer,
    drawn: Vec<Cell>,
}

struct Surf {
    output: wl_output::WlOutput,
    layer: LayerSurface,
    viewport: Option<wp_viewport::WpViewport>,
    _fractional: Option<fs::WpFractionalScaleV1>,
    logical: (u32, u32),
    int_scale: i32,
    /// Preferred fractional scale in 120ths, when the compositor sends one.
    frac: Option<u32>,
    phys: (u32, u32),
    /// Bytes per pixel of the buffers: 4 (XRGB8888) or 2 (RGB565).
    bpp: u32,
    pool: Option<SlotPool>,
    bufs: Vec<Buf>,
    painter: Option<Painter>,
    scene: Option<Scene>,
    t0: Instant,
    frame_pending: bool,
    dirty: bool,
    /// The scene is static and its last frame is on screen: no more ticks.
    settled: bool,
}

pub struct App {
    registry: RegistryState,
    outputs: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    viewporter: Option<wp_viewporter::WpViewporter>,
    frac_mgr: Option<fsm::WpFractionalScaleManagerV1>,
    surfs: Vec<Surf>,
    spec: Spec,
    cfg: Config,
    damage: Vec<Rect>,
    error: Option<String>,
    /// The timer is in its long sleep (every surface settled).
    sleeping: bool,
    stats: Option<Stats>,
}

/// Counters printed every 5 s when LUNASCII_STATS is set.
struct Stats {
    since: Instant,
    frames: u64,
    cells: u64,
    skipped: u64,
}

/// User data for the protocol objects lunascii binds itself.
pub struct Plain;
pub struct FracData(wl_surface::WlSurface);

impl Dispatch2<wp_viewporter::WpViewporter, App> for Plain {
    fn event(&self, _: &mut App, _: &wp_viewporter::WpViewporter, _: wp_viewporter::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<wp_viewport::WpViewport, App> for Plain {
    fn event(&self, _: &mut App, _: &wp_viewport::WpViewport, _: wp_viewport::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<fsm::WpFractionalScaleManagerV1, App> for Plain {
    fn event(&self, _: &mut App, _: &fsm::WpFractionalScaleManagerV1, _: fsm::Event, _: &Connection, _: &QueueHandle<App>) {}
}
impl Dispatch2<fs::WpFractionalScaleV1, App> for FracData {
    fn event(&self, app: &mut App, _: &fs::WpFractionalScaleV1, ev: fs::Event, _: &Connection, qh: &QueueHandle<App>) {
        if let fs::Event::PreferredScale { scale } = ev {
            if let Some(i) = app.find(&self.0) {
                if app.surfs[i].frac != Some(scale) {
                    app.surfs[i].frac = Some(scale);
                    app.setup(i, qh);
                }
            }
        }
    }
}

pub fn run(spec: Spec, cfg: Config) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("can't connect to a Wayland compositor: {e}"))?;
    let (globals, queue) = registry_queue_init::<App>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|_| "wl_compositor is missing")?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|_| "the compositor has no wlr-layer-shell (needed for wallpapers)")?;
    let shm = Shm::bind(&globals, &qh).map_err(|_| "wl_shm is missing")?;
    let viewporter = globals.bind::<wp_viewporter::WpViewporter, _, _>(&qh, 1..=1, Plain).ok();
    let frac_mgr = globals.bind::<fsm::WpFractionalScaleManagerV1, _, _>(&qh, 1..=1, Plain).ok();
    let mut app = App {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        viewporter: viewporter.filter(|_| frac_mgr.is_some()),
        frac_mgr,
        surfs: Vec::new(),
        spec,
        cfg,
        damage: Vec::new(),
        error: None,
        sleeping: false,
        stats: std::env::var_os("LUNASCII_STATS").map(|_| Stats { since: Instant::now(), frames: 0, cells: 0, skipped: 0 }),
    };
    let mut ev: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    WaylandSource::new(conn.clone(), queue).insert(ev.handle()).map_err(|e| e.to_string())?;
    let start_timer = |ev: &EventLoop<App>| {
        let tqh = qh.clone();
        ev.handle()
            .insert_source(Timer::immediate(), move |_, _, app: &mut App| {
                let next = app.tick(&tqh);
                app.sleeping = next.as_secs() >= 60;
                TimeoutAction::ToDuration(next)
            })
            .map_err(|e| e.to_string())
    };
    let mut timer = start_timer(&ev)?;
    loop {
        ev.dispatch(None, &mut app).map_err(|e| e.to_string())?;
        if let Some(e) = app.error.take() {
            return Err(e);
        }
        // A surface came back to life (new output, rescale) while the timer
        // was in its long sleep: restart it now.
        if app.sleeping && app.surfs.iter().any(|s| !s.settled) {
            ev.handle().remove(timer);
            timer = start_timer(&ev)?;
            app.sleeping = false;
        }
    }
}

impl App {
    fn find(&self, s: &wl_surface::WlSurface) -> Option<usize> {
        self.surfs.iter().position(|x| x.layer.wl_surface() == s)
    }

    fn add_output(&mut self, qh: &QueueHandle<App>, output: wl_output::WlOutput) {
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(qh, surface, Layer::Background, Some("lunascii"), Some(&output));
        layer.set_anchor(Anchor::all());
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(empty) = Region::new(&self.compositor) {
            layer.wl_surface().set_input_region(Some(empty.wl_region()));
        }
        let ws = layer.wl_surface().clone();
        let fractional = self.frac_mgr.as_ref().map(|m| m.get_fractional_scale(&ws, qh, FracData(ws.clone())));
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&ws, qh, Plain));
        let int_scale = self.outputs.info(&output).map_or(1, |i| i.scale_factor.max(1));
        layer.commit();
        self.surfs.push(Surf {
            output,
            layer,
            viewport,
            _fractional: fractional,
            logical: (0, 0),
            int_scale,
            frac: None,
            phys: (0, 0),
            bpp: 4,
            pool: None,
            bufs: Vec::new(),
            painter: None,
            scene: None,
            t0: Instant::now(),
            frame_pending: false,
            settled: false,
            dirty: true,
        });
    }

    /// (Re)creates buffers, painter and scene after a size or scale change.
    fn setup(&mut self, i: usize, qh: &QueueHandle<App>) {
        let s = &mut self.surfs[i];
        let (lw, lh) = s.logical;
        let frac = s.frac.filter(|_| s.viewport.is_some());
        // No size yet (or a degenerate one): wait for the next configure.
        let Some(((pw, ph), scale)) = layout::buffer((lw, lh), frac, s.int_scale) else { return };
        match (frac, &s.viewport) {
            (Some(_), Some(vp)) => {
                vp.set_destination(lw as i32, lh as i32);
                s.layer.wl_surface().set_buffer_scale(1);
            }
            _ => s.layer.wl_surface().set_buffer_scale(s.int_scale.max(1)),
        }
        // Big outputs get RGB565 buffers when allowed: half the memory, and
        // glyph colours only carry 5 bits a channel anyway.
        let rgb565_ok = self.shm.formats().contains(&wl_shm::Format::Rgb565);
        let bpp = match self.cfg.display.pixel_format.as_str() {
            "rgb565" if rgb565_ok => 2,
            "xrgb8888" => 4,
            _ if rgb565_ok && pw as u64 * ph as u64 * 8 > 24 << 20 => 2,
            _ => 4,
        };
        if (pw, ph) != s.phys || bpp != s.bpp || s.pool.is_none() {
            s.phys = (pw, ph);
            s.bpp = bpp;
            let stride = (pw * bpp) as i32;
            let format = if bpp == 2 { wl_shm::Format::Rgb565 } else { wl_shm::Format::Xrgb8888 };
            let size = stride as usize * ph as usize;
            let mut pool = match SlotPool::new(size * 2, &self.shm) {
                Ok(p) => p,
                Err(e) => {
                    self.error = Some(format!("can't allocate a {pw}x{ph} buffer: {e}"));
                    return;
                }
            };
            s.bufs.clear();
            for _ in 0..2 {
                match pool.create_buffer(pw as i32, ph as i32, stride, format) {
                    Ok((buffer, _)) => s.bufs.push(Buf { buffer, drawn: Vec::new() }),
                    Err(e) => {
                        self.error = Some(format!("can't create a buffer: {e}"));
                        return;
                    }
                }
            }
            s.pool = Some(pool);
        }
        // Looks fill the screen at the configured cell size; clips bring their own grid.
        let d = &self.cfg.display;
        let (cols, rows) = layout::grid((pw, ph), scale, (d.cell_width, d.cell_height));
        let keep = match (&s.scene, &self.spec) {
            (Some(sc), Spec::Look(_)) => sc.cols() == cols && sc.rows() == rows,
            (Some(_), Spec::Clip(_)) => true,
            _ => false,
        };
        if !keep {
            match Scene::new(&self.spec, cols, rows, &self.cfg) {
                Ok(sc) => {
                    s.scene = Some(sc);
                    s.t0 = Instant::now();
                }
                Err(e) => {
                    self.error = Some(format!("can't load {}: {e}", self.spec.to_config_string()));
                    return;
                }
            }
        }
        let sc = s.scene.as_ref().unwrap();
        if self.stats.is_some() {
            eprintln!(
                "lunascii: output {lw}x{lh} at scale {scale}, buffers {pw}x{ph} {}, grid {}x{}",
                if s.bpp == 2 { "RGB565" } else { "XRGB8888" },
                sc.cols(),
                sc.rows()
            );
        }
        let mut painter = Painter::new(pw, ph, sc.cols(), sc.rows(), self.cfg.background());
        painter.tone = self.cfg.tone();
        s.painter = Some(painter);
        for b in &mut s.bufs {
            b.drawn = vec![Cell::INVALID; sc.cols() * sc.rows()];
        }
        s.dirty = true;
        s.settled = false;
        if !s.frame_pending {
            self.update_and_draw(i, qh);
        }
    }

    fn update_and_draw(&mut self, i: usize, qh: &QueueHandle<App>) {
        let s = &mut self.surfs[i];
        let (Some(scene), Some(painter), Some(pool)) = (&mut s.scene, &mut s.painter, &mut s.pool) else { return };
        if let Err(e) = scene.update(s.t0.elapsed().as_secs_f32()) {
            self.error = Some(format!("playback failed: {e}"));
            return;
        }
        let Some(b) = s.bufs.iter_mut().find(|b| b.buffer.canvas(pool).is_some()) else {
            if let Some(st) = &mut self.stats {
                st.skipped += 1;
            }
            s.dirty = true;
            return; // both buffers are still with the compositor; try next tick
        };
        let bytes = b.buffer.canvas(pool).unwrap();
        self.damage.clear();
        // SAFETY: the shm mapping is page aligned and the buffer a whole number of pixels.
        let n = if s.bpp == 2 {
            let (pre, canvas, _) = unsafe { bytes.align_to_mut::<u16>() };
            debug_assert!(pre.is_empty());
            painter.paint(canvas, s.phys.0 as usize, scene.grid(), &mut b.drawn, &mut self.damage)
        } else {
            let (pre, canvas, _) = unsafe { bytes.align_to_mut::<u32>() };
            debug_assert!(pre.is_empty());
            painter.paint(canvas, s.phys.0 as usize, scene.grid(), &mut b.drawn, &mut self.damage)
        };
        s.dirty = false;
        if n == 0 {
            return;
        }
        let surface = s.layer.wl_surface();
        if self.damage.len() > 64 {
            let (x0, y0) = self.damage.iter().fold((i32::MAX, i32::MAX), |a, r| (a.0.min(r[0]), a.1.min(r[1])));
            let (x1, y1) = self.damage.iter().fold((0, 0), |a, r| (a.0.max(r[0] + r[2]), a.1.max(r[1] + r[3])));
            surface.damage_buffer(x0, y0, x1 - x0, y1 - y0);
        } else {
            for r in &self.damage {
                surface.damage_buffer(r[0], r[1], r[2], r[3]);
            }
        }
        surface.frame(qh, FrameCallbackData(surface.clone()));
        if b.buffer.attach_to(surface).is_err() {
            return;
        }
        surface.commit();
        s.frame_pending = true;
        if let Some(st) = &mut self.stats {
            st.frames += 1;
            st.cells += n as u64;
        }
    }

    /// Timer tick: draw what can be drawn now and say when to wake next.
    fn tick(&mut self, qh: &QueueHandle<App>) -> Duration {
        let mut next = 1.0f32;
        for i in 0..self.surfs.len() {
            let s = &mut self.surfs[i];
            let Some(scene) = &s.scene else { continue };
            let t = s.t0.elapsed().as_secs_f32();
            if scene.is_static(t) && !s.dirty && s.settled {
                continue; // nothing left to draw: sleep
            }
            next = next.min(scene.interval(t));
            if scene.is_static(t) {
                s.settled = true; // this tick draws the last change
            }
            if s.frame_pending {
                s.dirty = true; // drawn when the frame callback arrives
            } else {
                self.update_and_draw(i, qh);
            }
        }
        if let Some(st) = &mut self.stats {
            let dt = st.since.elapsed().as_secs_f32();
            if dt >= 5.0 {
                eprintln!(
                    "lunascii: {:.1} frames/s, {:.0} cells/frame, {} busy-buffer skips",
                    st.frames as f32 / dt,
                    st.cells as f32 / st.frames.max(1) as f32,
                    st.skipped
                );
                *st = Stats { since: Instant::now(), frames: 0, cells: 0, skipped: 0 };
            }
        }
        // Settled surfaces need no ticks; wake rarely just to notice new outputs' scenes.
        Duration::from_secs_f32(if next >= 1.0 && self.surfs.iter().all(|s| s.settled) { 3600.0 } else { next.clamp(0.005, 1.0) })
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, qh: &QueueHandle<Self>, surface: &wl_surface::WlSurface, f: i32) {
        if let Some(i) = self.find(surface) {
            if self.surfs[i].int_scale != f {
                self.surfs[i].int_scale = f;
                if self.surfs[i].frac.is_none() {
                    self.setup(i, qh);
                }
            }
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, surface: &wl_surface::WlSurface, _: u32) {
        if let Some(i) = self.find(surface) {
            self.surfs[i].frame_pending = false;
            if self.surfs[i].dirty {
                self.update_and_draw(i, qh);
            }
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_output(qh, output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.surfs.retain(|s| s.output != output);
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.surfs.retain(|s| &s.layer != layer);
    }
    fn configure(&mut self, _: &Connection, qh: &QueueHandle<Self>, layer: &LayerSurface, cfg: LayerSurfaceConfigure, _: u32) {
        let Some(i) = self.surfs.iter().position(|s| &s.layer == layer) else { return };
        // A 0 in a configure means "client decides". We anchor to every edge,
        // so take the output's logical size then; if that isn't known yet,
        // keep waiting rather than setting up a 1x1 (or 0x0) surface.
        let mut size = cfg.new_size;
        if size.0 == 0 || size.1 == 0 {
            match self.outputs.info(&self.surfs[i].output).and_then(|o| o.logical_size) {
                Some((w, h)) if w > 0 && h > 0 => size = (w as u32, h as u32),
                _ => return,
            }
        }
        if size != self.surfs[i].logical || self.surfs[i].pool.is_none() {
            self.surfs[i].logical = size;
            self.setup(i, qh);
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

delegate_registry!(App);
smithay_client_toolkit::delegate_dispatch2!(App);
