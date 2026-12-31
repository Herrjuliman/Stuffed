//! Colors, fonts and the few building blocks every screen is made of.

use crate::rules::Kind;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Galley, Margin, Pos2, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use std::sync::Arc;

const fn hex(c: u32) -> Color32 {
    Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub const BG: Color32 = hex(0x1C1B1B);
pub const CARD: Color32 = hex(0x262525);
pub const HOVER: Color32 = hex(0x302F2F);
pub const LINE: Color32 = hex(0x3A3838);
pub const INK: Color32 = hex(0xF3F2F2);
pub const SOFT: Color32 = hex(0xA9A6A6);
pub const BLUE: Color32 = hex(0x4CC2FF);
pub const GREEN: Color32 = hex(0x43D68B);
pub const AMBER: Color32 = hex(0xF7B13C);
pub const PINK: Color32 = hex(0xFF6B94);
/// Text on top of a bright color.
const ON_BRIGHT: Color32 = hex(0x141313);

pub fn color_of(k: Kind) -> Color32 {
    match k {
        Kind::Safe => GREEN,
        Kind::Careful => AMBER,
        Kind::Yours => BLUE,
        Kind::System | Kind::Unknown => SOFT,
    }
}

pub fn normal(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// Uses the fonts that come with Windows, so none have to be packed into Stuffed.
/// Returns false if there are none.
fn fonts(ctx: &egui::Context) -> bool {
    let mut f = egui::FontDefinitions::default();
    #[cfg(windows)]
    {
        let dir = crate::win::fonts_folder().unwrap_or_default();
        let mut add = |name: &str, files: &[&str]| {
            let bytes = files.iter().find_map(|f| std::fs::read(dir.join(f)).ok())?;
            let data = Arc::new(egui::FontData::from_owned(bytes));
            f.font_data.insert(name.into(), data);
            Some(name.to_owned())
        };
        let heavy = add("heavy", &["seguisb.ttf", "segoeuib.ttf", "arialbd.ttf"]);
        let normal = add("normal", &["segoeui.ttf", "arial.ttf", "tahoma.ttf"]);
        // Signs and emoji in file names.
        let signs = add("signs", &["seguisym.ttf"]);
        let list: Vec<String> = normal.into_iter().chain(signs).collect();
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            f.families.insert(family, list.clone());
        }
        let list = heavy.into_iter().chain(list).collect();
        f.families.insert(FontFamily::Name("bold".into()), list);
    }
    #[cfg(not(windows))]
    {
        let list = f.families[&FontFamily::Proportional].clone();
        f.families.insert(FontFamily::Name("bold".into()), list);
    }
    let any = !f.font_data.is_empty();
    ctx.set_fonts(f);
    any
}

/// Returns false if there are no fonts to write with.
pub fn style(ctx: &egui::Context) -> bool {
    let any = fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        // Otherwise a click on a word selects text instead of doing something.
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(12);
        v.extreme_bg_color = LINE;
        v.override_text_color = Some(INK);
        v.hyperlink_color = BLUE;
        v.selection.bg_fill = BLUE;
        v.selection.stroke = Stroke::new(1.0, ON_BRIGHT);
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(7);
            w.bg_stroke = Stroke::new(1.0, LINE);
        }
        v.widgets.inactive.weak_bg_fill = CARD;
        v.widgets.inactive.bg_fill = SOFT;
        v.widgets.inactive.fg_stroke = Stroke::new(1.5, INK);
        v.widgets.hovered.weak_bg_fill = HOVER;
        v.widgets.hovered.bg_fill = INK;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, BLUE);
        v.widgets.active.weak_bg_fill = LINE;
        use egui::TextStyle;
        s.text_styles = [
            (TextStyle::Small, normal(13.0)),
            (TextStyle::Body, normal(15.0)),
            (TextStyle::Button, normal(15.0)),
            (TextStyle::Heading, bold(18.0)),
            (TextStyle::Monospace, FontId::monospace(13.0)),
        ]
        .into();
        s.spacing.button_padding = vec2(14.0, 6.0);
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.menu_margin = Margin::symmetric(12, 8);
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 6.0;
    });
    any
}

