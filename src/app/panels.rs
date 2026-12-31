//! Menus, toolbar, slide list, slide sorter, notes, status bar and dialogs.
use super::Page;
use super::widgets::{self, MARK, Named, glyph, icon, tool, tool_menu};
#[cfg(not(target_arch = "wasm32"))]
use super::After;
use super::{App, Cmd, Dialog, Thumb, Tool, anim};
use crate::layouts::LAYOUTS;
use crate::model::*;
use crate::render::{Opts, View};
use eframe::egui::{self, Color32, FontId, Rect, RichText, Sense, Stroke as Line, Ui, Pos2, Vec2, pos2, vec2};
use std::sync::Arc;

const SHORTCUTS: &[(&str, &str)] = &[
    ("F5 / Shift+F5", "Present from the start / this slide"),
    ("Ctrl+M", "New slide"),
    ("Ctrl+D", "Duplicate"),
    ("Ctrl+Z / Ctrl+Y", "Undo / redo"),
    ("Ctrl+C, X, V", "Copy, cut, paste (also pictures)"),
    ("Ctrl+Alt+C / V", "Copy / paste formatting"),
    ("Ctrl+G / Ctrl+Shift+G", "Group / ungroup"),
    ("Ctrl+] / Ctrl+[", "Bring forward / send backward"),
    ("Ctrl+B, I, U", "Bold, italic, underline"),
    ("Ctrl+Shift+. / ,", "Larger / smaller text"),
    ("Ctrl+. / Ctrl+,", "Superscript / subscript"),
    ("Ctrl+Alt+F", "Footnote"),
    ("Ctrl+L, E, R, J", "Align text"),
    ("Ctrl+Shift+L", "Bullets"),
    ("Tab / Shift+Tab", "Indent list, next cell, next object"),
    ("Shift+Enter", "New line in the same paragraph"),
    ("Arrows (+Shift)", "Move object by 1 pt (10 pt)"),
    ("Shift while dragging", "Straight moves, 15° turns, proportions"),
    ("Alt while dragging", "No snapping"),
    ("Ctrl while dragging", "Copy, or resize from the centre"),
    ("Ctrl+wheel, middle drag", "Zoom, pan"),
    ("Ctrl+F", "Find and replace"),
    ("Ctrl+Shift+E", "Export PDF"),
];

/// Whether this is the version that runs in a browser.
const WEB: bool = cfg!(target_arch = "wasm32");

