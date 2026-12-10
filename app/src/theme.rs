//! The look of the app: Spotify-style dark surfaces with lunascii's
//! moonlight accent, Inter for the interface and JetBrains Mono for the
//! wordmark only.

use eframe::egui::{
    self, vec2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Response, Sense, Stroke, StrokeKind, Ui,
    Vec2, Widget,
};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x00, 0x00, 0x00);
pub const CARD: Color32 = Color32::from_rgb(0x18, 0x18, 0x18);
pub const HOVER: Color32 = Color32::from_rgb(0x28, 0x28, 0x28);
pub const TEXT: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const TEXT2: Color32 = Color32::from_rgb(0xB3, 0xB3, 0xB3);
pub const ACCENT: Color32 = Color32::from_rgb(0xA8, 0xB8, 0xFF);
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x1A);
pub const RADIUS: u8 = 8;

static INTER: &[u8] = include_bytes!("../assets/Inter-Regular.ttf");
static INTER_SEMI: &[u8] = include_bytes!("../assets/Inter-SemiBold.ttf");
static MONO: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf");

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn wordmark(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("wordmark".into()))
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    fonts.font_data.insert("inter".into(), Arc::new(FontData::from_static(INTER)));
    fonts.font_data.insert("inter-semi".into(), Arc::new(FontData::from_static(INTER_SEMI)));
    fonts.font_data.insert("mono".into(), Arc::new(FontData::from_static(MONO)));
    fonts.families.insert(FontFamily::Proportional, vec!["inter".into(), "mono".into()]);
    fonts.families.insert(FontFamily::Monospace, vec!["mono".into(), "inter".into()]);
    fonts.families.insert(FontFamily::Name("semibold".into()), vec!["inter-semi".into(), "inter".into(), "mono".into()]);
    fonts.families.insert(FontFamily::Name("wordmark".into()), vec!["mono".into()]);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(12.0, 10.0);
        s.spacing.button_padding = vec2(16.0, 8.0);
        s.spacing.slider_width = 260.0;
        s.spacing.interact_size.y = 28.0;
        s.text_styles.insert(egui::TextStyle::Body, regular(14.0));
        s.text_styles.insert(egui::TextStyle::Button, semibold(14.0));
        s.text_styles.insert(egui::TextStyle::Small, regular(12.0));
        s.text_styles.insert(egui::TextStyle::Heading, semibold(28.0));
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.extreme_bg_color = Color32::from_rgb(0x0A, 0x0A, 0x0A);
        v.faint_bg_color = CARD;
        v.override_text_color = None;
        v.hyperlink_color = ACCENT;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, ON_ACCENT);
        v.slider_trailing_fill = true;
        v.window_corner_radius = CornerRadius::same(RADIUS);
        v.menu_corner_radius = CornerRadius::same(RADIUS);
        v.window_stroke = Stroke::new(1.0, HOVER);
        for (w, fill) in [
            (&mut v.widgets.noninteractive, CARD),
            (&mut v.widgets.inactive, HOVER),
            (&mut v.widgets.hovered, Color32::from_rgb(0x33, 0x33, 0x33)),
            (&mut v.widgets.active, Color32::from_rgb(0x3E, 0x3E, 0x3E)),
            (&mut v.widgets.open, HOVER),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.corner_radius = CornerRadius::same(RADIUS);
            w.bg_stroke = Stroke::NONE;
        }
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT2);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.active.fg_stroke = Stroke::new(1.0, TEXT);
        v.widgets.hovered.bg_stroke = Stroke::NONE;
    });
}

/// A pill button: accent-filled when `primary`, otherwise outlined.
pub struct Pill<'a> {
    text: &'a str,
    primary: bool,
    enabled: bool,
}

impl<'a> Pill<'a> {
    pub fn primary(text: &'a str) -> Self {
        Pill { text, primary: true, enabled: true }
    }
    pub fn secondary(text: &'a str) -> Self {
        Pill { text, primary: false, enabled: true }
    }
    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }
}

impl Widget for Pill<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let font = semibold(14.0);
        let galley = ui.painter().layout_no_wrap(self.text.to_owned(), font, TEXT);
        let size = vec2(galley.size().x + 40.0, 36.0);
        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(size, sense);
        let hovered = resp.hovered() && self.enabled;
        let r = CornerRadius::same(18);
        let (fill, fg, stroke) = match (self.primary, self.enabled) {
            (true, true) => (if hovered { Color32::from_rgb(0xC0, 0xCC, 0xFF) } else { ACCENT }, ON_ACCENT, Stroke::NONE),
            (true, false) => (HOVER, TEXT2, Stroke::NONE),
            (false, _) => {
                (Color32::TRANSPARENT, if self.enabled { TEXT } else { TEXT2 }, Stroke::new(1.0, if hovered { TEXT } else { TEXT2 }))
            }
        };
        let rect = if hovered && self.primary { rect.expand(1.0) } else { rect };
        ui.painter().rect(rect, r, fill, stroke, StrokeKind::Inside);
        let galley = ui.painter().layout_no_wrap(self.text.to_owned(), semibold(14.0), fg);
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
        if self.enabled {
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            resp
        }
    }
}

/// A row of pills where exactly one is chosen.
pub fn segmented(ui: &mut Ui, value: &mut String, options: &[(&str, &str)]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (key, label) in options {
            let on = value.eq_ignore_ascii_case(key);
            let galley = ui.painter().layout_no_wrap((*label).to_owned(), semibold(13.0), TEXT);
            let (rect, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 32.0), Sense::click());
            let fill = if on {
                TEXT
            } else if resp.hovered() {
                Color32::from_rgb(0x33, 0x33, 0x33)
            } else {
                HOVER
            };
            ui.painter().rect_filled(rect, CornerRadius::same(16), fill);
            let fg = if on { Color32::BLACK } else { TEXT };
            let galley = ui.painter().layout_no_wrap((*label).to_owned(), semibold(13.0), fg);
            ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                *value = (*key).to_owned();
                changed = true;
            }
        }
    });
    changed
}

/// An on/off switch.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> Response {
    let size = vec2(40.0, 22.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let fill = egui::lerp(egui::Rgba::from(HOVER)..=egui::Rgba::from(ACCENT), t);
    ui.painter().rect_filled(rect, CornerRadius::same(11), Color32::from(fill));
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    ui.painter().circle_filled(egui::pos2(x, rect.center().y), 8.0, if *on { ON_ACCENT } else { TEXT });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The panel frame for a card (rounded, padded).
pub fn card_frame(fill: Color32) -> egui::Frame {
    egui::Frame::new().fill(fill).corner_radius(CornerRadius::same(RADIUS)).inner_margin(Margin::same(16))
}

/// The wordmark: a crescent moon and "lunascii" in JetBrains Mono.
pub fn wordmark_ui(ui: &mut Ui) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
        let c = rect.center();
        ui.painter().circle_filled(c, 11.0, ACCENT);
        ui.painter().circle_filled(c + vec2(5.0, -4.0), 9.5, SIDEBAR);
        ui.label(egui::RichText::new("lunascii").font(wordmark(24.0)).color(TEXT));
    });
}