pub fn card(ui: &mut Ui, margin: Margin, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(10)
        .inner_margin(margin)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

pub fn soft(text: impl Into<String>) -> RichText {
    RichText::new(text).color(SOFT)
}

pub fn filled(ui: &mut Ui, on: bool, text: impl Into<String>, color: Color32) -> bool {
    let (fill, ink) = if on { (color, ON_BRIGHT) } else { (LINE, SOFT) };
    ui.add_enabled(
        on,
        egui::Button::new(RichText::new(text).font(bold(15.0)).color(ink))
            .fill(fill)
            .stroke(Stroke::NONE)
            .min_size(vec2(96.0, 36.0)),
    )
    .clicked()
}

pub fn bar(ui: &mut Ui, part: f32, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    paint_bar(ui, rect, part, color);
}

pub fn paint_bar(ui: &Ui, rect: Rect, part: f32, color: Color32) {
    let r = CornerRadius::same((rect.height() / 2.0) as u8);
    ui.painter().rect_filled(rect, r, LINE);
    let mut full = rect;
    full.set_width((rect.width() * part.clamp(0.0, 1.0)).max(rect.height()));
    ui.painter().rect_filled(full, r, color);
}

/// How full a drive is.
pub fn gauge(ui: &mut Ui, used: f32) {
    let color = if used >= 0.9 {
        PINK
    } else if used >= 0.75 {
        AMBER
    } else {
        BLUE
    };
    bar(ui, used, 6.0, color);
}

/// A full-width row. All of it is one big button when `can_click`.
pub fn row(ui: &mut Ui, height: f32, can_click: bool) -> (Rect, Response) {
    let sense = if can_click {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), height), sense);
    if can_click && r.contains_pointer() {
        ui.painter().rect_filled(rect, 8.0, HOVER);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if r.has_focus() {
        let line = Stroke::new(1.5, BLUE);
        ui.painter()
            .rect_stroke(rect, 8.0, line, StrokeKind::Inside);
    }
    (rect, r)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tick {
    Off,
    Some,
    On,
    /// Can't be picked now.
    Locked(Color32),
}

pub fn tick(ui: &Ui, center: Pos2, state: Tick) {
    let p = ui.painter();
    let at = |x: f32, y: f32| center + vec2(x, y);
    let rect = Rect::from_center_size(center, vec2(22.0, 22.0));
    let pen = Stroke::new(2.5, ON_BRIGHT);
    match state {
        Tick::Off => {
            p.rect_stroke(rect, 6.0, Stroke::new(1.5, SOFT), StrokeKind::Inside);
        }
        Tick::Some => {
            p.rect_filled(rect, 6.0, BLUE);
            p.line_segment([at(-5.0, 0.0), at(5.0, 0.0)], pen);
        }
        Tick::On => {
            p.rect_filled(rect, 6.0, BLUE);
            p.line(vec![at(-5.5, 0.5), at(-1.5, 4.5), at(5.5, -4.0)], pen);
        }
        Tick::Locked(color) => {
            let hoop = Rect::from_center_size(at(0.0, -3.5), vec2(8.0, 10.0));
            p.rect_stroke(hoop, 4.0, Stroke::new(1.7, color), StrokeKind::Middle);
            let body = Rect::from_center_size(at(0.0, 3.0), vec2(14.0, 10.0));
            p.rect_filled(body, 2.5, color);
        }
    }
}

pub fn chevron(ui: &Ui, center: Pos2, down: bool, color: Color32) {
    let (a, b, c) = if down {
        (vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0))
    } else {
        (vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0))
    };
    let points = vec![center + a, center + b, center + c];
    ui.painter().line(points, Stroke::new(1.7, color));
}

pub fn icon(ui: &Ui, center: Pos2, folder: bool, color: Color32) {
    let p = ui.painter();
    let pen = Stroke::new(1.6, color);
    let at = |x: f32, y: f32| center + vec2(x, y);
    let shape = if folder {
        vec![
            at(-9.0, -7.0),
            at(-3.0, -7.0),
            at(-0.5, -4.0),
            at(9.0, -4.0),
            at(9.0, 7.0),
            at(-9.0, 7.0),
        ]
    } else {
        vec![
            at(-6.5, -8.5),
            at(2.0, -8.5),
            at(6.5, -4.0),
            at(6.5, 8.5),
            at(-6.5, 8.5),
        ]
    };
    p.add(egui::Shape::closed_line(shape, pen));
}

/// One line of text, cut off with "…" if there is no room.
pub fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    ui.painter().layout_job(job)
}

/// Text ending at `right`. Returns where it starts.
pub fn text_right(ui: &Ui, right: Pos2, text: &str, font: FontId, color: Color32) -> f32 {
    ui.painter()
        .text(right, Align2::RIGHT_CENTER, text, font, color)
        .left()
}

/// A small colored label ending at `right`. Returns where it starts.
pub fn chip(ui: &Ui, right: Pos2, kind: Kind) -> f32 {
    let color = color_of(kind);
    let text = ui
        .painter()
        .layout_no_wrap(kind.label().into(), bold(12.0), color);
    let size = text.size() + vec2(16.0, 6.0);
    let rect = Rect::from_min_size(pos2(right.x - size.x, right.y - size.y / 2.0), size);
    ui.painter()
        .rect_filled(rect, size.y / 2.0, color.gamma_multiply(0.14));
    ui.painter().galley(rect.min + vec2(8.0, 3.0), text, color);
    rect.left()
}

pub fn modal(ctx: &egui::Context, name: &str) -> egui::Modal {
    let frame = Frame::popup(&ctx.global_style()).inner_margin(24);
    egui::Modal::new(egui::Id::unique(name)).frame(frame)
}
