//! Look of the interface and small reusable controls.
use super::anim;
use crate::model::*;
use eframe::egui::{self, Color32, CornerRadius, FontData, FontFamily, FontId, Response, RichText, Sense, Stroke as Line, Ui, Vec2};
use std::sync::Arc;

pub const BLUE: Color32 = Color32::from_rgb(59, 91, 219);

/// Glyphs of the Windows icon font (Segoe Fluent Icons / MDL2 Assets).
#[cfg(not(portable))]
pub mod icon {
    pub const STAR: &str = "\u{E734}";
    pub const UNDO: &str = "\u{E7A7}";
    pub const REDO: &str = "\u{E7A6}";
    pub const SAVE: &str = "\u{E74E}";
    pub const DELETE: &str = "\u{E74D}";
    pub const BOLD: &str = "\u{E8DD}";
    pub const ITALIC: &str = "\u{E8DB}";
    pub const UNDERLINE: &str = "\u{E8DC}";
    pub const STRIKE: &str = "\u{EDE0}";
    pub const LEFT: &str = "\u{E8E4}";
    pub const CENTER: &str = "\u{E8E3}";
    pub const RIGHT: &str = "\u{E8E2}";
    pub const BULLETS: &str = "\u{E8FD}";
    pub const PICTURE: &str = "\u{E8B9}";
    pub const PLAY: &str = "\u{E768}";
    pub const TEXT: &str = "\u{E8D2}";
    pub const PEN: &str = "\u{E76D}";
    pub const TABLE: &str = "\u{E80A}";
    pub const CHART: &str = "\u{E9D2}";
    pub const SELECT: &str = "\u{E8B0}";
    pub const SHAPES: &str = "\u{E97C}";
    pub const LINE: &str = "\u{F7AF}";
    pub const LOCK: &str = "\u{E72E}";
    pub const UNLOCK: &str = "\u{E785}";
    pub const UP: &str = "\u{E70E}";
    pub const DOWN: &str = "\u{E70D}";
    pub const FIT: &str = "\u{E9A6}";
    pub const GRID: &str = "\u{E80A}";
    pub const CLOSE: &str = "\u{E711}";
    pub const NEXT: &str = "\u{E76C}";
    pub const PREV: &str = "\u{E76B}";
    pub const HIDDEN: &str = "\u{ED1A}";
}

/// The same glyphs in the Phosphor icon font, which is part of the program.
#[cfg(portable)]
pub mod icon {
    pub const UNDO: &str = "\u{E08A}";
    pub const REDO: &str = "\u{E08C}";
    pub const SAVE: &str = "\u{E248}";
    pub const DELETE: &str = "\u{E4A6}";
    pub const BOLD: &str = "\u{E5BE}";
    pub const ITALIC: &str = "\u{E5C0}";
    pub const UNDERLINE: &str = "\u{E5C4}";
    pub const STRIKE: &str = "\u{E5C2}";
    pub const LEFT: &str = "\u{E484}";
    pub const CENTER: &str = "\u{E480}";
    pub const RIGHT: &str = "\u{E486}";
    pub const BULLETS: &str = "\u{E2F2}";
    pub const PICTURE: &str = "\u{E2CA}";
    pub const PLAY: &str = "\u{E3D0}";
    pub const TEXT: &str = "\u{E48A}";
    pub const PEN: &str = "\u{E3B4}";
    pub const TABLE: &str = "\u{E476}";
    pub const CHART: &str = "\u{E150}";
    pub const SELECT: &str = "\u{E1DC}";
    pub const SHAPES: &str = "\u{EC5E}";
    pub const LINE: &str = "\u{E6D2}";
    pub const LOCK: &str = "\u{E2FA}";
    pub const UNLOCK: &str = "\u{E306}";
    pub const UP: &str = "\u{E13C}";
    pub const DOWN: &str = "\u{E136}";
    pub const FIT: &str = "\u{E1D0}";
    pub const GRID: &str = "\u{E464}";
    pub const CLOSE: &str = "\u{E4F6}";
    pub const NEXT: &str = "\u{E13A}";
    pub const PREV: &str = "\u{E138}";
    pub const HIDDEN: &str = "\u{E224}";
    pub const STAR: &str = "\u{E46A}";
}

