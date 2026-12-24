//! The panel on the right: properties of the selection, the slide, and motion.
use super::widgets::{self, Named, choice, color, color_req, heading, icon, number, percent, row, tool};
use super::{App, Cmd, Tab, Tool, anim};
use crate::geom;
use crate::layouts::{self, LAYOUTS};
use crate::model::*;
use eframe::egui::{self, RichText, Sense, Ui, Vec2, vec2};
use std::sync::Arc;

pub const CHARTS: &[(ChartKind, &str)] = &[
    (ChartKind::Column, "Column"),
    (ChartKind::Bar, "Bar"),
    (ChartKind::Line, "Line"),
    (ChartKind::Area, "Area"),
    (ChartKind::Pie, "Pie"),
    (ChartKind::Doughnut, "Doughnut"),
];
const DASHES: &[(Dash, &str)] = &[(Dash::Solid, "Solid"), (Dash::Dash, "Dashed"), (Dash::Dot, "Dotted"), (Dash::DashDot, "Dash dot"), (Dash::LongDash, "Long dash")];
const HEADS: &[(Head, &str)] = &[(Head::None, "None"), (Head::Triangle, "Triangle"), (Head::Open, "Arrow"), (Head::Circle, "Circle"), (Head::Diamond, "Diamond")];
const DIRS: &[(Dir, &str)] = &[(Dir::Left, "Left"), (Dir::Right, "Right"), (Dir::Up, "Top"), (Dir::Down, "Bottom")];
pub const EFFECTS: &[(Effect, &str)] = &[
    (Effect::Appear, "Appear"),
    (Effect::Fade, "Fade"),
    (Effect::Fly, "Fly"),
    (Effect::Wipe, "Wipe"),
    (Effect::Zoom, "Zoom"),
    (Effect::Rise, "Rise"),
    (Effect::Bounce, "Bounce"),
    (Effect::Turn, "Grow and turn"),
    (Effect::Stretch, "Stretch"),
    (Effect::Split, "Split"),
    (Effect::Pulse, "Pulse"),
    (Effect::Spin, "Spin"),
    (Effect::Grow, "Grow or shrink"),
    (Effect::Shake, "Shake"),
    (Effect::Blink, "Blink"),
    (Effect::Dim, "Dim"),
    (Effect::Move, "Move along a line"),
    (Effect::Circle, "Move in a circle"),
];
/// Effects of the same kind, which can replace each other.
fn effects(class: Class) -> Vec<(Effect, &'static str)> {
    EFFECTS.iter().filter(|e| e.0.class() == class).copied().collect()
}
const TRANSITIONS: &[(TransKind, &str)] = &[
    (TransKind::None, "None"),
    (TransKind::Fade, "Fade"),
    (TransKind::Morph, "Morph"),
    (TransKind::Push, "Push"),
    (TransKind::Wipe, "Wipe"),
    (TransKind::Cover, "Cover"),
    (TransKind::Uncover, "Uncover"),
    (TransKind::Split, "Split"),
    (TransKind::Zoom, "Zoom"),
    (TransKind::Circle, "Circle"),
    (TransKind::Clock, "Clock"),
    (TransKind::Blinds, "Blinds"),
    (TransKind::Checker, "Checkerboard"),
    (TransKind::Dissolve, "Dissolve"),
    (TransKind::Flip, "Flip"),
];