impl App {
    pub(super) fn panels(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(self.dialog.is_none(), |ui| {
            hexa_ui::strip(ui, &hexa_ui::SLIDES);
            if hexa_ui::narrow(ui.ctx()) {
                return self.phone(ui);
            }
            egui::Panel::top("menu").show(ui, |ui| self.menu(ui));
            egui::Panel::top("tools").show(ui, |ui| self.toolbar(ui));
            let open = self.find.open;
            egui::Panel::top("find").show_collapsible(ui, &mut { open }, |ui| ui.add_enabled_ui(open, |ui| self.find_bar(ui)));
            egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
            let seen = anim::changed(ui.ctx(), egui::Id::unique("view"), self.sorter, anim::CALM);
            if self.sorter {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.multiply_opacity(seen);
                    self.sorter_view(ui)
                });
                return;
            }
            egui::Panel::left("slides").resizable(true).default_size(196.0).size_range(130.0..=360.0).show(ui, |ui| self.slide_list(ui));
            egui::Panel::right("inspector").resizable(true).default_size(300.0).size_range(290.0..=420.0).show(ui, |ui| {
                // A child of fixed size: wide content must not resize the panel, or the slide
                // would shift under the pointer whenever the selection changes.
                let area = ui.available_rect_before_wrap();
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area));
                inner.shrink_clip_rect(area.expand(4.0));
                self.inspector(&mut inner);
                ui.allocate_rect(area, Sense::hover());
            });
            let (before, mut open) = (self.settings.notes, self.settings.notes);
            let notes = egui::Panel::bottom("notes").resizable(true).drag_to_open(false).default_size(84.0).size_range(44.0..=320.0);
            notes.show_collapsible(ui, &mut open, |ui| ui.add_enabled_ui(before, |ui| self.notes(ui)));
            // Dragging the edge all the way down closes them too.
            if open != before {
                self.settings.notes = open;
                self.save_settings();
            }
            egui::CentralPanel::no_frame().show(ui, |ui| {
                ui.multiply_opacity(seen);
                self.canvas(ui)
            });
        });
    }

    /// On a phone the slide stays in sight, and one other thing covers its lower part.
    fn phone(&mut self, ui: &mut Ui) {
        self.sorter = false;
        egui::Panel::top("menu").show(ui, |ui| hexa_ui::swipe(ui, "menu", |ui| self.menu(ui)));
        let open = self.find.open;
        egui::Panel::top("find").show_collapsible(ui, &mut { open }, |ui| ui.add_enabled_ui(open, |ui| hexa_ui::swipe(ui, "find", |ui| self.find_bar(ui))));
        egui::Panel::bottom("pages").show(ui, |ui| hexa_ui::pages(ui, &mut self.page, &[(Page::Slide, "Slide"), (Page::List, "All slides"), (Page::Format, "Format"), (Page::Notes, "Notes")]));
        if self.page == Page::List {
            let was = self.cur;
            egui::CentralPanel::default().show(ui, |ui| self.slide_list(ui));
            if self.cur != was {
                self.page = Page::Slide;
            }
            return;
        }
        egui::Panel::bottom("tools").show(ui, |ui| hexa_ui::swipe(ui, "tools", |ui| self.toolbar(ui)));
        if let Some((t, at)) = self.toast.clone() {
            if ui.input(|i| i.time) - at < 5.0 {
                egui::Panel::bottom("said").show(ui, |ui| ui.label(t));
                ui.ctx().request_repaint_after_secs(1.0);
            } else {
                self.toast = None;
            }
        }
        let half = ui.ctx().content_rect().height() * 0.4;
        match self.page {
            Page::Format => {
                egui::Panel::bottom("sheet").exact_size(half).resizable(false).show(ui, |ui| self.inspector(ui));
            }
            Page::Notes => {
                egui::Panel::bottom("sheet").exact_size(half).resizable(false).show(ui, |ui| self.notes(ui));
            }
            _ => {}
        }
        egui::CentralPanel::no_frame().show(ui, |ui| self.canvas(ui));
    }

    fn item(&mut self, ui: &mut Ui, name: &str, keys: &str, on: bool, c: Cmd) {
        if ui.add_enabled(on, egui::Button::new(name).shortcut_text(widgets::keys(keys))).clicked() {
            ui.close();
            self.run(c, ui.ctx());
        }
    }

    fn menu(&mut self, ui: &mut Ui) {
        use Cmd::*;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                ui.set_min_width(230.0);
                // Browsers keep this shortcut to themselves.
                self.item(ui, "New", if WEB { "" } else { "Ctrl+N" }, true, New);
                self.item(ui, "Open...", "Ctrl+O", true, Open);
                #[cfg(not(target_arch = "wasm32"))]
                ui.menu_button("Open recent", |ui| {
                    if self.settings.recent.is_empty() {
                        ui.weak("Nothing here yet");
                    }
                    for p in self.settings.recent.clone() {
                        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        if ui.button(name).on_hover_text(p.display().to_string()).clicked() {
                            ui.close();
                            self.guarded(ui.ctx(), After::Open(Some(p)));
                        }
                    }
                });
                ui.separator();
                self.item(ui, "Save", "Ctrl+S", true, Save);
                self.item(ui, "Save as (HexaSlides, PowerPoint)...", "Ctrl+Shift+S", true, SaveAs);
                ui.separator();
                self.item(ui, "Export PDF...", "Ctrl+Shift+E", true, ExportPdf);
                self.item(ui, "Export slides as pictures...", "", true, ExportPng);
                self.item(ui, "Insert slides from file...", "", true, InsertSlides);
                if !WEB {
                    ui.separator();
                    self.item(ui, "Exit", "Ctrl+Q", true, Quit);
                }
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(200.0);
                let any = !self.sel.is_empty() || self.slides_focused;
                self.item(ui, "Undo", "Ctrl+Z", self.can_undo(), Undo);
                self.item(ui, "Redo", "Ctrl+Y", self.can_redo(), Redo);
                ui.separator();
                self.item(ui, "Cut", "Ctrl+X", any, Cut);
                self.item(ui, "Copy", "Ctrl+C", any, Copy);
                self.item(ui, "Paste", "Ctrl+V", true, Paste);
                self.item(ui, "Duplicate", "Ctrl+D", true, Duplicate);
                self.item(ui, "Delete", "Del", any, Delete);
                self.item(ui, "Select all", "Ctrl+A", true, SelectAll);
                ui.separator();
                self.item(ui, "Find and replace", "Ctrl+F", true, Find);
            });
            ui.menu_button("Insert", |ui| {
                ui.set_min_width(180.0);
                self.item(ui, "New slide", "Ctrl+M", true, NewSlide);
                ui.menu_button("Slide with layout", |ui| self.layout_menu(ui));
                ui.separator();
                self.item(ui, "Picture...", "", true, InsertImage);
                self.item(ui, "Table", "", true, InsertTable);
                self.item(ui, "Chart", "", true, InsertChart);
                self.item(ui, "Footnote", "Ctrl+Alt+F", self.footnote_place().is_some(), Footnote);
                if ui.button("Slide number").clicked() {
                    ui.close();
                    let (w, h) = (self.doc.width, self.doc.height);
                    let mut e = Element::text_box(SLIDE_NUMBER, TextStyle { size: 14.0, ..Default::default() }, w - 100.0, h - 44.0, 60.0, 24.0);
                    e.name = "Slide number".into();
                    self.add(e);
                }
            });
            ui.menu_button("Slide", |ui| {
                ui.set_min_width(180.0);
                self.item(ui, "Duplicate slide", "", true, DuplicateSlide);
                self.item(ui, "Delete slide", "", true, DeleteSlide);
                self.item(ui, if self.slide().hidden { "Show slide" } else { "Hide slide" }, "", true, HideSlide);
                ui.separator();
                self.item(ui, "Move up", "", self.cur > 0, SlideUp);
                self.item(ui, "Move down", "", self.cur + 1 < self.doc.slides.len(), SlideDown);
            });
            ui.menu_button("Arrange", |ui| {
                ui.set_min_width(210.0);
                let any = !self.sel.is_empty();
                self.item(ui, "Bring to front", "Ctrl+Shift+]", any, Front);
                self.item(ui, "Bring forward", "Ctrl+]", any, Forward);
                self.item(ui, "Send backward", "Ctrl+[", any, Backward);
                self.item(ui, "Send to back", "Ctrl+Shift+[", any, Back);
                ui.separator();
                for (n, c) in [("Align left", AlignLeft), ("Align centre", AlignCenter), ("Align right", AlignRight), ("Align top", AlignTop), ("Align middle", AlignMiddle), ("Align bottom", AlignBottom)] {
                    self.item(ui, n, "", any, c);
                }
                self.item(ui, "Distribute horizontally", "", self.sel.len() > 2, SpreadH);
                self.item(ui, "Distribute vertically", "", self.sel.len() > 2, SpreadV);
                ui.separator();
                self.item(ui, "Group", "Ctrl+G", self.sel.len() > 1, Group);
                self.item(ui, "Ungroup", "Ctrl+Shift+G", any, Ungroup);
                self.item(ui, "Lock or unlock", "", any, Lock);
            });
            ui.menu_button("View", |ui| {
                ui.set_min_width(200.0);
                self.item(ui, "Slide sorter", "", true, Sorter);
                let before = self.settings.clone();
                ui.checkbox(&mut self.settings.notes, "Speaker notes");
                ui.checkbox(&mut self.settings.snap, "Snap to objects");
                ui.checkbox(&mut self.settings.grid, "Grid");
                if ui.checkbox(&mut self.settings.dark, "Dark interface").changed() {
                    ui.ctx().set_theme(if self.settings.dark { egui::Theme::Dark } else { egui::Theme::Light });
                }
                let mut on = anim::is_on(ui.ctx());
                if ui.checkbox(&mut on, "Animated interface").changed() {
                    self.animate(ui.ctx(), on);
                }
                if before != self.settings {
                    self.save_settings();
                }
                ui.separator();
                self.item(ui, "Zoom in", "Ctrl++", true, ZoomIn);
                self.item(ui, "Zoom out", "Ctrl+-", true, ZoomOut);
                self.item(ui, "Fit slide", "Ctrl+0", true, ZoomFit);
                self.item(ui, "Actual size", "Ctrl+1", true, Zoom100);
            });
            ui.menu_button("Present", |ui| {
                ui.set_min_width(230.0);
                self.item(ui, "From the beginning", "F5", true, PlayStart);
                self.item(ui, "From this slide", "Shift+F5", true, PlayHere);
                self.item(ui, "Presenter view in this window", "", true, Rehearse);
                ui.separator();
                ui.checkbox(&mut self.doc.repeat, "Repeat until Esc").on_hover_text("Starts again after the last slide. Slides move on by themselves if you set a time under Transition.");
                if ui.checkbox(&mut self.settings.presenter, "Presenter view with two screens").changed() {
                    self.save_settings();
                }
            });
            ui.menu_button("Help", |ui| {
                self.item(ui, "Keyboard shortcuts", "F1", true, Shortcuts);
                self.item(ui, "About HexaSlides", "", true, About);
            });
        });
    }

    fn layout_menu(&mut self, ui: &mut Ui) {
        for (l, name) in LAYOUTS {
            if ui.button(*name).clicked() {
                ui.close();
                self.new_slide(*l);
            }
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        use Cmd::*;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let ctx = ui.ctx().clone();
            let mut run = None;
            let narrow = hexa_ui::narrow(&ctx);
            let present = |ui: &mut Ui| {
                let b = hexa_ui::primary(ui, &hexa_ui::SLIDES, (glyph(icon::PLAY).size(12.0), "Present"));
                b.on_hover_text("Present from this slide (Shift+F5). F5 starts at the beginning.").clicked()
            };
            if narrow && present(ui) {
                run = Some(PlayHere);
            }
            if tool(ui, icon::SAVE, "Save (Ctrl+S)", false, true) {
                run = Some(Save);
            }
            if tool(ui, icon::UNDO, "Undo (Ctrl+Z)", false, self.can_undo()) {
                run = Some(Undo);
            }
            if tool(ui, icon::REDO, "Redo (Ctrl+Y)", false, self.can_redo()) {
                run = Some(Redo);
            }
            ui.separator();
            if ui.button("New slide").on_hover_text(widgets::keys("New slide (Ctrl+M)")).clicked() {
                run = Some(NewSlide);
            }
            tool_menu(ui, icon::DOWN, "Choose a layout", false, |ui| self.layout_menu(ui));
            ui.separator();
            if tool(ui, icon::SELECT, "Select", self.tool == Tool::Select, true) {
                self.tool = Tool::Select;
            }
            if tool(ui, icon::TEXT, "Text box", self.tool == Tool::Text, true) {
                self.tool = Tool::Text;
            }
            let on = matches!(&self.tool, Tool::Shape(g) if *g != Geom::Line);
            tool_menu(ui, icon::SHAPES, "Shapes", on, |ui| {
                ui.set_width(236.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                    for (g, name, _) in crate::geom::SHAPES {
                        if shape_button(ui, g, name) {
                            self.tool = Tool::Shape(g.clone());
                            ui.close();
                        }
                    }
                });
            });
            if tool(ui, icon::LINE, "Line or arrow", self.tool == Tool::Shape(Geom::Line), true) {
                self.tool = Tool::Shape(Geom::Line);
            }
            if tool(ui, icon::PEN, "Draw freehand", self.tool == Tool::Pen, true) {
                self.tool = if self.tool == Tool::Pen { Tool::Select } else { Tool::Pen };
                self.stop_edit();
                self.sel.clear();
                self.tab = super::Tab::Format;
            }
            if tool(ui, icon::PICTURE, "Insert picture", false, true) {
                run = Some(InsertImage);
            }
            tool_menu(ui, icon::TABLE, "Insert table", false, |ui| self.table_menu(ui));
            tool_menu(ui, icon::CHART, "Insert chart", false, |ui| {
                for (k, n) in super::inspector::CHARTS {
                    if ui.button(*n).clicked() {
                        ui.close();
                        self.insert_chart(*k);
                    }
                }
            });
            ui.separator();
            let text = self.current_text();
            let has = text.is_some();
            let (s, p) = text.unwrap_or_default();
            for (g, tip, on, c) in [
                (icon::BOLD, "Bold (Ctrl+B)", s.bold, Bold),
                (icon::ITALIC, "Italic (Ctrl+I)", s.italic, Italic),
                (icon::UNDERLINE, "Underline (Ctrl+U)", s.underline, Underline),
                (icon::LEFT, "Align left (Ctrl+L)", p.align == Align::Left, TextLeft),
                (icon::CENTER, "Centre (Ctrl+E)", p.align == Align::Center, TextCenter),
                (icon::RIGHT, "Align right (Ctrl+R)", p.align == Align::Right, TextRight),
                (icon::BULLETS, "Bullets (Ctrl+Shift+L)", matches!(p.list, List::Bullet(_)), Bullets),
            ] {
                if tool(ui, g, tip, on && has, has) {
                    run = Some(c);
                }
            }
            if !narrow {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if present(ui) {
                        run = Some(PlayHere);
                    }
                });
            }
            if let Some(c) = run {
                self.run(c, &ctx);
            }
        });
        ui.add_space(2.0);
    }

    fn table_menu(&mut self, ui: &mut Ui) {
        let (cols, rows, s) = (8, 8, 20.0);
        let (r, resp) = ui.allocate_exact_size(vec2(cols as f32 * s, rows as f32 * s), Sense::click());
        let at = resp.hover_pos().map(|p| (((p.x - r.left()) / s) as usize, ((p.y - r.top()) / s) as usize));
        for y in 0..rows {
            for x in 0..cols {
                let c = Rect::from_min_size(r.min + vec2(x as f32, y as f32) * s, Vec2::splat(s)).shrink(1.5);
                let on = at.is_some_and(|a| x <= a.0 && y <= a.1);
                ui.painter().rect(c, 2.0, if on { MARK.gamma_multiply(0.35) } else { Color32::TRANSPARENT }, Line::new(1.0, Color32::from_gray(160)), egui::StrokeKind::Inside);
            }
        }
        ui.label(at.map_or("Choose a size".into(), |a| format!("{} x {}", a.0 + 1, a.1 + 1)));
        if let (true, Some(a)) = (resp.clicked(), at) {
            ui.close();
            self.insert_table(a.1.min(rows - 1) + 1, a.0.min(cols - 1) + 1);
        }
    }

    // ---------- slides ----------

    /// An up-to-date picture of a slide.
    pub(super) fn thumb(&mut self, ctx: &egui::Context, i: usize, width: u32) -> Option<egui::TextureId> {
        let slide = self.doc.slides[i].clone();
        let look = self.look();
        if let Some(t) = self.thumbs.get(&slide.id) {
            if Arc::ptr_eq(&t.slide, &slide) && t.look == look && t.number == i && t.width == width {
                return Some(t.tex.id());
            }
        }
        let scale = width as f32 / self.doc.width;
        let size = (width, (self.doc.height * scale).round().max(1.0) as u32);
        let mut tex = self.thumbs.remove(&slide.id).map(|t| t.tex);
        let id = self.r.show(ctx, &mut tex, &self.doc, i, size, View { scale, x: 0.0, y: 0.0 }, &Opts::default(), true).ok()?;
        let tex = tex?;
        self.thumbs.insert(slide.id, Thumb { slide, look, width, number: i, tex });
        Some(id)
    }

    /// One slide in the list or sorter. Returns its response and rectangle.
    /// `origin` is where the list begins and `calm` whether all slides were there before.
    fn slide_card(&mut self, ui: &mut Ui, i: usize, w: f32, origin: Pos2, calm: bool) -> (egui::Response, Rect) {
        let h = w * self.doc.height / self.doc.width;
        let gutter = 24.0;
        let (full, _) = ui.allocate_exact_size(vec2(w + gutter, h + 10.0), Sense::hover());
        let r = Rect::from_min_size(full.min + vec2(gutter, 5.0), vec2(w, h));
        let resp = ui.interact(full, ui.scope_id().with(("slide", self.doc.slides[i].id)), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Slide {}", i + 1)));
        // Slides glide to a new place in the list, and new ones grow into it.
        let (ctx, to) = (ui.ctx().clone(), full.min - origin);
        let (glide, born) = self.cards.entry(self.doc.slides[i].id).or_insert_with(|| (anim::Glide::at(to), if calm { f64::NEG_INFINITY } else { ctx.input(|i| i.time) }));
        let shift = glide.go(&ctx, to) - to;
        let grown = anim::since(&ctx, *born, anim::CALM);
        let spot = r;
        let (full, r) = (full.translate(shift), Rect::from_center_size(r.center() + shift, r.size() * (0.8 + 0.2 * grown)));
        if ui.is_rect_visible(full) {
            let px = (w * ui.ctx().pixels_per_point()).round().max(16.0) as u32;
            let p = ui.painter().clone();
            let s = self.doc.slides[i].clone();
            if let Some(t) = self.thumb(ui.ctx(), i, px) {
                let tint = if s.hidden { Color32::from_white_alpha(90) } else { Color32::WHITE }.gamma_multiply(grown);
                p.image(t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
            }
            let on = i == self.cur;
            let (now, over) = (ctx.animate_bool(resp.id.with("on"), on), ctx.animate_bool(resp.id.with("over"), resp.hovered()));
            let color = anim::mix(anim::mix(Color32::from_gray(170), MARK.gamma_multiply(0.5), over), MARK, now);
            let edge = Line::new((1.0 + 0.5 * over).max(1.0 + 1.5 * now), color.gamma_multiply(grown));
            p.rect_stroke(r, 2.0, edge, egui::StrokeKind::Outside);
            let c = if on { ui.visuals().hyperlink_color } else { ui.visuals().weak_text_color() };
            p.text(pos2(full.left() + 10.0, r.top() + 2.0), egui::Align2::CENTER_TOP, i + 1, FontId::proportional(12.0), c);
            let mut y = r.top() + 20.0;
            let mut mark = |t: &str| {
                p.text(pos2(full.left() + 10.0, y), egui::Align2::CENTER_TOP, t, FontId::new(11.0, super::widgets::icons()), c);
                y += 16.0;
            };
            if s.hidden {
                mark(icon::HIDDEN);
            }
            if s.transition.kind != TransKind::None || !s.anims.is_empty() {
                mark(icon::STAR);
            }
        }
        (resp, spot)
    }
    /// Call before showing the cards. Returns whether they should all just be there.
    fn cards_start(&mut self, w: f32) -> bool {
        // At another size, everything has a new place at once.
        if (self.cards_width - w).abs() > 0.1 {
            self.cards_width = w;
            self.cards.clear();
        }
        let calm = self.cards.is_empty();
        let ids: std::collections::HashSet<Id> = self.doc.slides.iter().map(|s| s.id).collect();
        self.cards.retain(|id, _| ids.contains(id));
        calm
    }
    /// The slide being dragged, next to the pointer.
    fn carried(&mut self, ui: &Ui, i: usize, w: f32, p: Pos2) {
        let px = (w * ui.ctx().pixels_per_point()).round().max(16.0) as u32;
        let Some(t) = self.thumb(ui.ctx(), i, px) else { return };
        let r = Rect::from_min_size(p + vec2(12.0, 8.0), vec2(w, w * self.doc.height / self.doc.width) * 0.55);
        ui.painter().rect_filled(r.translate(vec2(0.0, 3.0)).expand(2.0), 4.0, Color32::from_black_alpha(40));
        ui.painter().image(t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha(225));
    }

    fn card_events(&mut self, ui: &mut Ui, i: usize, resp: &egui::Response) {
        // Switching on press also makes the slide that is about to be dragged the current one.
        if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.any_pressed()) && self.cur != i {
            self.go(i);
            self.scroll_to_cur = false;
        }
        if resp.is_pointer_button_down_on() || resp.clicked() {
            self.stop_edit();
            self.slides_focused = true;
            ui.ctx().memory_mut(|m| m.request_focus(super::canvas::id()));
        }
        resp.context_menu(|ui| {
            use Cmd::*;
            self.item(ui, "New slide", "Ctrl+M", true, NewSlide);
            ui.menu_button("New with layout", |ui| self.layout_menu(ui));
            self.item(ui, "Duplicate", "", true, DuplicateSlide);
            self.item(ui, "Delete", "", true, DeleteSlide);
            self.item(ui, if self.slide().hidden { "Show in presentation" } else { "Hide in presentation" }, "", true, HideSlide);
            ui.separator();
            self.item(ui, "Present from here", "Shift+F5", true, PlayHere);
        });
    }

    fn slide_keys(&mut self, ui: &Ui, across: usize) {
        if !self.slides_focused || self.typing_elsewhere(ui.ctx()) || self.dialog.is_some() {
            return;
        }
        let keys: Vec<egui::Key> = ui.input(|i| i.events.iter().filter_map(|e| match e { egui::Event::Key { key, pressed: true, .. } => Some(*key), _ => None }).collect());
        for k in keys {
            let to = match k {
                egui::Key::ArrowUp => self.cur.saturating_sub(across),
                egui::Key::ArrowDown => self.cur + across,
                egui::Key::ArrowLeft | egui::Key::PageUp => self.cur.saturating_sub(1),
                egui::Key::ArrowRight | egui::Key::PageDown => self.cur + 1,
                egui::Key::Home => 0,
                egui::Key::End => usize::MAX,
                egui::Key::Delete | egui::Key::Backspace => {
                    self.run(Cmd::Delete, ui.ctx());
                    continue;
                }
                egui::Key::Enter => {
                    if self.sorter {
                        self.sorter = false;
                    } else {
                        self.run(Cmd::NewSlide, ui.ctx());
                    }
                    self.slides_focused = false;
                    continue;
                }
                egui::Key::Escape if self.sorter => {
                    self.sorter = false;
                    self.slides_focused = false;
                    continue;
                }
                _ => continue,
            };
            self.go(to.min(self.doc.slides.len() - 1));
        }
    }

    fn slide_list(&mut self, ui: &mut Ui) {
        self.slide_keys(ui, 1);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let w = ui.available_width() - 34.0;
            ui.spacing_mut().item_spacing.y = 2.0;
            let mut rects = vec![];
            let mut dropped = None;
            let (calm, origin) = (self.cards_start(w), ui.min_rect().min);
            for i in 0..self.doc.slides.len() {
                let (resp, r) = self.slide_card(ui, i, w, origin, calm);
                if i == self.cur && self.scroll_to_cur {
                    resp.scroll_to_me(None);
                    self.scroll_to_cur = false;
                }
                self.card_events(ui, i, &resp);
                if resp.dragged() || resp.drag_stopped() {
                    dropped = Some((i, resp.drag_stopped()));
                }
                rects.push(r);
            }
            if let (Some((from, done)), Some(p)) = (dropped, ui.input(|i| i.pointer.interact_pos())) {
                // The gap the pointer is closest to.
                let gap = rects.iter().filter(|r| r.center().y < p.y).count();
                let y = if gap == 0 { rects[0].top() - 5.0 } else { rects[gap - 1].bottom() + 6.0 };
                let to = if gap > from { gap - 1 } else { gap };
                if done && to != from {
                    self.move_slide(from, to);
                } else if !done && to != from {
                    ui.painter().hline(rects[0].x_range(), y, Line::new(3.0, MARK));
                }
                if !done {
                    self.carried(ui, from, w, p);
                }
            }
        });
    }

    fn sorter_view(&mut self, ui: &mut Ui) {
        let w = 230.0;
        let across = ((ui.available_width() / (w + 34.0)) as usize).max(1);
        self.slide_keys(ui, across);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut rects: Vec<Rect> = vec![];
            let mut dropped = None;
            let n = self.doc.slides.len();
            let (calm, origin) = (self.cards_start(w), ui.min_rect().min);
            for start in (0..n).step_by(across) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for i in start..(start + across).min(n) {
                        let (resp, r) = self.slide_card(ui, i, w, origin, calm);
                        self.card_events(ui, i, &resp);
                        if resp.double_clicked() {
                            self.sorter = false;
                            self.slides_focused = false;
                        }
                        if resp.dragged() || resp.drag_stopped() {
                            dropped = Some((i, resp.drag_stopped()));
                        }
                        rects.push(r);
                    }
                });
            }
            if let (Some((from, done)), Some(p)) = (dropped, ui.input(|i| i.pointer.interact_pos())) {
                let gap = rects.iter().filter(|r| r.bottom() + 8.0 < p.y || (r.top() - 8.0 < p.y && r.center().x < p.x)).count();
                let to = if gap > from { gap - 1 } else { gap };
                if done && to != from {
                    self.move_slide(from, to);
                } else if !done && to != from {
                    let (x, r) = if gap < rects.len() { (rects[gap].left() - 8.0, rects[gap]) } else { (rects[gap - 1].right() + 8.0, rects[gap - 1]) };
                    ui.painter().vline(x, r.y_range(), Line::new(3.0, MARK));
                }
                if !done {
                    self.carried(ui, from, w, p);
                }
            }
        });
    }

    fn notes(&mut self, ui: &mut Ui) {
        let mut t = self.slide().notes.clone();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let e = egui::TextEdit::multiline(&mut t).id_salt(("notes", self.slide().id)).hint_text("Speaker notes").frame(egui::Frame::NONE).desired_width(f32::INFINITY);
            if ui.add_sized(ui.available_size(), e).named("Speaker notes").changed() {
                self.slide_mut().notes = t;
                self.merge_now = Some(2);
            }
        });
    }

    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("Slide {} of {}", self.cur + 1, self.doc.slides.len()));
            if self.slide().hidden {
                ui.weak("(hidden)");
            }
            let now = ui.input(|i| i.time);
            if let Some((t, at)) = &self.toast {
                if now - at < 5.0 {
                    let left = 5.0 - (now - at) as f32;
                    let mut shown = anim::since(ui.ctx(), *at, anim::CALM);
                    if anim::is_on(ui.ctx()) && left < 0.4 {
                        shown = left / 0.4;
                        ui.ctx().request_repaint();
                    }
                    ui.separator();
                    ui.label(RichText::new(t).color(ui.visuals().hyperlink_color.gamma_multiply(shown)));
                    ui.ctx().request_repaint_after_secs((left - 0.4).max(0.02));
                } else {
                    self.toast = None;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ctx = ui.ctx().clone();
                if tool(ui, icon::FIT, "Fit slide in window (Ctrl+0)", self.zoom.is_none(), true) {
                    self.run(Cmd::ZoomFit, &ctx);
                }
                let mut z = self.zoom_level(ctx.pixels_per_point()) * 100.0;
                if ui.add(egui::Slider::new(&mut z, 10.0..=400.0).logarithmic(true).show_value(false)).named("Zoom").changed() {
                    self.zoom = Some(z / 75.0);
                }
                ui.label(format!("{z:.0}%"));
                ui.separator();
                if tool(ui, icon::GRID, "Slide sorter", self.sorter, true) {
                    self.run(Cmd::Sorter, &ctx);
                }
                if ui.selectable_label(self.settings.notes, "Notes").clicked() {
                    self.settings.notes ^= true;
                    self.save_settings();
                }
            });
        });
    }

    fn find_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Find");
            let r = ui.add(egui::TextEdit::singleline(&mut self.find.needle).id_salt("needle").desired_width(180.0)).named("Find");
            if std::mem::take(&mut self.find.focus) {
                r.request_focus();
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if r.changed() {
                self.find.note.clear();
            }
            let on = !self.find.needle.is_empty();
            let prev = tool(ui, icon::UP, "Previous", false, on);
            let next = tool(ui, icon::DOWN, "Next", false, on);
            if on && (prev || next || enter) {
                self.find_next(prev || (enter && ui.input(|i| i.modifiers.shift)));
                if enter {
                    r.request_focus();
                }
            }
            ui.checkbox(&mut self.find.case, "Match case");
            ui.separator();
            ui.label("Replace with");
            ui.add(egui::TextEdit::singleline(&mut self.find.with).id_salt("with").desired_width(160.0)).named("Replace with");
            if ui.add_enabled(on, egui::Button::new("Replace")).clicked() {
                self.replace(false);
            }
            if ui.add_enabled(on, egui::Button::new("Replace all")).clicked() {
                self.replace(true);
            }
            ui.weak(&self.find.note);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tool(ui, icon::CLOSE, "Close", false, true) || ui.input(|i| i.key_pressed(egui::Key::Escape)) && self.edit.is_none() {
                    self.find.open = false;
                }
            });
        });
    }

    // ---------- dialogs ----------

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let id = egui::Id::unique("dialog");
        let seen = anim::changed(ctx, id.with("open"), self.dialog.is_some(), anim::CALM);
        let Some(d) = self.dialog.clone() else {
            if seen < 1.0 {
                let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, id.with("shade")));
                p.rect_filled(ctx.content_rect(), 0.0, Color32::from_black_alpha((100.0 * (1.0 - seen)) as u8));
            }
            return;
        };
        // Rises a little while it fades in.
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 16.0 * (1.0 - seen)));
        let r = egui::Modal::new(id).area(area).show(ctx, |ui| {
            ui.set_max_width(hexa_ui::fit(ui.ctx(), 480.0));
            match &d {
                Dialog::Unsaved(after) => {
                    ui.heading("Save your changes?");
                    ui.label("This presentation has changes that have not been saved.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if hexa_ui::primary(ui, &hexa_ui::SLIDES, "Save").clicked() {
                            self.dialog = None;
                            if self.save(false) {
                                self.perform(ctx, after.clone());
                            }
                        }
                        if ui.button("Don't save").clicked() {
                            self.dialog = None;
                            self.perform(ctx, after.clone());
                        }
                        if ui.button("Cancel").clicked() {
                            self.dialog = None;
                        }
                    });
                }
                Dialog::Recover(files) => {
                    ui.heading("Recover unsaved work?");
                    ui.label(if WEB { "Your last presentation was closed before it was saved. This browser kept a copy." } else { "HexaSlides did not close properly last time. An automatic copy of your work was kept." });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if hexa_ui::primary(ui, &hexa_ui::SLIDES, "Recover").clicked() {
                            self.dialog = None;
                            self.recover(files);
                        }
                        if ui.button("Discard").clicked() {
                            self.dialog = None;
                            files.iter().for_each(|f| crate::storage::Recovery::discard(f));
                        }
                    });
                }
                #[cfg(target_arch = "wasm32")]
                Dialog::SaveAs(name) => self.save_as(ui, name),
                Dialog::Error(e) => {
                    ui.heading("Something went wrong");
                    ui.label(e);
                    ui.add_space(8.0);
                    if hexa_ui::primary(ui, &hexa_ui::SLIDES, "OK").clicked() {
                        self.dialog = None;
                    }
                }
                Dialog::Shortcuts => {
                    ui.heading("Keyboard shortcuts");
                    egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                        egui::Grid::new("keys").num_columns(2).spacing(vec2(24.0, 6.0)).show(ui, |ui| {
                            for (k, what) in SHORTCUTS {
                                ui.strong(widgets::keys(k));
                                ui.label(*what);
                                ui.end_row();
                            }
                        });
                    });
                    if ui.button("Close").clicked() {
                        self.dialog = None;
                    }
                }
                Dialog::About => {
                    ui.heading("HexaSlides");
                    ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                    ui.label("A presentation editor written in Rust.");
                    if !self.graphics.is_empty() {
                        ui.label(format!("Graphics: {}", self.graphics));
                    }
                    ui.add_space(8.0);
                    if ui.button("Close").clicked() {
                        self.dialog = None;
                    }
                }
            }
        });
        // Clicking outside must not decide what happens to someone's work.
        if r.should_close() && !matches!(d, Dialog::Recover(_)) && self.dialog.as_ref() == Some(&d) {
            self.dialog = None;
        }
    }

    /// Opens recovered files: the first as the document, the slides of others after it.
    fn recover(&mut self, files: &[std::path::PathBuf]) {
        let mut good: Vec<Document> = vec![];
        for f in files {
            match crate::storage::load(f) {
                Ok(d) => good.push(d),
                Err(e) => self.dialog = Some(Dialog::Error(e)),
            }
        }
        if good.is_empty() {
            return;
        }
        let first = good.remove(0);
        self.replace_doc(first, None);
        for d in &good {
            self.go(usize::MAX);
            self.insert_slides_from(d);
        }
        self.go(0);
        // It exists nowhere else, so it counts as unsaved until the user saves it.
        self.saved = Document::default();
        self.dirty = true;
        if let Some(r) = &self.recovery {
            r.write(&self.doc);
        }
        if self.dialog.is_none() {
            files.iter().for_each(|f| crate::storage::Recovery::discard(f));
        }
    }
}