/// Names of keys as this system shows them.
/// Whether this computer is a Mac, also when seen from a browser.
pub fn mac() -> bool {
    #[cfg(target_arch = "wasm32")]
    return crate::web::is_mac();
    #[cfg(not(target_arch = "wasm32"))]
    cfg!(target_os = "macos")
}
pub fn keys(s: &str) -> String {
    if mac() { s.replace("Ctrl", "⌘").replace("Shift", "⇧").replace("Alt", "⌥").replace("⌘+", "⌘").replace("⇧+", "⇧").replace("⌥+", "⌥") } else { s.into() }
}

pub fn icons() -> FontFamily {
    FontFamily::Name("icons".into())
}
pub fn glyph(s: &str) -> RichText {
    RichText::new(s).font(FontId::new(15.0, icons()))
}

pub fn setup(ctx: &egui::Context, dark: bool) {
    let mut fonts = egui::FontDefinitions::default();
    let mut family = fonts.families[&FontFamily::Proportional].clone();
    #[cfg(not(portable))]
    {
        let dir = std::env::var("WINDIR").unwrap_or("C:\\Windows".into()) + "\\Fonts\\";
        let read = |n: &str| std::fs::read(format!("{dir}{n}")).ok();
        if let Some(b) = read("segoeui.ttf") {
            fonts.font_data.insert("segoe".into(), Arc::new(FontData::from_owned(b)));
            fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "segoe".into());
        }
        if let Some(b) = read("SegoeIcons.ttf").or_else(|| read("segmdl2.ttf")) {
            fonts.font_data.insert("icons".into(), Arc::new(FontData::from_owned(b)));
            family.insert(0, "icons".into());
        }
    }
    #[cfg(portable)]
    {
        fonts.font_data.insert("icons".into(), Arc::new(FontData::from_static(include_bytes!("../../assets/Phosphor.ttf"))));
        family.insert(0, "icons".into());
    }
    fonts.families.insert(icons(), family);
    ctx.set_fonts(fonts);
    ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.all_styles_mut(|s| {
        for (_, f) in s.text_styles.iter_mut() {
            f.size = if f.size > 16.0 { 18.0 } else { 13.0 };
        }
        s.spacing.item_spacing = Vec2::new(6.0, 6.0);
        s.spacing.button_padding = Vec2::new(7.0, 4.0);
        s.spacing.interact_size.y = 24.0;
        let dark = s.visuals.dark_mode;
        let v = &mut s.visuals;
        v.selection.bg_fill = if dark { Color32::from_rgb(58, 82, 180) } else { Color32::from_rgb(208, 219, 255) };
        v.selection.stroke = Line::new(1.0, if dark { Color32::WHITE } else { Color32::from_rgb(30, 50, 150) });
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
            w.corner_radius = CornerRadius::same(5);
            w.expansion = 0.0;
        }
        if !dark {
            v.panel_fill = Color32::from_rgb(250, 251, 253);
            v.window_fill = Color32::WHITE;
            v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(52, 58, 72);
            v.widgets.inactive.fg_stroke.color = Color32::from_rgb(44, 50, 64);
            v.widgets.inactive.weak_bg_fill = Color32::from_rgb(236, 239, 245);
            v.widgets.inactive.bg_fill = Color32::from_rgb(226, 230, 239);
            v.widgets.hovered.weak_bg_fill = Color32::from_rgb(222, 228, 241);
            v.widgets.hovered.bg_stroke = Line::NONE;
            v.widgets.noninteractive.bg_stroke.color = Color32::from_rgb(222, 226, 234);
        }
    });
}