impl App {
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            // The mark behind the open tab slides along instead of the tabs lighting up.
            let (back, left) = (ui.painter().add(egui::Shape::Noop), ui.min_rect().left());
            let fill = std::mem::replace(&mut ui.visuals_mut().selection.bg_fill, egui::Color32::TRANSPARENT);
            for (t, n) in [(Tab::Format, "Format"), (Tab::Slide, "Slide"), (Tab::Motion, "Motion")] {
                let r = ui.selectable_value(&mut self.tab, t, n);
                if self.tab == t {
                    let to = vec2(r.rect.left() - left, r.rect.right() - left);
                    let x = self.tab_mark.get_or_insert(anim::Glide::at(to)).go(ui.ctx(), to);
                    let mark = egui::Rect::from_x_y_ranges(left + x.x..=left + x.y, r.rect.y_range());
                    ui.painter().set(back, egui::Shape::rect_filled(mark, 5.0, fill));
                }
            }
        });
        let seen = anim::changed(ui.ctx(), egui::Id::unique("open tab"), self.tab as u8, anim::CALM);
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            // Leave room for the scroll bar.
            ui.set_max_width(ui.available_width() - 8.0);
            ui.multiply_opacity(0.2 + 0.8 * seen);
            match self.tab {
                Tab::Format => self.format_tab(ui),
                Tab::Slide => self.slide_tab(ui),
                Tab::Motion => self.motion_tab(ui),
            }
            ui.add_space(20.0);
        });
    }

    // ---------- format ----------

    fn format_tab(&mut self, ui: &mut Ui) {
        if self.tool == Tool::Pen {
            heading(ui, "Pen");
            let theme = self.doc.theme.clone();
            row(ui, "Colour", |ui| color(ui, "pen colour", &mut self.pen.color, &theme, false));
            row(ui, "Width", |ui| number(ui, &mut self.pen.width, 0.5..=40.0, " pt"));
            ui.weak("Draw on the slide. Press Esc when you are done.");
            return;
        }
        if self.sel.is_empty() {
            ui.add_space(8.0);
            ui.weak("Select something on the slide to change how it looks.");
            self.layers(ui);
            return;
        }
        if self.current_text().is_some() && !self.selected().all(|e| e.is_line()) {
            self.text_section(ui);
        }
        let first = self.selected().next().unwrap().clone();
        let mut e = first.clone();
        match &mut e.kind {
            Kind::Shape(s) => self.shape_section(ui, s, first.is_line()),
            Kind::Picture(p) => self.picture_section(ui, p, &first),
            Kind::Table(t) => self.table_section(ui, t, first.id),
            Kind::Chart(c) => self.chart_section(ui, c),
        }
        // `table_section` edits the document directly, so only copy back what the others changed.
        if e.kind != first.kind {
            self.apply_kind(&first.kind, &e.kind);
        }
        self.effects_section(ui, &first);
        self.arrange_section(ui, &first);
        self.layers(ui);
    }

    /// Carries a change made to the first selected element over to all of the same kind.
    fn apply_kind(&mut self, old: &Kind, new: &Kind) {
        self.each_selected(|e| match (&mut e.kind, old, new) {
            (Kind::Shape(s), Kind::Shape(o), Kind::Shape(n)) => {
                if o.fill != n.fill {
                    s.fill = n.fill.clone();
                }
                if o.stroke != n.stroke {
                    s.stroke = n.stroke.clone();
                }
                if o.geom != n.geom {
                    (s.geom, s.adj) = (n.geom.clone(), None);
                } else if o.adj != n.adj && s.geom == n.geom {
                    s.adj = n.adj;
                }
                if o.text.anchor != n.text.anchor {
                    s.text.anchor = n.text.anchor;
                }
                if o.text.inset != n.text.inset {
                    s.text.inset = n.text.inset;
                }
                if o.text.shrink != n.text.shrink {
                    s.text.shrink = n.text.shrink;
                }
            }
            (Kind::Picture(p), Kind::Picture(o), Kind::Picture(n)) => {
                if o.stroke != n.stroke {
                    p.stroke = n.stroke.clone();
                }
                if o.geom != n.geom {
                    (p.geom, p.adj) = (n.geom.clone(), None);
                } else if o.adj != n.adj {
                    p.adj = n.adj;
                }
                if o.crop != n.crop {
                    p.crop = n.crop;
                }
                if o.media != n.media {
                    p.media = n.media.clone();
                }
            }
            (Kind::Chart(c), Kind::Chart(o), Kind::Chart(n)) if c == o => *c = n.clone(),
            _ => {}
        });
    }

    fn text_section(&mut self, ui: &mut Ui) {
        use Cmd::*;
        let Some((s, p)) = self.current_text() else { return };
        let theme = self.doc.theme.clone();
        let ctx = ui.ctx().clone();
        let mut run = None;
        heading(ui, "Text");
        let shown = match &s.font {
            Font::Heading => format!("{} (headings)", theme.heading),
            Font::Body => format!("{} (body)", theme.body),
            Font::Named(n) => n.clone(),
        };
        ui.horizontal(|ui| {
            if let Some(f) = self.font_box(ui, "font", &shown, Some(&theme)) {
                self.restyle(|t| t.font = f.clone());
                self.fit_text();
            }
            let mut size = s.size;
            let r = ui.add(egui::DragValue::new(&mut size).range(1.0..=400.0).speed(0.25).max_decimals(1)).named("Font size");
            if r.changed() {
                self.restyle(|t| t.size = size);
                self.fit_text();
            }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (g, tip, on, c) in [
                (icon::BOLD, "Bold (Ctrl+B)", s.bold, Bold),
                (icon::ITALIC, "Italic (Ctrl+I)", s.italic, Italic),
                (icon::UNDERLINE, "Underline (Ctrl+U)", s.underline, Underline),
                (icon::STRIKE, "Strikethrough", s.strike, Strike),
            ] {
                if tool(ui, g, tip, on, true) {
                    run = Some(c);
                }
            }
            for (t, tip, on, c) in [("x²", "Superscript (Ctrl+.)", s.script == 1, Super), ("x₂", "Subscript (Ctrl+,)", s.script == -1, Sub)] {
                if ui.selectable_label(on, t).on_hover_text(widgets::keys(tip)).clicked() {
                    run = Some(c);
                }
            }
            if ui.button("Clear").on_hover_text(widgets::keys("Clear formatting (Ctrl+Space)")).clicked() {
                run = Some(ClearFormat);
            }
        });
        row(ui, "Colour", |ui| {
            let mut c = s.color;
            if color_req(ui, "text colour", &mut c, &theme) {
                self.restyle(|t| t.color = c);
            }
            ui.label("Highlight");
            let mut h = s.highlight;
            if color(ui, "highlight", &mut h, &theme, true) {
                self.restyle(|t| t.highlight = h);
            }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (g, tip, a, c) in [
                (icon::LEFT, "Align left", Align::Left, TextLeft),
                (icon::CENTER, "Centre", Align::Center, TextCenter),
                (icon::RIGHT, "Align right", Align::Right, TextRight),
            ] {
                if tool(ui, g, tip, p.align == a, true) {
                    run = Some(c);
                }
            }
            if ui.selectable_label(p.align == Align::Justify, "Justify").clicked() {
                run = Some(TextJustify);
            }
        });
        row(ui, "List", |ui| {
            let mut l = p.list.clone();
            let b = |s: &str| List::Bullet(s.into());
            let all = [(List::None, "None"), (b("•"), "• Bullet"), (b("–"), "– Dash"), (b("▪"), "▪ Square"), (b("✓"), "✓ Check"), (b("➢"), "➢ Arrow"), (List::Number, "1. Numbers")];
            if choice(ui, "list", &mut l, &all) {
                self.repara(|p| p.list = l.clone());
                self.fit_text();
            }
            if tool(ui, icon::PREV, "Less indent (Shift+Tab)", false, p.level > 0) {
                run = Some(Outdent);
            }
            if tool(ui, icon::NEXT, "More indent (Tab)", false, true) {
                run = Some(Indent);
            }
        });
        row(ui, "Line spacing", |ui| {
            let mut v = p.line;
            if ui.add(egui::DragValue::new(&mut v).range(0.5..=4.0).speed(0.01).max_decimals(2)).named("Line spacing").changed() {
                self.repara(|p| p.line = v);
                self.fit_text();
            }
        });
        row(ui, "Before, after", |ui| {
            let (mut a, mut b) = (p.before, p.after);
            if number(ui, &mut a, 0.0..=200.0, " pt").changed() | number(ui, &mut b, 0.0..=200.0, " pt").changed() {
                self.repara(|p| (p.before, p.after) = (a, b));
                self.fit_text();
            }
        });
        if let Some(c) = run {
            self.run(c, &ctx);
        }
        ui.separator();
    }

    /// Searchable font list. With a theme, its two fonts come first.
    fn font_box(&mut self, ui: &mut Ui, id: &str, shown: &str, theme: Option<&Theme>) -> Option<Font> {
        let mut out = None;
        let r = egui::ComboBox::from_id_salt(id).selected_text(shown).width(168.0).height(320.0).truncate().show_ui(ui, |ui| {
            ui.add(egui::TextEdit::singleline(&mut self.font_filter).hint_text("Search fonts")).named("Search fonts");
            let q = self.font_filter.to_lowercase();
            if let Some(t) = theme.filter(|_| q.is_empty()) {
                for (f, n) in [(Font::Heading, format!("{} (headings)", t.heading)), (Font::Body, format!("{} (body)", t.body))] {
                    if ui.selectable_label(shown == n, n).clicked() {
                        out = Some(f);
                    }
                }
                ui.separator();
            }
            for f in self.r.fonts().iter().filter(|f| f.to_lowercase().contains(&q)) {
                if ui.selectable_label(shown == f, f).clicked() {
                    out = Some(Font::Named(f.clone()));
                }
            }
        });
        r.response.named("Font");
        if out.is_some() {
            self.font_filter.clear();
        }
        out
    }

    fn fill_editor(&mut self, ui: &mut Ui, id: &str, f: &mut Fill) {
        let theme = self.doc.theme.clone();
        let now = match f {
            Fill::None => 0,
            Fill::Solid(_) => 1,
            Fill::Gradient { .. } => 2,
            Fill::Picture(_) => 3,
        };
        let mut kind = now;
        row(ui, "Fill", |ui| {
            choice(ui, &format!("{id} kind"), &mut kind, &[(0, "None"), (1, "Colour"), (2, "Gradient"), (3, "Picture")]);
            if let Fill::Solid(c) = f {
                color_req(ui, &format!("{id} colour"), c, &theme);
            }
        });
        let mut ask = false;
        if kind != now {
            let c = match f {
                Fill::Solid(c) => *c,
                Fill::Gradient { stops, .. } => stops[0].1,
                _ => Color::theme(ACCENT),
            };
            match kind {
                0 => *f = Fill::None,
                1 => *f = Fill::Solid(c),
                2 => *f = Fill::Gradient { stops: vec![(0.0, c), (1.0, c.shade(if c.shade > 0.3 { 0.0 } else { 0.6 }))], angle: 90.0, radial: false },
                _ => ask = true,
            }
        }
        match f {
            Fill::Gradient { stops, angle, radial } => {
                row(ui, "Colours", |ui| {
                    for (i, s) in stops.iter_mut().enumerate() {
                        color_req(ui, &format!("{id} stop {i}"), &mut s.1, &theme);
                    }
                });
                row(ui, "Direction", |ui| {
                    if !*radial {
                        number(ui, angle, 0.0..=360.0, "°");
                    }
                    ui.checkbox(radial, "Radial");
                });
            }
            Fill::Picture(_) => {
                row(ui, "", |ui| {
                    ask |= ui.button("Choose picture...").clicked();
                });
            }
            _ => {}
        }
        self.pick_fill(ui, id, f, ask);
    }
    /// Asks for a picture when `clicked`. In a browser the answer comes in a later frame.
    fn pick_fill(&mut self, ui: &Ui, id: &str, f: &mut Fill, clicked: bool) {
        let place = egui::Id::unique((id, &self.sel, self.cur, "picture"));
        if let Some((k, ..)) = self.pick_image(ui.ctx(), Some(place), clicked).and_then(|b| self.import_image(b)) {
            *f = Fill::Picture(k);
        }
    }

    fn stroke_editor(&mut self, ui: &mut Ui, s: &mut Stroke, caption: &str) {
        let theme = self.doc.theme.clone();
        row(ui, caption, |ui| {
            color(ui, "outline colour", &mut s.color, &theme, true);
            if s.color.is_some() {
                number(ui, &mut s.width, 0.0..=60.0, " pt");
            }
        });
        if s.color.is_some() {
            row(ui, "Style", |ui| choice(ui, "dash", &mut s.dash, DASHES));
        }
    }

    fn shape_section(&mut self, ui: &mut Ui, s: &mut Shape, line: bool) {
        heading(ui, if line { "Line" } else { "Shape" });
        if !line {
            self.fill_editor(ui, "fill", &mut s.fill);
        }
        self.stroke_editor(ui, &mut s.stroke, if line { "Line" } else { "Outline" });
        let open = matches!(&s.geom, Geom::Custom(p) if !p.contains(&PathCmd::Z)) || matches!(s.geom, Geom::Line | Geom::Arc);
        if open {
            row(ui, "Start", |ui| choice(ui, "start", &mut s.stroke.start, HEADS));
            row(ui, "End", |ui| choice(ui, "end", &mut s.stroke.end, HEADS));
        }
        if line {
            return;
        }
        if !matches!(s.geom, Geom::Custom(_)) {
            let all: Vec<(Geom, &str)> = geom::SHAPES.iter().map(|g| (g.0.clone(), g.1)).collect();
            row(ui, "Shape", |ui| {
                if choice(ui, "geom", &mut s.geom, &all) {
                    s.adj = None;
                }
            });
            if let Some((d, max)) = geom::adj_range(&s.geom) {
                let mut v = s.adj.unwrap_or(d);
                row(ui, "Proportion", |ui| {
                    if ui.add(egui::Slider::new(&mut v, 0.0..=max).show_value(false)).named("Proportion").changed() {
                        s.adj = Some(v);
                    }
                });
            }
        }
        row(ui, "Text at", |ui| choice(ui, "anchor", &mut s.text.anchor, &[(Anchor::Top, "Top"), (Anchor::Middle, "Middle"), (Anchor::Bottom, "Bottom")]));
        row(ui, "Padding", |ui| {
            let mut v = s.text.inset[0];
            if number(ui, &mut v, 0.0..=100.0, " pt").changed() {
                s.text.inset = [v, v / 2.0, v, v / 2.0];
            }
            ui.checkbox(&mut s.text.shrink, "Shrink to fit");
        });
    }

    fn picture_section(&mut self, ui: &mut Ui, p: &mut Picture, e: &Element) {
        heading(ui, "Picture");
        let before = p.crop;
        row(ui, "Crop", |ui| {
            for i in [0, 2] {
                let mut v = p.crop[i] * 100.0;
                let max = 95.0 - p.crop[2 - i] * 100.0;
                if ui.add(egui::DragValue::new(&mut v).range(0.0..=max).speed(0.3).max_decimals(0).prefix(if i == 0 { "Left " } else { "Right " }).suffix("%")).named(if i == 0 { "Left " } else { "Right " }).changed() {
                    p.crop[i] = v / 100.0;
                }
            }
        });
        row(ui, "", |ui| {
            for i in [1, 3] {
                let mut v = p.crop[i] * 100.0;
                let max = 95.0 - p.crop[4 - i] * 100.0;
                if ui.add(egui::DragValue::new(&mut v).range(0.0..=max).speed(0.3).max_decimals(0).prefix(if i == 1 { "Top " } else { "Bottom " }).suffix("%")).named(if i == 1 { "Top " } else { "Bottom " }).changed() {
                    p.crop[i] = v / 100.0;
                }
            }
        });
        if p.crop != before {
            // Cut the frame along with the picture, so that nothing is stretched.
            let (a, b) = (before, p.crop);
            self.each_selected(|e| {
                let (fw, fh) = (e.w / (1.0 - a[0] - a[2]), e.h / (1.0 - a[1] - a[3]));
                let (w, h) = (fw * (1.0 - b[0] - b[2]), fh * (1.0 - b[1] - b[3]));
                let mid = |a: [f32; 4], i: usize| (1.0 + a[i] - a[i + 2]) / 2.0;
                let (dx, dy) = rotate(((mid(b, 0) - mid(a, 0)) * fw, (mid(b, 1) - mid(a, 1)) * fh), e.rot);
                let (cx, cy) = e.center();
                (e.x, e.y, e.w, e.h) = (cx + dx - w / 2.0, cy + dy - h / 2.0, w, h);
            });
        }
        let masks: Vec<(Geom, &str)> = geom::SHAPES.iter().filter(|g| !matches!(g.0, Geom::Arc | Geom::Cylinder)).map(|g| (g.0.clone(), g.1)).collect();
        row(ui, "Mask", |ui| {
            if choice(ui, "mask", &mut p.geom, &masks) {
                p.adj = None;
            }
        });
        if let Some((d, max)) = geom::adj_range(&p.geom) {
            let mut v = p.adj.unwrap_or(d);
            row(ui, "Proportion", |ui| {
                if ui.add(egui::Slider::new(&mut v, 0.0..=max).show_value(false)).named("Proportion").changed() {
                    p.adj = Some(v);
                }
            });
        }
        self.stroke_editor(ui, &mut p.stroke, "Outline");
        ui.horizontal(|ui| {
            let clicked = ui.button("Replace...").clicked();
            let place = egui::Id::unique(("replace", &self.sel, self.cur));
            if let Some((k, ..)) = self.pick_image(ui.ctx(), Some(place), clicked).and_then(|b| self.import_image(b)) {
                p.media = k;
            }
            if ui.button("Original proportions").clicked() {
                let size = self.doc.media.get(&p.media).and_then(|b| crate::render::decode(b)).map(|i| i.dimensions());
                if let Some((w, h)) = size {
                    let (w, h) = (w as f32 * (1.0 - p.crop[0] - p.crop[2]), h as f32 * (1.0 - p.crop[1] - p.crop[3]));
                    if let Some(q) = self.slide_mut().el_mut(e.id) {
                        q.h = q.w * h / w.max(1.0);
                    }
                }
            }
        });
    }

    fn table_section(&mut self, ui: &mut Ui, t: &Table, id: Id) {
        heading(ui, "Table");
        let theme = self.doc.theme.clone();
        let mut n = t.clone();
        row(ui, "Colour", |ui| color_req(ui, "table colour", &mut n.accent, &theme));
        ui.horizontal(|ui| {
            ui.checkbox(&mut n.header, "Header row");
            ui.checkbox(&mut n.banded, "Banded rows");
        });
        self.stroke_editor(ui, &mut n.border, "Lines");
        let cell = self.edit.as_ref().filter(|e| e.id == id).and_then(|e| e.cell);
        if let Some((r, c)) = cell {
            ui.label(RichText::new(format!("Cell {}, row {}", c + 1, r + 1)).strong());
            let had = n.cells[r][c].fill.is_some();
            let mut own = had;
            let mut f = n.cell_fill(r, c);
            ui.checkbox(&mut own, "Own fill");
            if own {
                self.fill_editor(ui, "cell fill", &mut f);
                n.cells[r][c].fill = Some(f);
            } else {
                n.cells[r][c].fill = None;
            }
            row(ui, "Text at", |ui| choice(ui, "cell anchor", &mut n.cells[r][c].text.anchor, &[(Anchor::Top, "Top"), (Anchor::Middle, "Middle"), (Anchor::Bottom, "Bottom")]));
            let mut go = (r, c);
            egui::Grid::new("table ops").num_columns(2).show(ui, |ui| {
                if ui.button("Row above").clicked() {
                    n.insert_row(r);
                    go.0 += 1;
                }
                if ui.button("Row below").clicked() {
                    n.insert_row(r + 1);
                }
                ui.end_row();
                if ui.button("Column left").clicked() {
                    n.insert_col(c);
                    go.1 += 1;
                }
                if ui.button("Column right").clicked() {
                    n.insert_col(c + 1);
                }
                ui.end_row();
                if ui.add_enabled(n.rows.len() > 1, egui::Button::new("Delete row")).clicked() {
                    n.remove_row(r);
                    go.0 = go.0.min(n.rows.len() - 1);
                }
                if ui.add_enabled(n.cols.len() > 1, egui::Button::new("Delete column")).clicked() {
                    n.remove_col(c);
                    go.1 = go.1.min(n.cols.len() - 1);
                }
                ui.end_row();
                let span = n.cells[r][c].span;
                if ui.button("Merge right").clicked() {
                    n.set_span(r, c, (span.0 + 1, span.1));
                }
                if ui.button("Merge down").clicked() {
                    n.set_span(r, c, (span.0, span.1 + 1));
                }
                ui.end_row();
                if ui.add_enabled(span != (1, 1), egui::Button::new("Split cell")).clicked() {
                    n.set_span(r, c, (1, 1));
                }
            });
            if go != (r, c) {
                self.edit = None;
                self.store_table(id, n);
                self.begin_edit(id, Some(go), None);
                return;
            }
        } else {
            ui.weak("Click a cell to edit its text, colour, row or column.");
        }
        if n != *t {
            self.store_table(id, n);
        }
    }
    fn store_table(&mut self, id: Id, t: Table) {
        if let Some(e) = self.slide_mut().el_mut(id) {
            e.kind = Kind::Table(t);
        }
        self.fit_table(id);
    }

    fn chart_section(&mut self, ui: &mut Ui, c: &mut Chart) {
        heading(ui, "Chart");
        let theme = self.doc.theme.clone();
        row(ui, "Type", |ui| choice(ui, "chart kind", &mut c.kind, CHARTS));
        row(ui, "Title", |ui| ui.add(egui::TextEdit::singleline(&mut c.title).desired_width(150.0)).named("Title"));
        row(ui, "Text", |ui| {
            color_req(ui, "chart text", &mut c.color, &theme);
            number(ui, &mut c.size, 4.0..=60.0, " pt");
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut c.legend, "Legend");
            ui.checkbox(&mut c.labels, "Values");
            if !c.is_round() {
                ui.checkbox(&mut c.grid, "Grid lines");
                ui.checkbox(&mut c.stacked, "Stacked");
            }
        });
        ui.label(RichText::new("Data").strong());
        if c.is_round() && c.series.len() > 1 {
            ui.weak("Round charts show the first series only.");
        }
        egui::ScrollArea::horizontal().show(ui, |ui| {
            let cell = |ui: &mut Ui, w: f32, t: &mut String| ui.add_sized(vec2(w, 20.0), egui::TextEdit::singleline(t)).named("Name");
            egui::Grid::new("data").spacing(vec2(3.0, 3.0)).min_col_width(20.0).show(ui, |ui| {
                ui.label("");
                let mut gone = None;
                for i in 0..c.series.len() {
                    ui.vertical(|ui| {
                        cell(ui, 70.0, &mut c.series[i].name);
                        ui.horizontal(|ui| {
                            let mut k = c.series_color(i);
                            if !c.is_round() && color_req(ui, &format!("series {i}"), &mut k, &theme) {
                                c.series[i].color = Some(k);
                            }
                            if c.series.len() > 1 && ui.small_button("×").on_hover_text("Remove series").clicked() {
                                gone = Some(i);
                            }
                        });
                    });
                }
                if ui.small_button("+").on_hover_text("Add series").clicked() {
                    let n = c.series.len() + 1;
                    c.series.push(Series { name: format!("Series {n}"), values: vec![1.0; c.cats.len()], color: None });
                }
                ui.end_row();
                if let Some(i) = gone {
                    c.series.remove(i);
                }
                let mut gone = None;
                for r in 0..c.cats.len() {
                    cell(ui, 70.0, &mut c.cats[r]);
                    for s in &mut c.series {
                        s.values.resize(c.cats.len().max(r + 1), 0.0);
                        ui.add_sized(vec2(70.0, 20.0), egui::DragValue::new(&mut s.values[r]).speed(0.1).max_decimals(4)).named("Value");
                    }
                    if c.cats.len() > 1 && ui.small_button("×").on_hover_text("Remove row").clicked() {
                        gone = Some(r);
                    }
                    ui.end_row();
                }
                if let Some(r) = gone {
                    c.cats.remove(r);
                    c.series.iter_mut().for_each(|s| { s.values.remove(r); });
                }
                if ui.small_button("+ Row").clicked() {
                    c.cats.push(format!("Item {}", c.cats.len() + 1));
                    c.series.iter_mut().for_each(|s| s.values.push(1.0));
                }
            });
        });
        let clicked = ui.button("Paste data from a spreadsheet").on_hover_text("Copy cells including headings in Excel, then press this").clicked();
        if let Some(t) = self.clipboard_text(ui.ctx(), clicked) {
            match parse_table(&t) {
                Some((cats, series)) => (c.cats, c.series) = (cats, series),
                None => self.toast(ui.ctx(), "The clipboard holds no table"),
            }
        }
        self.merge_now = Some(3);
    }

    fn effects_section(&mut self, ui: &mut Ui, first: &Element) {
        ui.separator();
        heading(ui, "Effects");
        let theme = self.doc.theme.clone();
        let mut o = first.opacity;
        row(ui, "Opacity", |ui| {
            if percent(ui, &mut o).changed() {
                self.each_selected(|e| e.opacity = o);
            }
        });
        let mut sh = first.shadow.clone();
        let mut on = sh.is_some();
        if ui.checkbox(&mut on, "Shadow").changed() {
            sh = on.then(Shadow::default);
        }
        if let Some(s) = &mut sh {
            row(ui, "Colour, blur", |ui| {
                color_req(ui, "shadow colour", &mut s.color, &theme);
                number(ui, &mut s.blur, 0.0..=100.0, " pt");
            });
            row(ui, "Offset, angle", |ui| {
                number(ui, &mut s.dist, 0.0..=100.0, " pt");
                number(ui, &mut s.angle, 0.0..=360.0, "°");
            });
        }
        if sh != first.shadow {
            self.each_selected(|e| e.shadow = sh.clone());
        }
    }

    fn arrange_section(&mut self, ui: &mut Ui, first: &Element) {
        ui.separator();
        heading(ui, "Position");
        let one = self.sel.len() == 1;
        if one {
            let mut e = first.clone();
            row(ui, "X, Y", |ui| {
                number(ui, &mut e.x, -5000.0..=5000.0, " pt");
                number(ui, &mut e.y, -5000.0..=5000.0, " pt");
            });
            let (mut w, mut h) = (e.w, e.h);
            row(ui, "Size", |ui| {
                let lo = if e.is_line() { 0.0 } else { 1.0 };
                let a = number(ui, &mut w, lo..=5000.0, " pt").changed();
                let b = number(ui, &mut h, lo..=5000.0, " pt").changed();
                if matches!(e.kind, Kind::Picture(_)) {
                    if a {
                        h = e.h * w / e.w.max(0.1);
                    } else if b {
                        w = e.w * h / e.h.max(0.1);
                    }
                }
            });
            if (w, h) != (e.w, e.h) {
                e.set_size(w, h);
            }
            row(ui, "Rotation", |ui| number(ui, &mut e.rot, 0.0..=360.0, "°"));
            if (e.x, e.y, e.w, e.h, e.rot) != (first.x, first.y, first.w, first.h, first.rot) {
                if let Some(q) = self.slide_mut().el_mut(first.id) {
                    (q.x, q.y, q.rot) = (e.x, e.y, e.rot);
                    if (q.w, q.h) != (e.w, e.h) {
                        q.set_size(e.w, e.h);
                    }
                }
                self.fit_text();
            }
        }
        row(ui, "Flip", |ui| {
            if ui.selectable_label(first.flip_h, "Horizontal").clicked() {
                self.each_selected(|e| e.flip_h ^= true);
            }
            if ui.selectable_label(first.flip_v, "Vertical").clicked() {
                self.each_selected(|e| e.flip_v ^= true);
            }
        });
        let ctx = ui.ctx().clone();
        let mut run = None;
        use Cmd::*;
        for set in [
            [("Left", AlignLeft), ("Centre", AlignCenter), ("Right", AlignRight)],
            [("Top", AlignTop), ("Middle", AlignMiddle), ("Bottom", AlignBottom)],
        ] {
            row(ui, if set[0].1 == AlignLeft { "Align" } else { "" }, |ui| {
                for (n, c) in set {
                    if ui.button(n).clicked() {
                        run = Some(c);
                    }
                }
            });
        }
        row(ui, "Order", |ui| {
            for (n, c) in [("Front", Front), ("Back", Back)] {
                if ui.button(n).clicked() {
                    run = Some(c);
                }
            }
            if tool(ui, icon::UP, "Forward (Ctrl+])", false, true) {
                run = Some(Forward);
            }
            if tool(ui, icon::DOWN, "Backward (Ctrl+[)", false, true) {
                run = Some(Backward);
            }
        });
        if let Some(c) = run {
            self.run(c, &ctx);
        }
        ui.separator();
        heading(ui, "When clicked in the show");
        self.link_editor(ui, first);
        let mut alt = first.alt.clone();
        ui.label("Description for screen readers");
        if ui.add(egui::TextEdit::multiline(&mut alt).desired_rows(2).desired_width(f32::INFINITY)).named("Description").changed() {
            self.each_selected(|e| e.alt = alt.clone());
            self.merge_now = Some(4);
        }
    }

    fn link_editor(&mut self, ui: &mut Ui, first: &Element) {
        let now = match &first.link {
            None => 0,
            Some(Link::Url(_)) => 1,
            Some(Link::Slide(_)) => 2,
            Some(Link::Next) => 3,
            Some(Link::Prev) => 4,
        };
        let mut k = now;
        let mut link = first.link.clone();
        if choice(ui, "link", &mut k, &[(0, "Do nothing special"), (1, "Open web page"), (2, "Go to slide"), (3, "Next slide"), (4, "Previous slide")]) {
            link = match k {
                1 => Some(Link::Url("https://".into())),
                2 => Some(Link::Slide(self.doc.slides[0].id)),
                3 => Some(Link::Next),
                4 => Some(Link::Prev),
                _ => None,
            };
        }
        match &mut link {
            Some(Link::Url(u)) => drop(ui.add(egui::TextEdit::singleline(u).desired_width(f32::INFINITY)).named("Address")),
            Some(Link::Slide(id)) => {
                let all: Vec<(Id, String)> = self.doc.slides.iter().enumerate().map(|(i, s)| (s.id, format!("{}. {}", i + 1, s.title().chars().take(24).collect::<String>()))).collect();
                let all: Vec<(Id, &str)> = all.iter().map(|a| (a.0, a.1.as_str())).collect();
                choice(ui, "link slide", id, &all);
            }
            _ => {}
        }
        if link != first.link {
            self.each_selected(|e| e.link = link.clone());
            self.merge_now = Some(5);
        }
    }

    /// Everything on the slide, topmost first.
    fn layers(&mut self, ui: &mut Ui) {
        ui.separator();
        heading(ui, "Objects on this slide");
        let els: Vec<(Id, String, bool)> = self.slide().elements.iter().rev().map(|e| (e.id, e.describe(), e.locked)).collect();
        if els.is_empty() {
            ui.weak("None yet");
        }
        for (id, name, locked) in els {
            ui.horizontal(|ui| {
                if tool(ui, if locked { icon::LOCK } else { icon::UNLOCK }, if locked { "Unlock" } else { "Lock" }, false, true) {
                    if let Some(e) = self.slide_mut().el_mut(id) {
                        e.locked ^= true;
                    }
                }
                let on = self.sel.contains(&id);
                if ui.add(egui::Button::selectable(on, name).truncate()).clicked() {
                    self.stop_edit();
                    if ui.input(|i| i.modifiers.command || i.modifiers.shift) {
                        if on { self.sel.retain(|s| *s != id) } else { self.sel.push(id) }
                    } else {
                        self.sel = vec![id];
                    }
                }
            });
        }
    }

    // ---------- slide ----------

    fn slide_tab(&mut self, ui: &mut Ui) {
        heading(ui, "This slide");
        let mut l = self.slide().layout;
        row(ui, "Layout", |ui| {
            let r = choice(ui, "layout", &mut l, LAYOUTS);
            // Choosing the same layout again puts moved placeholders back.
            if r || ui.button("Reset").on_hover_text("Put placeholders back in place").clicked() {
                let mut s = self.slide().clone();
                layouts::apply(&self.doc, &mut s, l);
                *self.slide_mut() = s;
            }
        });
        let bg = self.slide().background.clone();
        let mut f = bg.clone().unwrap_or(Fill::None);
        self.fill_editor(ui, "background", &mut f);
        let f = (f != Fill::None).then_some(f);
        if f != bg {
            self.slide_mut().background = f.clone();
        }
        ui.horizontal(|ui| {
            if ui.button("Use background on all slides").clicked() {
                for i in 0..self.doc.slides.len() {
                    self.doc.slide_mut(i).background = f.clone();
                }
            }
        });
        let mut hidden = self.slide().hidden;
        if ui.checkbox(&mut hidden, "Skip in the show").changed() {
            self.slide_mut().hidden = hidden;
        }

        ui.separator();
        heading(ui, "Theme");
        let now = self.doc.theme.clone();
        for t in layouts::themes() {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &t.name));
            let c = |i: usize| egui::Color32::from_rgb(t.colors[i][0], t.colors[i][1], t.colors[i][2]);
            let p = ui.painter();
            let line = if *now == t { egui::Stroke::new(2.0, widgets::BLUE) } else { egui::Stroke::new(1.0, if resp.hovered() { widgets::BLUE } else { egui::Color32::from_gray(190) }) };
            p.rect(r, 4.0, c(0), line, egui::StrokeKind::Inside);
            p.text(r.left_center() + vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, &t.name, egui::FontId::proportional(14.0), c(1));
            for i in 0..6 {
                p.circle_filled(r.right_center() - vec2(14.0 + (5 - i) as f32 * 18.0, 0.0), 7.0, c(4 + i));
            }
            if resp.clicked() {
                self.doc.theme = Arc::new(t);
            }
        }
        let mut t = (*now).clone();
        ui.collapsing("Customise theme", |ui| {
            for (i, n) in ["Background", "Text", "Background 2", "Text 2", "Accent 1", "Accent 2", "Accent 3", "Accent 4", "Accent 5", "Accent 6"].iter().enumerate() {
                row(ui, n, |ui| ui.color_edit_button_srgb(&mut t.colors[i]).named(n));
            }
            let (h, b) = (t.heading.clone(), t.body.clone());
            row(ui, "Headings", |ui| {
                if let Some(Font::Named(f)) = self.font_box(ui, "theme heading", &h, None) {
                    t.heading = f;
                }
            });
            row(ui, "Body", |ui| {
                if let Some(Font::Named(f)) = self.font_box(ui, "theme body", &b, None) {
                    t.body = f;
                }
            });
        });
        if t.colors != self.doc.theme.colors && *now == *self.doc.theme || (t.heading != now.heading || t.body != now.body) {
            t.name = "Custom".into();
            self.doc.theme = Arc::new(t);
        }

        ui.separator();
        heading(ui, "Presentation");
        let mut size = (self.doc.width.round() as i32, self.doc.height.round() as i32);
        let was = size;
        row(ui, "Slide size", |ui| choice(ui, "size", &mut size, &[((960, 540), "Wide 16:9"), ((720, 540), "Standard 4:3"), ((960, 600), "16:10"), ((842, 595), "A4 landscape"), ((595, 842), "A4 portrait"), ((720, 720), "Square")]));
        if size != was {
            self.doc.resize(size.0 as f32, size.1 as f32);
            (self.zoom, self.pan) = (None, Vec2::ZERO);
        }
        let f = &mut self.doc.footer;
        ui.checkbox(&mut f.show_number, "Slide numbers");
        ui.horizontal(|ui| {
            ui.checkbox(&mut f.show_text, "Footer");
            if ui.add(egui::TextEdit::singleline(&mut f.text).hint_text("Footer text").desired_width(170.0)).named("Footer text").changed() {
                f.show_text = true;
                self.merge_now = Some(6);
            }
        });
        ui.checkbox(&mut self.doc.footer.skip_title, "Not on title slides");
    }

    // ---------- motion ----------

    fn motion_tab(&mut self, ui: &mut Ui) {
        heading(ui, "Transition to this slide");
        let old = self.slide().transition.clone();
        let mut t = old.clone();
        row(ui, "Effect", |ui| choice(ui, "transition", &mut t.kind, TRANSITIONS));
        if t.kind == TransKind::Morph {
            ui.weak("Objects that are on both slides glide to their new place. Duplicate a slide, then move things on the copy.");
        }
        if t.kind.has_dir() {
            row(ui, "From", |ui| choice(ui, "transition from", &mut t.dir, DIRS));
        }
        if t.kind != TransKind::None {
            row(ui, "Duration", |ui| number(ui, &mut t.dur, 0.1..=10.0, " s"));
        }
        let mut auto = t.auto.is_some();
        ui.horizontal(|ui| {
            if ui.checkbox(&mut auto, "Move on after").changed() {
                t.auto = auto.then_some(5.0);
            }
            if let Some(a) = &mut t.auto {
                number(ui, a, 0.0..=3600.0, " s").named("Move on after");
            }
        });
        if t != old {
            if t.kind != old.kind && t.kind == TransKind::Morph && t.dur < 1.0 {
                t.dur = 1.2;
            }
            self.slide_mut().transition = t.clone();
            if (t.kind, t.dir) != (old.kind, old.dir) {
                self.start_preview(ui.ctx(), Some(vec![]), true);
            }
        }
        if ui.button("Use on all slides").clicked() {
            for i in 0..self.doc.slides.len() {
                self.doc.slide_mut(i).transition = t.clone();
            }
        }
        ui.separator();
        heading(ui, "Animations");
        ui.horizontal(|ui| {
            if ui.button("Preview here").on_hover_text("Plays the transition and all animations on the slide").clicked() {
                self.start_preview(ui.ctx(), None, true);
            }
            if ui.button("Show this slide").clicked() {
                self.run(Cmd::PlayHere, ui.ctx());
            }
        });
        let has = !self.sel.is_empty();
        ui.add_enabled_ui(has, |ui| {
            ui.menu_button("Add animation", |ui| {
                egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.7).show(ui, |ui| {
                    let groups = [(Class::Show, false, "Bring in"), (Class::Emphasis, false, "Draw attention"), (Class::Path, false, "Move"), (Class::Show, true, "Take out")];
                    for (class, exit, title) in groups {
                        ui.weak(title);
                        for (e, n) in effects(class) {
                            if ui.button(n).clicked() {
                                ui.close();
                                self.add_anim(e, exit);
                                self.preview_last(ui.ctx());
                            }
                        }
                    }
                });
            });
        });
        if !has {
            ui.weak("Select an object to animate it.");
        }
        // Splits an effect on a text into one for each paragraph.
        let texts: Vec<(usize, Vec<usize>)> = (self.slide().anims.iter().enumerate())
            .filter(|(_, a)| a.para.is_none() && a.effect.class() == Class::Show && self.sel.contains(&a.target))
            .filter_map(|(i, a)| {
                let t = self.el(a.target)?.text(None)?;
                let full: Vec<usize> = t.paras.iter().enumerate().filter(|p| !p.1.is_empty()).map(|p| p.0).collect();
                (full.len() > 1).then_some((i, full))
            })
            .collect();
        if !texts.is_empty() && ui.button("Animate line by line").on_hover_text("Each click brings the next line of the text").clicked() {
            for (i, paras) in texts.into_iter().rev() {
                let a = self.slide().anims[i].clone();
                let each = paras.into_iter().enumerate().map(|(n, p)| Anim { para: Some(p), trigger: if n == 0 { a.trigger } else { Trigger::Click }, ..a.clone() });
                self.slide_mut().anims.splice(i..=i, each);
            }
        }
        let old = self.slide().anims.clone();
        let mut anims = old.clone();
        let (mut gone, mut swap, mut replay) = (None, None, None);
        let mut click = 0;
        for (i, a) in anims.iter_mut().enumerate() {
            let mut name = self.el(a.target).map(|e| e.describe()).unwrap_or_default();
            // Paragraphs are known by their text.
            let line = a.para.and_then(|p| self.el(a.target)?.text(None)?.paras.get(p).map(|p| p.text()));
            if let Some(l) = line {
                name = l.chars().take(30).collect();
            }
            if a.trigger == Trigger::Click {
                click += 1;
            }
            let on = self.sel.contains(&a.target);
            let fill = if on { ui.visuals().selection.bg_fill.gamma_multiply(0.5) } else { ui.visuals().faint_bg_color };
            egui::Frame::new().fill(fill).corner_radius(5).inner_margin(6).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.push_id(("anim", i), |ui| {
                    ui.horizontal(|ui| {
                        let when = if click == 0 { "▶".into() } else { format!("{click}") };
                        ui.strong(when).on_hover_text("The click that starts it");
                        if ui.add(egui::Button::selectable(false, name).truncate().min_size(vec2(110.0, 0.0))).clicked() {
                            self.sel = vec![a.target];
                        }
                    });
                    ui.horizontal(|ui| {
                        let mut e = a.effect;
                        if choice(ui, "effect", &mut e, &effects(a.effect.class())) {
                            a.set_effect(e);
                            replay = Some(i);
                        }
                        if e.class() == Class::Show {
                            choice(ui, "exit", &mut a.exit, &[(false, "In"), (true, "Out")]);
                        }
                    });
                    ui.horizontal(|ui| {
                        choice(ui, "trigger", &mut a.trigger, &[(Trigger::Click, "On click"), (Trigger::With, "With previous"), (Trigger::After, "After previous")]);
                        if !a.effect.dirs().is_empty() {
                            let dirs: Vec<_> = DIRS.iter().filter(|d| a.effect.dirs().contains(&d.0)).copied().collect();
                            if choice(ui, "from", &mut a.dir, &dirs) {
                                replay = Some(i);
                            }
                        }
                    });
                    if a.effect.class() != Class::Show {
                        ui.horizontal(|ui| {
                            match a.effect {
                                Effect::Grow => {
                                    ui.label("Size");
                                    share(ui, &mut a.amount, 0.1..=4.0).named("New size");
                                }
                                Effect::Dim => {
                                    ui.label("Opacity");
                                    share(ui, &mut a.amount, 0.0..=1.0).named("New opacity");
                                }
                                _ => {}
                            }
                            ui.add(egui::DragValue::new(&mut a.repeat).range(1..=100).speed(0.05).prefix("Plays ").suffix("×")).named("Times").on_hover_text("How many times it plays");
                        });
                    }
                    if a.effect.class() == Class::Path && on {
                        ui.weak("Drag the green circle on the slide to where it should go.");
                    }
                    ui.horizontal(|ui| {
                        if a.effect != Effect::Appear {
                            ui.add(egui::DragValue::new(&mut a.dur).range(0.05..=30.0).speed(0.02).max_decimals(2).suffix(" s")).named("Duration");
                        }
                        ui.add(egui::DragValue::new(&mut a.delay).range(0.0..=60.0).speed(0.02).max_decimals(2).prefix("Delay ").suffix(" s")).named("Delay");
                        if tool(ui, icon::PLAY, "Play this one", false, true) {
                            replay = Some(i);
                        }
                        if tool(ui, icon::UP, "Earlier", false, i > 0) {
                            swap = Some((i, i - 1));
                        }
                        if tool(ui, icon::DOWN, "Later", false, i + 1 < old.len()) {
                            swap = Some((i, i + 1));
                        }
                        if tool(ui, icon::DELETE, "Remove", false, true) {
                            gone = Some(i);
                        }
                    });
                });
            });
        }
        if let Some(i) = replay {
            self.start_preview(ui.ctx(), Some(vec![Anim { trigger: Trigger::With, delay: 0.0, ..anims[i].clone() }]), false);
        }
        if let Some((a, b)) = swap {
            anims.swap(a, b);
        }
        if let Some(i) = gone {
            anims.remove(i);
        }
        if anims != old {
            self.slide_mut().anims = anims;
        }
    }

    /// Plays the animations that were just added to the selection.
    pub fn preview_last(&mut self, ctx: &egui::Context) {
        let all = &self.slide().anims;
        let new = all[all.len().saturating_sub(self.sel.len())..].iter().map(|a| Anim { trigger: Trigger::With, ..a.clone() }).collect();
        self.start_preview(ctx, Some(new), false);
    }

    pub fn add_anim(&mut self, effect: Effect, exit: bool) {
        for (i, target) in self.sel.clone().into_iter().enumerate() {
            let trigger = if i == 0 { Trigger::Click } else { Trigger::With };
            let a = Anim { exit, trigger, ..Anim::new(target, effect) };
            self.slide_mut().anims.push(a);
        }
    }
}