/// A button showing the shape itself.
fn shape_button(ui: &mut Ui, g: &Geom, name: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let v = ui.style().interact(&resp);
    if resp.hovered() {
        ui.painter().rect_filled(r, 4.0, v.weak_bg_fill);
    }
    let b = r.shrink(6.0);
    let mut lines: Vec<Vec<egui::Pos2>> = vec![];
    let at = |x: f32, y: f32| b.min + vec2(x, y);
    for c in crate::geom::path(g, None, b.width(), b.height()) {
        match c {
            PathCmd::M(x, y) => lines.push(vec![at(x, y)]),
            PathCmd::L(x, y) => lines.last_mut().unwrap().push(at(x, y)),
            PathCmd::C(ax, ay, bx, by, x, y) => {
                let l = lines.last_mut().unwrap();
                let s = *l.last().unwrap();
                let q = egui::epaint::CubicBezierShape::from_points_stroke([s, at(ax, ay), at(bx, by), at(x, y)], false, Color32::TRANSPARENT, Line::NONE);
                l.extend(q.flatten(Some(0.2)).into_iter().skip(1));
            }
            PathCmd::Z => {
                let l = lines.last_mut().unwrap();
                l.push(l[0]);
            }
        }
    }
    for l in lines {
        ui.painter().line(l, Line::new(1.3, v.fg_stroke.color));
    }
    resp.on_hover_text(name).clicked()
}