fn flat(g: &str, on: bool) -> egui::Button<'_> {
    egui::Button::new(glyph(g)).selected(on).frame(false).min_size(Vec2::new(29.0, 28.0))
}
/// Paints what is behind a flat button: it lights up under the pointer, gives way when pressed
/// and stays lit while it is on.
fn light(ui: &Ui, back: egui::layers::ShapeIdx, r: &Response, on: bool) {
    let ctx = ui.ctx();
    let part = |n: &str, v: bool| ctx.animate_bool_with_time(r.id.with(n), v, if anim::is_on(ctx) { anim::QUICK } else { 0.0 });
    let (hover, on, down) = (part("hover", r.hovered()), part("on", on), part("down", r.is_pointer_button_down_on()));
    let v = ui.visuals();
    let c = anim::mix(v.widgets.hovered.weak_bg_fill.gamma_multiply(hover), v.selection.bg_fill, on);
    ui.painter().set(back, egui::Shape::rect_filled(r.rect.shrink(1.5 * down), 5.0, c));
}

/// A flat icon button.
pub fn tool(ui: &mut Ui, g: &str, tip: &str, on: bool, enabled: bool) -> bool {
    let back = ui.painter().add(egui::Shape::Noop);
    let r = ui.add_enabled(enabled, flat(g, on)).on_hover_text(keys(tip)).on_disabled_hover_text(keys(tip));
    light(ui, back, &r, on);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    r.clicked()
}

/// An icon button that opens a menu.
pub fn tool_menu<R>(ui: &mut Ui, g: &str, tip: &str, on: bool, f: impl FnOnce(&mut Ui) -> R) {
    let back = ui.painter().add(egui::Shape::Noop);
    let (r, menu) = egui::containers::menu::MenuButton::from_button(flat(g, on)).ui(ui, f);
    light(ui, back, &r, on || menu.is_some());
    r.on_hover_text(tip).named(tip);
}

pub fn heading(ui: &mut Ui, t: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(t).strong());
}
/// Gives a control a name for screen readers.
pub trait Named {
    fn named(self, name: &str) -> Response;
}
impl Named for Response {
    fn named(self, name: &str) -> Response {
        self.ctx.accesskit_node_builder(self.id, |n| n.set_label(name));
        self
    }
}
fn caption() -> egui::Id {
    egui::Id::unique("row caption")
}
/// The caption of the row being laid out; names the controls in it.
fn row_name(ui: &Ui) -> String {
    ui.data(|d| d.get_temp(caption())).unwrap_or_default()
}
/// A caption on the left with controls after it.
pub fn row<R>(ui: &mut Ui, caption_text: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(78.0, 22.0), Sense::hover());
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, caption_text, FontId::proportional(13.0), ui.visuals().text_color());
        if !caption_text.is_empty() {
            ui.data_mut(|d| d.insert_temp(caption(), caption_text.to_string()));
        }
        f(ui)
    })
    .inner
}
pub fn number(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>, unit: &str) -> Response {
    ui.add(egui::DragValue::new(v).range(range).speed(0.5).max_decimals(1).suffix(unit.to_string())).named(&row_name(ui))
}
pub fn percent(ui: &mut Ui, v: &mut f32) -> Response {
    let mut p = *v * 100.0;
    let r = ui.add(egui::Slider::new(&mut p, 0.0..=100.0).max_decimals(0).suffix("%")).named(&row_name(ui));
    if r.changed() {
        *v = p / 100.0;
    }
    r
}
pub fn choice<T: PartialEq + Clone>(ui: &mut Ui, id: &str, v: &mut T, all: &[(T, &str)]) -> bool {
    let mut changed = false;
    let now = all.iter().find(|a| a.0 == *v).map_or("Mixed", |a| a.1);
    let r = egui::ComboBox::from_id_salt(id).selected_text(now).width(120.0).show_ui(ui, |ui| {
        for (x, name) in all {
            changed |= ui.selectable_value(v, x.clone(), *name).changed();
        }
    });
    r.response.named(id);
    changed
}