/// A small field for a percentage.
fn share(ui: &mut Ui, v: &mut f32, range: std::ops::RangeInclusive<f32>) -> egui::Response {
    ui.add(egui::DragValue::new(v).range(range).speed(0.01).custom_formatter(|v, _| format!("{:.0}%", v * 100.0)).custom_parser(|s| Some(s.trim().trim_end_matches('%').trim().parse::<f64>().ok()? / 100.0)))
}

/// Reads tab-separated cells: headings in the first row, categories in the first column.
fn parse_table(t: &str) -> Option<(Vec<String>, Vec<Series>)> {
    let rows: Vec<Vec<&str>> = t.lines().filter(|l| !l.trim().is_empty()).map(|l| l.split('\t').map(str::trim).collect()).collect();
    let n = rows.first()?.len();
    if n < 2 || rows.len() < 2 {
        return None;
    }
    let value = |s: &str| -> f64 {
        let s: String = s.chars().filter(|c| c.is_ascii_digit() || "+-.,eE".contains(*c)).collect();
        s.parse().or_else(|_| s.replace(',', "").parse()).unwrap_or(0.0)
    };
    let cats = rows[1..].iter().map(|r| r[0].to_string()).collect();
    let series = (1..n)
        .map(|c| Series { name: rows[0][c].into(), values: rows[1..].iter().map(|r| r.get(c).map_or(0.0, |v| value(v))).collect(), color: None })
        .collect();
    Some((cats, series))
}

#[cfg(test)]
mod tests {
    #[test]
    fn spreadsheet_data() {
        let (cats, s) = super::parse_table("\tSales\tCosts\r\nJan\t1,200\t3.5\r\nFeb\t$7\t\r\n").unwrap();
        assert_eq!(cats, ["Jan", "Feb"]);
        assert_eq!((s[0].name.as_str(), &s[0].values, &s[1].values), ("Sales", &vec![1200.0, 7.0], &vec![3.5, 0.0]));
        assert!(super::parse_table("just words").is_none());
    }
}