pub fn c32(c: Color, t: &Theme) -> Color32 {
    let [r, g, b, a] = c.resolve_u8(t);
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

fn swatch(ui: &mut Ui, c: Color32, on: bool, tip: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
    egui::color_picker::show_color_at(ui.painter(), c, r);
    let line = if on || resp.hovered() { Line::new(2.0, BLUE) } else { Line::new(1.0, Color32::from_gray(150)) };
    ui.painter().rect_stroke(r, 2.0, line, egui::StrokeKind::Inside);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, true, tip));
    resp.on_hover_text(tip).clicked()
}

const NAMES: [&str; 10] = ["Background", "Text", "Background 2", "Text 2", "Accent 1", "Accent 2", "Accent 3", "Accent 4", "Accent 5", "Accent 6"];

/// Colour button opening a palette of theme colours, standard colours and a free picker.
/// `None` stands for "no colour" and is offered when `none` is set.
pub fn color(ui: &mut Ui, id: &str, c: &mut Option<Color>, theme: &Theme, none: bool) -> bool {
    let before = *c;
    let (r, resp) = ui.allocate_exact_size(Vec2::new(44.0, 22.0), Sense::click());
    let rounded = r.shrink(1.0);
    match c {
        Some(c) => egui::color_picker::show_color_at(ui.painter(), c32(*c, theme), rounded),
        None => {
            ui.painter().line_segment([rounded.left_bottom(), rounded.right_top()], Line::new(1.5, Color32::from_rgb(220, 50, 50)));
        }
    }
    let edge = if resp.hovered() { BLUE } else { Color32::from_gray(150) };
    ui.painter().rect_stroke(r, 3.0, Line::new(1.0, edge), egui::StrokeKind::Inside);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ColorWell, true, id));
    egui::Popup::menu(&resp).id(ui.make_persistent_id(id)).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(250.0);
        ui.spacing_mut().item_spacing = Vec2::splat(4.0);
        let alpha = c.map_or(1.0, |c| c.alpha);
        ui.label("Theme colours");
        for shade in [0.0, 0.8, 0.6, 0.4, -0.25, -0.5] {
            ui.horizontal(|ui| {
                for (i, name) in NAMES.iter().enumerate() {
                    let k = Color::theme(i as u8).shade(shade).alpha(alpha);
                    let tip = match shade {
                        0.0 => name.to_string(),
                        s if s > 0.0 => format!("{name}, {:.0}% lighter", s * 100.0),
                        s => format!("{name}, {:.0}% darker", -s * 100.0),
                    };
                    if swatch(ui, c32(k, theme), *c == Some(k), &tip) {
                        *c = Some(k);
                    }
                }
            });
        }
        ui.label("Standard colours");
        ui.horizontal(|ui| {
            for v in [0xC00000u32, 0xFF0000, 0xFFC000, 0xFFFF00, 0x92D050, 0x00B050, 0x00B0F0, 0x0070C0, 0x002060, 0x7030A0] {
                let k = Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8).alpha(alpha);
                if swatch(ui, c32(k, theme), *c == Some(k), &format!("#{v:06X}")) {
                    *c = Some(k);
                }
            }
        });
        ui.separator();
        let mut k = c.unwrap_or(Color::rgb(0, 0, 0));
        let [r, g, b, _] = k.resolve_u8(theme);
        let mut custom = Color32::from_rgb(r, g, b);
        if egui::color_picker::color_picker_color32(ui, &mut custom, egui::color_picker::Alpha::Opaque) {
            *c = Some(Color::rgb(custom.r(), custom.g(), custom.b()).alpha(k.alpha));
        }
        ui.horizontal(|ui| {
            ui.label("Opacity");
            if percent(ui, &mut k.alpha).named("Opacity").changed() {
                let mut n = c.unwrap_or(k);
                n.alpha = k.alpha;
                *c = Some(n);
            }
        });
        if none && ui.button("No colour").clicked() {
            *c = None;
            ui.close();
        }
    });
    *c != before
}
/// Like `color`, for colours that can't be absent.
pub fn color_req(ui: &mut Ui, id: &str, c: &mut Color, theme: &Theme) -> bool {
    let mut o = Some(*c);
    let changed = color(ui, id, &mut o, theme, false);
    *c = o.unwrap_or(*c);
    changed
}
