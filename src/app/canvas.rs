//! The editing area: draws the slide and handles selecting, dragging, drawing and typing.
use super::show::blend;
use super::widgets::MARK;
use super::{App, Cmd, Look, Tab, TextEdit, anim};
use crate::geom;
use crate::model::*;
use crate::motion;
use crate::render::{LaidText, Mods, Opts, Shown, View};
use crate::textedit::{self, Pos};
use eframe::egui::{self, Color32, CursorIcon, Event, Key, Pos2, Rect, Sense, Stroke as Line, TextureId, Ui, Vec2, pos2, vec2};
use std::sync::Arc;

pub fn id() -> egui::Id {
    egui::Id::unique("canvas")
}

#[derive(Clone, PartialEq, Debug)]
pub enum Tool {
    Select,
    Text,
    Shape(Geom),
    Pen,
}

type P = (f32, f32);

#[derive(Clone, Debug)]
pub enum Drag {
    /// Pressed on an element; becomes a move once the pointer travels.
    Move { start: P, orig: Vec<Element>, moved: bool, was_selected: bool, copy: bool, hit: Id },
    /// Handle position as (-1..1, -1..1) from the centre, and the elements as they were.
    Resize { start: P, handle: (i8, i8), orig: Vec<Element>, bounds: [f32; 4] },
    Rotate { center: P, start: f32, orig: Vec<Element> },
    LineEnd { first: bool, orig: Element },
    Marquee { start: P, now: P, base: Vec<Id> },
    Create { start: P, now: P },
    Pen(Vec<P>),
    Text,
    Column { index: usize, start: f32, orig: Element },
    Row { index: usize, start: f32, orig: Element },
    Pan(Vec2),
    /// The end of a motion path; the number is the animation's.
    Path(usize),
}

/// The view on its way from an earlier zoom to the one that was asked for.
pub struct Flight {
    k: f32,
    pan: Vec2,
    start: f64,
    /// From 0 to 1.
    done: f32,
}

/// Plays motion on the slide being edited.
pub struct Preview {
    /// The slide with the animations to play.
    slide: Slide,
    start: f64,
    transition: Transition,
    /// Pictures of the slides before and after, for the transition.
    old: Option<Shown>,
    new: Option<Shown>,
}
/// Rest between the clicks of a preview, in seconds.
const PAUSE: f32 = 0.35;

#[derive(Default)]
pub struct Cache {
    key: Option<Key_>,
    tex: Option<Shown>,
    guides: Vec<(bool, f32)>,
    map: Option<Map>,
    center: Pos2,
}
struct Key_ {
    slide: Arc<Slide>,
    look: Look,
    view: View,
    px: (u32, u32),
    number: usize,
    editing: Option<(Id, Option<(usize, usize)>)>,
}

/// Converts between slide points and screen points.
#[derive(Clone, Copy)]
struct Map {
    origin: Pos2,
    k: f32,
}
impl Map {
    fn to(&self, p: P) -> Pos2 {
        self.origin + vec2(p.0, p.1) * self.k
    }
    fn from(&self, p: Pos2) -> P {
        let v = (p - self.origin) / self.k;
        (v.x, v.y)
    }
}

const HANDLES: [(i8, i8); 8] = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
const MIN: f32 = 4.0;

fn handle_pos(e: &Element, h: (i8, i8)) -> P {
    e.to_slide((e.w * (h.0 as f32 + 1.0) / 2.0, e.h * (h.1 as f32 + 1.0) / 2.0))
}
/// End points of a line element.
pub fn line_ends(e: &Element) -> (P, P) {
    let f = |x: f32, y: f32| e.to_slide((if e.flip_h { e.w - x } else { x }, if e.flip_v { e.h - y } else { y }));
    (f(0.0, 0.0), f(e.w, e.h))
}
pub fn set_line(e: &mut Element, a: P, b: P) {
    (e.x, e.y) = (a.0.min(b.0), a.1.min(b.1));
    (e.w, e.h) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
    (e.flip_h, e.flip_v, e.rot) = (b.0 < a.0, b.1 < a.1, 0.0);
}
/// Turns `p` around `a` so that the angle is a multiple of 45 degrees.
fn snap_angle(a: P, p: P) -> P {
    let (dx, dy) = (p.0 - a.0, p.1 - a.1);
    let step = std::f32::consts::FRAC_PI_4;
    let t = (dy.atan2(dx) / step).round() * step;
    let r = dx * t.cos() + dy * t.sin();
    (a.0 + r * t.cos(), a.1 + r * t.sin())
}

impl App {
    /// Where a point of the slide is on screen.
    pub fn on_screen(&self, p: P) -> Pos2 {
        self.canvas.map.map_or(Pos2::ZERO, |m| m.to(p))
    }
    fn map(&self, rect: Rect) -> Map {
        let fit = ((rect.width() - 56.0) / self.doc.width).min((rect.height() - 56.0) / self.doc.height).max(0.05);
        let (mut k, mut pan) = (self.zoom.unwrap_or(fit), self.pan);
        if let Some(f) = &self.flight {
            k = f.k * (k / f.k).powf(f.done);
            pan = f.pan + (pan - f.pan) * f.done;
        }
        let c = rect.center() + pan;
        Map { origin: c - vec2(self.doc.width, self.doc.height) * k / 2.0, k }
    }
    /// Makes the next change of the zoom a smooth one.
    pub(super) fn fly(&mut self, ctx: &egui::Context) {
        let Some(m) = self.canvas.map.filter(|_| anim::is_on(ctx)) else { return };
        let pan = m.origin + vec2(self.doc.width, self.doc.height) * m.k / 2.0 - self.canvas.center;
        self.flight = Some(Flight { k: m.k, pan, start: ctx.input(|i| i.time), done: 0.0 });
    }
    pub(super) fn zoom_by(&mut self, f: f32) {
        let now = self.zoom.unwrap_or(self.canvas.map.map_or(1.0, |m| m.k));
        self.zoom = Some((now * f).clamp(0.1, 8.0));
    }
    /// Zoom relative to physical size, for the status bar.
    pub(super) fn zoom_level(&self, ppp: f32) -> f32 {
        self.zoom.unwrap_or(self.canvas.key.as_ref().map_or(1.0, |k| k.view.scale / ppp)) * 0.75
    }

    pub(super) fn canvas(&mut self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let resp = ui.interact(rect, id(), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, "Slide"));
        let ctx = ui.ctx().clone();
        self.canvas.center = rect.center();
        // The pointer needs a view that stands still.
        let busy = ui.input(|i| i.pointer.any_down() || i.zoom_delta() != 1.0 || i.smooth_scroll_delta() != Vec2::ZERO);
        if let Some(f) = &mut self.flight {
            f.done = anim::since(&ctx, f.start, anim::CALM);
        }
        self.flight = self.flight.take().filter(|f| f.done < 1.0 && !busy);
        let mut map = self.map(rect);

        if resp.contains_pointer() && self.flight.is_none() {
            if let Some(t) = ui.input(|i| i.multi_touch()) {
                // Two fingers move and zoom the view.
                self.zoom = Some(map.k);
                self.pan += t.translation_delta;
                map = self.map(rect);
            }
            let (zoom, scroll, at) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), i.pointer.hover_pos()));
            if zoom != 1.0 {
                if let Some(at) = at {
                    // Keep the point under the pointer still.
                    let p = map.from(at);
                    self.zoom = Some((map.k * zoom).clamp(0.1, 8.0));
                    map = self.map(rect);
                    self.pan += at - map.to(p);
                }
            } else if self.zoom.is_some() && scroll != Vec2::ZERO {
                self.pan += scroll;
            }
            let lim = vec2(self.doc.width, self.doc.height) * map.k / 2.0 + rect.size() / 2.0 - Vec2::splat(60.0);
            self.pan = self.pan.clamp(-lim, lim);
            map = self.map(rect);
        }

        // Going on with the work ends a preview.
        if self.preview.is_some() && (self.edit.is_some() || resp.is_pointer_button_down_on() || ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. })))) {
            self.preview = None;
        }
        self.pointer(ui, &resp, map);
        if self.typing_elsewhere(&ctx) {
            // A dialog or side panel field has the keyboard.
        } else if self.edit.is_some() {
            self.edit_keys(&ctx);
        } else if !self.slides_focused {
            self.object_keys(&ctx);
        }
        if self.edit.is_some() && !self.typing_elsewhere(&ctx) {
            ctx.memory_mut(|m| {
                m.request_focus(id());
                m.set_focus_lock_filter(id(), egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true });
            });
        }

        self.canvas.map = Some(map);
        self.paint(ui, rect, map);
        self.context_menu(&resp, map);
    }

    // ---------- drawing ----------

    fn paint(&mut self, ui: &mut Ui, rect: Rect, map: Map) {
        let p = ui.painter().with_clip_rect(rect);
        let dark = ui.visuals().dark_mode;
        p.rect_filled(rect, 0.0, Color32::from_gray(if dark { 0x1B } else { 0xE4 }));
        let page = Rect::from_min_size(map.origin, vec2(self.doc.width, self.doc.height) * map.k);
        p.rect_filled(page.translate(vec2(0.0, 2.0)).expand(2.0), 3.0, Color32::from_black_alpha(28));

        let ppp = ui.ctx().pixels_per_point();
        let px = ((rect.width() * ppp).round().max(1.0) as u32, (rect.height() * ppp).round().max(1.0) as u32);
        let o = (map.origin - rect.min) * ppp;
        let view = View { scale: map.k * ppp, x: o.x, y: o.y };
        let editing = self.edit.as_ref().map(|e| (e.id, e.cell));
        let slide = &self.doc.slides[self.cur];
        let look = self.look();
        let fresh = self.canvas.key.as_ref().is_some_and(|k| {
            Arc::ptr_eq(&k.slide, slide) && k.look == look && k.view == view && k.px == px && k.editing == editing && k.number == self.cur
        });
        if self.paint_preview(ui, &p, rect, page, view, px) {
            return;
        }
        if !fresh {
            let slide = self.doc.slides[self.cur].clone();
            match self.r.show(ui.ctx(), &mut self.canvas.tex, &self.doc, self.cur, px, view, &Opts { prompts: true, mods: None, editing }, false) {
                Ok(_) => self.canvas.key = Some(Key_ { slide, look, view, px, number: self.cur, editing }),
                Err(_) => {
                    // The graphics device can disappear, for example after a driver update.
                    self.r.recover();
                    ui.ctx().request_repaint();
                }
            }
        }
        if let Some(t) = &self.canvas.tex {
            p.image(t.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        if self.settings.grid {
            let step = 24.0 * map.k;
            let line = Line::new(0.5, Color32::from_rgba_unmultiplied(110, 130, 170, 70));
            let gp = p.with_clip_rect(rect.intersect(page));
            (1..(self.doc.width / 24.0) as i32 + 1).for_each(|i| { gp.vline(page.left() + i as f32 * step, page.y_range(), line); });
            (1..(self.doc.height / 24.0) as i32 + 1).for_each(|i| { gp.hline(page.x_range(), page.top() + i as f32 * step, line); });
        }
        self.overlay(ui, &p, map);
    }

    /// Plays what is animated on this slide: everything, or only the given animations.
    pub(super) fn start_preview(&mut self, ctx: &egui::Context, anims: Option<Vec<Anim>>, transition: bool) {
        self.stop_edit();
        let mut slide = self.slide().clone();
        let mut tr = std::mem::take(&mut slide.transition);
        if !transition || self.cur == 0 {
            tr.kind = TransKind::None;
        }
        if let Some(a) = anims {
            slide.anims = a;
        }
        self.preview = Some(Preview { slide, start: ctx.input(|i| i.time), transition: tr, old: None, new: None });
        ctx.request_repaint();
    }
    pub fn is_previewing(&self) -> bool {
        self.preview.is_some()
    }

    /// Paints the current moment of a preview. Returns whether there is one.
    fn paint_preview(&mut self, ui: &Ui, p: &egui::Painter, rect: Rect, page: Rect, view: View, px: (u32, u32)) -> bool {
        let Some(mut v) = self.preview.take() else { return false };
        let ctx = ui.ctx().clone();
        if v.slide.id != self.slide().id {
            return false;
        }
        let mut t = (ctx.input(|i| i.time) - v.start) as f32;
        let dur = if v.transition.kind == TransKind::None { 0.0 } else { v.transition.dur };
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // The canvas is drawn anew once this is over.
        self.canvas.key = None;
        let mut drawn = Ok(TextureId::default());
        if t < dur {
            let f = t / dur;
            let ppp = ctx.pixels_per_point();
            let size = ((page.width() * ppp).round().clamp(1.0, 8192.0) as u32, (page.height() * ppp).round().clamp(1.0, 8192.0) as u32);
            let whole = View { scale: size.0 as f32 / self.doc.width, x: 0.0, y: 0.0 };
            let morph = v.transition.kind == TransKind::Morph;
            if v.old.is_none() {
                let mods = motion::state(&self.doc, &self.doc.slides[self.cur - 1], usize::MAX - 1, 0.0);
                drawn = self.r.show(&ctx, &mut v.old, &self.doc, self.cur - 1, size, whole, &Opts { mods: Some(&mods), ..Default::default() }, true);
            }
            if morph {
                let mut doc = self.doc.clone();
                let (s, mods) = motion::morph(&doc, &self.doc.slides[self.cur - 1], &v.slide, f);
                doc.slides[self.cur] = Arc::new(s);
                drawn = drawn.and(self.r.show(&ctx, &mut v.new, &doc, self.cur, size, whole, &Opts { mods: Some(&mods), ..Default::default() }, true));
            } else if v.new.is_none() {
                let mods = motion::state(&self.doc, &v.slide, 0, -1.0);
                drawn = drawn.and(self.r.show(&ctx, &mut v.new, &self.doc, self.cur, size, whole, &Opts { mods: Some(&mods), ..Default::default() }, true));
            }
            if let (Some(a), Some(b)) = (&v.old, &v.new) {
                blend(&p.with_clip_rect(page.intersect(p.clip_rect())), page, a.id(), b.id(), &v.transition, f);
            }
        } else {
            t -= dur;
            // One click after the other.
            let steps = v.slide.steps();
            let mut step = 0;
            while step + 1 < steps.len() && t >= motion::length(&v.slide, step) + if steps[step].is_empty() { 0.0 } else { PAUSE } {
                t -= motion::length(&v.slide, step) + if steps[step].is_empty() { 0.0 } else { PAUSE };
                step += 1;
            }
            if step + 1 == steps.len() && t > motion::length(&v.slide, step) + if v.slide.anims.is_empty() { 0.0 } else { PAUSE * 2.0 } {
                ctx.request_repaint();
                return false;
            }
            let mods: Mods = motion::state(&self.doc, &v.slide, step, t);
            drawn = self.r.show(&ctx, &mut self.canvas.tex, &self.doc, self.cur, px, view, &Opts { prompts: true, mods: Some(&mods), editing: None }, false);
            if let Some(t) = &self.canvas.tex {
                p.image(t.id(), rect, whole, Color32::WHITE);
            }
        }
        if drawn.is_err() {
            self.r.recover();
            return false;
        }
        self.preview = Some(v);
        ctx.request_repaint();
        true
    }

    /// Motion paths of the selected elements: animation, start and end.
    fn paths(&self) -> Vec<(usize, P, P)> {
        if self.tab != Tab::Motion || self.edit.is_some() || self.tool != Tool::Select {
            return vec![];
        }
        // Paths of one element follow each other.
        let mut from: std::collections::HashMap<(Id, Option<usize>), P> = Default::default();
        let mut out = vec![];
        for (i, a) in self.slide().anims.iter().enumerate().filter(|(_, a)| a.effect.class() == Class::Path && self.sel.contains(&a.target)) {
            let Some(e) = self.el(a.target) else { continue };
            let o = from.entry((a.target, a.para)).or_insert(e.center());
            let z = (o.0 + a.by.0, o.1 + a.by.1);
            out.push((i, *o, z));
            if a.effect == Effect::Move {
                *o = z;
            }
        }
        out
    }

    fn overlay(&mut self, ui: &Ui, p: &egui::Painter, map: Map) {
        let slide = self.slide();
        let corners = |e: &Element| -> Vec<Pos2> { [(-1, -1), (1, -1), (1, 1), (-1, 1)].iter().map(|h| map.to(handle_pos(e, *h))).collect() };
        for e in slide.elements.iter().filter(|e| e.is_prompt()) {
            let mut c = corners(e);
            c.push(c[0]);
            p.extend(egui::Shape::dashed_line(&c, Line::new(1.0, Color32::from_gray(150)), 4.0, 3.0));
        }
        let sel: Vec<&Element> = self.selected().collect();
        let one = sel.len() == 1;
        for e in &sel {
            let locked = Color32::from_gray(140);
            let line = Line::new(1.5, if e.locked { locked } else { MARK });
            if !(e.is_line() && one) {
                p.add(egui::Shape::closed_line(corners(e), line));
            }
        }
        // Handles grow out of what was just selected.
        let new = anim::changed(ui.ctx(), egui::Id::unique("handles"), &self.sel, anim::QUICK);
        let dot = |at: Pos2, round: bool| {
            let r = Rect::from_center_size(at, Vec2::splat(8.0 * new));
            p.rect(r, if round { 4.0 } else { 1.5 }, Color32::WHITE, Line::new(1.5 * new, MARK), egui::StrokeKind::Middle);
        };
        if self.edit.is_none() && self.tool == Tool::Select {
            if let [e] = sel.as_slice() {
                if e.is_line() && !e.locked {
                    let (a, b) = line_ends(e);
                    dot(map.to(a), true);
                    dot(map.to(b), true);
                } else if !e.locked {
                    let top = map.to(handle_pos(e, (0, -1)));
                    let knob = self.rotate_knob(e, map);
                    p.line_segment([top, knob], Line::new(1.0, MARK));
                    HANDLES.iter().for_each(|h| dot(map.to(handle_pos(e, *h)), false));
                    dot(knob, true);
                }
            } else if let Some(b) = Self::bounds(sel.iter().copied()) {
                let r = Rect::from_two_pos(map.to((b[0], b[1])), map.to((b[2], b[3])));
                p.rect_stroke(r, 0.0, Line::new(1.0, MARK.gamma_multiply(0.6)), egui::StrokeKind::Middle);
                HANDLES.iter().for_each(|h| dot(multi_handle(r, *h), false));
            }
        }
        for (i, a, z) in self.paths() {
            let green = Color32::from_rgb(20, 150, 90);
            let (a, z) = (map.to(a), map.to(z));
            let line = if self.slide().anims[i].effect == Effect::Circle {
                (0..=48).map(|n| a + (z - a) / 2.0 - egui::emath::Rot2::from_angle(n as f32 / 48.0 * std::f32::consts::TAU) * ((z - a) / 2.0)).collect()
            } else {
                vec![a, z]
            };
            p.extend(egui::Shape::dashed_line(&line, Line::new(2.0, green), 7.0, 4.0));
            p.circle_filled(a, 3.5, green);
            p.circle(z, 6.0, Color32::WHITE, Line::new(2.0, green));
        }
        for (vertical, at) in &self.canvas.guides {
            let line = Line::new(1.0, Color32::from_rgb(235, 60, 140));
            if *vertical {
                p.vline(map.to((*at, 0.0)).x, p.clip_rect().y_range(), line);
            } else {
                p.hline(p.clip_rect().x_range(), map.to((0.0, *at)).y, line);
            }
        }
        match &self.drag {
            Some(Drag::Marquee { start, now, .. }) => {
                let r = Rect::from_two_pos(map.to(*start), map.to(*now));
                p.rect(r, 0.0, MARK.gamma_multiply(0.12), Line::new(1.0, MARK), egui::StrokeKind::Middle);
            }
            Some(Drag::Create { start, now }) => {
                if self.tool == Tool::Shape(Geom::Line) {
                    p.line_segment([map.to(*start), map.to(*now)], Line::new(1.5, MARK));
                } else {
                    p.rect_stroke(Rect::from_two_pos(map.to(*start), map.to(*now)), 0.0, Line::new(1.5, MARK), egui::StrokeKind::Middle);
                }
            }
            Some(Drag::Pen(v)) => {
                let c = super::widgets::c32(self.pen.color.unwrap_or(Color::theme(TX)), &self.doc.theme);
                p.line(v.iter().map(|q| map.to(*q)).collect(), Line::new(self.pen.width * map.k, c));
            }
            _ => {}
        }
        self.text_overlay(ui, p, map);
    }

    fn rotate_knob(&self, e: &Element, map: Map) -> Pos2 {
        let top = map.to(handle_pos(e, (0, -1)));
        let (dx, dy) = rotate((0.0, -24.0), e.rot);
        top + vec2(dx, dy)
    }

    /// Selection and caret of the text being edited.
    fn text_overlay(&mut self, ui: &Ui, p: &egui::Painter, map: Map) {
        let Some(ed) = &self.edit else { return };
        let Some(e) = self.el(ed.id) else { return };
        let Some((laid, o)) = self.laid(ed.id, ed.cell) else { return };
        let quad = |r: [f32; 4]| -> Vec<Pos2> {
            let (x, y) = (r[0] + o.0, r[1] + o.1);
            [(x, y), (x + r[2], y), (x + r[2], y + r[3]), (x, y + r[3])].iter().map(|q| map.to(e.to_slide(*q))).collect()
        };
        if let Some((_, b)) = self.cell_box(ed.id, ed.cell) {
            let c: Vec<Pos2> = [(b[0], b[1]), (b[0] + b[2], b[1]), (b[0] + b[2], b[1] + b[3]), (b[0], b[1] + b[3])].iter().map(|q| map.to(e.to_slide(*q))).collect();
            p.add(egui::Shape::closed_line(c, Line::new(2.0, MARK)));
        }
        let (a, z) = ed.range();
        for r in laid.rects(a, z) {
            p.add(egui::Shape::convex_polygon(quad(r), Color32::from_rgba_unmultiplied(70, 120, 255, 80), Line::NONE));
        }
        let (x, y, h) = laid.caret(ed.caret);
        let c = quad([x, y, 0.0, h]);
        let t = ui.input(|i| i.time);
        if (t * 1.8) as i64 % 2 == 0 || a != z {
            p.line_segment([c[0], c[3]], Line::new(1.5, ui.visuals().hyperlink_color));
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(280));
        let cursor = Rect::from_two_pos(c[0], c[3]);
        if !ed.preedit.is_empty() {
            // Text still being composed by an input method.
            let g = p.layout_no_wrap(ed.preedit.clone(), egui::FontId::proportional((h * map.k * 0.75).max(8.0)), Color32::BLACK);
            let r = Rect::from_min_size(cursor.min, g.size()).expand(2.0);
            p.rect(r, 2.0, Color32::from_rgb(255, 252, 220), Line::new(1.0, MARK), egui::StrokeKind::Outside);
            p.galley(cursor.min, g, Color32::BLACK);
        }
        let ime = egui::output::IMEOutput { purpose: Default::default(), rect: cursor, cursor_rect: cursor, should_interrupt_composition: false };
        ui.ctx().output_mut(|o| o.ime = Some(ime));
    }

    // ---------- geometry of texts ----------

    fn cell_box(&self, id: Id, cell: Option<(usize, usize)>) -> Option<((usize, usize), [f32; 4])> {
        let Kind::Table(t) = &self.el(id)?.kind else { return None };
        self.r.table_cells(&self.doc, t).into_iter().find(|c| Some(c.0) == cell)
    }
    /// Layout of a text, and its offset within the element.
    pub(super) fn laid(&self, id: Id, cell: Option<(usize, usize)>) -> Option<(LaidText, P)> {
        let e = self.el(id)?;
        match &e.kind {
            Kind::Shape(s) => Some((self.r.lay_shape(&self.doc, &s.text, s, e.w, e.h).ok()?, (0.0, 0.0))),
            Kind::Table(t) => {
                let (c, b) = self.cell_box(id, cell)?;
                let l = self.r.lay_text(&self.doc, &t.cells[c.0][c.1].text, [0.0, 0.0, b[2], b[3]]).ok()?;
                Some((l, (b[0], b[1])))
            }
            _ => None,
        }
    }
    fn text_at(&self, id: Id, cell: Option<(usize, usize)>, p: P) -> Option<Pos> {
        let (l, o) = self.laid(id, cell)?;
        let q = self.el(id)?.to_local(p);
        Some(l.hit(q.0 - o.0, q.1 - o.1))
    }
    fn table_cell_at(&self, id: Id, p: P) -> Option<(usize, usize)> {
        let e = self.el(id)?;
        let Kind::Table(t) = &e.kind else { return None };
        let q = e.to_local(p);
        let hit = |b: &[f32; 4]| q.0 >= b[0] && q.1 >= b[1] && q.0 <= b[0] + b[2] && q.1 <= b[1] + b[3];
        self.r.table_cells(&self.doc, t).into_iter().find(|c| hit(&c.1)).map(|c| c.0)
    }
    /// Topmost unlocked element under a point.
    fn pick(&self, p: P, k: f32) -> Option<Id> {
        self.slide().elements.iter().rev().find(|e| !e.locked && self.r.hit(e, p, 4.0 / k)).map(|e| e.id)
    }

    pub fn begin_edit(&mut self, id: Id, cell: Option<(usize, usize)>, at: Option<P>) {
        let Some(b) = self.el(id).and_then(|e| e.text(cell)) else { return };
        let end = textedit::end(b);
        let caret = at.and_then(|p| self.text_at(id, cell, p)).unwrap_or(end);
        self.sel = vec![id];
        self.tab = Tab::Format;
        self.edit = Some(TextEdit { id, cell, caret, anchor: caret, ..Default::default() });
    }

    // ---------- pointer ----------

    fn pointer(&mut self, ui: &mut Ui, resp: &egui::Response, map: Map) {
        let (pos, pressed, down, released, middle, mods) = ui.input(|i| {
            let p = &i.pointer;
            (p.interact_pos(), p.primary_pressed(), p.primary_down(), p.primary_released(), p.middle_down(), i.modifiers)
        });
        let Some(pos) = pos else { return };
        if ui.input(|i| i.multi_touch()).is_some() {
            self.drag = None;
            return;
        }
        let p = map.from(pos);
        let over = resp.contains_pointer();
        if over && middle && self.drag.is_none() {
            self.drag = Some(Drag::Pan(self.pan - pos.to_vec2()));
        }
        if let Some(Drag::Pan(o)) = self.drag {
            if middle {
                self.zoom = Some(map.k);
                self.pan = o + pos.to_vec2();
            } else {
                self.drag = None;
            }
            return;
        }
        if over && resp.hovered() {
            ui.ctx().set_cursor_icon(self.cursor(pos, p, map));
        }
        if over && pressed && resp.is_pointer_button_down_on() {
            ui.ctx().memory_mut(|m| m.request_focus(id()));
            self.slides_focused = false;
            self.press(pos, p, map, mods);
        } else if self.drag.is_some() && down {
            self.drag_to(p, map, mods);
        }
        if released && self.drag.is_some() {
            self.release(p, mods);
        }
        if resp.double_clicked() {
            if self.edit.is_some() {
                let e = self.edit.clone().unwrap();
                if let Some(at) = self.text_at(e.id, e.cell, p) {
                    if let Some(b) = self.el(e.id).and_then(|q| q.text(e.cell)) {
                        let (a, z) = textedit::word_at(b, at);
                        let e = self.edit.as_mut().unwrap();
                        (e.anchor, e.caret) = (a, z);
                    }
                }
            } else if let Some(hit) = self.pick(p, map.k) {
                let cell = self.table_cell_at(hit, p);
                self.begin_edit(hit, cell, Some(p));
            }
        }
        if resp.triple_clicked() {
            if let Some(e) = &mut self.edit {
                if let Some(b) = self.doc.slides[self.cur].el(e.id).and_then(|q| q.text(e.cell)) {
                    let i = e.caret.para;
                    (e.anchor, e.caret) = (Pos::new(i, 0), Pos::new(i, b.paras[i].len()));
                }
            }
        }
        if over && ui.input(|i| i.pointer.secondary_pressed()) && self.edit.is_none() {
            self.slides_focused = false;
            // Locked elements can be reached with the right button, to unlock them.
            let any = self.slide().elements.iter().rev().find(|e| self.r.hit(e, p, 4.0 / map.k)).map(|e| e.id);
            match self.pick(p, map.k).or(any) {
                Some(h) if !self.sel.contains(&h) => self.sel = self.with_groups(&[h]),
                None => self.sel.clear(),
                _ => {}
            }
        }
    }

    fn handle_at(&self, pos: Pos2, map: Map) -> Option<Handle> {
        if self.edit.is_some() || self.tool != Tool::Select {
            return None;
        }
        let near = |q: Pos2| q.distance(pos) < if self.fingers { 18.0 } else { 8.0 };
        if let Some(q) = self.paths().iter().rev().find(|q| near(map.to(q.2))) {
            return Some(Handle::Path(q.0));
        }
        let sel: Vec<&Element> = self.selected().filter(|e| !e.locked).collect();
        if let [e] = sel.as_slice() {
            if e.is_line() {
                let (a, b) = line_ends(e);
                return if near(map.to(b)) { Some(Handle::End(false)) } else if near(map.to(a)) { Some(Handle::End(true)) } else { None };
            }
            if near(self.rotate_knob(e, map)) {
                return Some(Handle::Rotate);
            }
            if let Some(h) = HANDLES.iter().rev().find(|h| near(map.to(handle_pos(e, **h)))) {
                return Some(Handle::Size(*h));
            }
            if let Kind::Table(t) = &e.kind {
                let q = e.to_local(map.from(pos));
                let tol = 4.0 / map.k;
                if q.0 > 0.0 && q.1 > 0.0 && q.0 < e.w && q.1 < e.h {
                    let mut x = 0.0;
                    for (i, c) in t.cols.iter().enumerate().take(t.cols.len() - 1) {
                        x += c;
                        if (q.0 - x).abs() < tol {
                            return Some(Handle::Column(i));
                        }
                    }
                    let mut y = 0.0;
                    let rows = self.r.table_rows(&self.doc, t);
                    for (i, r) in rows.iter().enumerate().take(rows.len() - 1) {
                        y += r;
                        if (q.1 - y).abs() < tol {
                            return Some(Handle::Row(i));
                        }
                    }
                }
            }
            return None;
        }
        let b = Self::bounds(sel.iter().copied())?;
        let r = Rect::from_two_pos(map.to((b[0], b[1])), map.to((b[2], b[3])));
        HANDLES.iter().find(|h| near(multi_handle(r, **h))).map(|h| Handle::Size(*h))
    }

    fn cursor(&self, pos: Pos2, p: P, map: Map) -> CursorIcon {
        match &self.drag {
            Some(Drag::Move { .. }) => return CursorIcon::Move,
            Some(Drag::Rotate { .. }) => return CursorIcon::Grabbing,
            _ => {}
        }
        if self.tool != Tool::Select {
            return if self.tool == Tool::Text { CursorIcon::Text } else { CursorIcon::Crosshair };
        }
        match self.handle_at(pos, map) {
            Some(Handle::Rotate) => return CursorIcon::Grab,
            Some(Handle::End(_) | Handle::Path(_)) => return CursorIcon::Crosshair,
            Some(Handle::Column(_)) => return CursorIcon::ResizeHorizontal,
            Some(Handle::Row(_)) => return CursorIcon::ResizeVertical,
            Some(Handle::Size(h)) => {
                let rot = if self.sel.len() == 1 { self.selected().next().map_or(0.0, |e| e.rot) } else { 0.0 };
                let a = (h.1 as f32).atan2(h.0 as f32).to_degrees() + rot;
                return match (a / 45.0).round().rem_euclid(4.0) as i32 {
                    0 => CursorIcon::ResizeHorizontal,
                    1 => CursorIcon::ResizeNwSe,
                    2 => CursorIcon::ResizeVertical,
                    _ => CursorIcon::ResizeNeSw,
                };
            }
            None => {}
        }
        if let Some(e) = &self.edit {
            if self.el(e.id).is_some_and(|q| inside(q, p)) {
                return CursorIcon::Text;
            }
        }
        if self.pick(p, map.k).is_some() { CursorIcon::Move } else { CursorIcon::Default }
    }

    fn press(&mut self, pos: Pos2, p: P, map: Map, mods: egui::Modifiers) {
        match self.tool {
            Tool::Select => {}
            Tool::Pen => {
                self.drag = Some(Drag::Pen(vec![p]));
                return;
            }
            _ => {
                self.stop_edit();
                self.drag = Some(Drag::Create { start: p, now: p });
                return;
            }
        }
        if let Some(ed) = self.edit.clone() {
            if self.el(ed.id).is_some_and(|q| inside(q, p)) {
                let cell = self.table_cell_at(ed.id, p);
                if cell != ed.cell {
                    self.begin_edit(ed.id, cell, Some(p));
                } else if let Some(at) = self.text_at(ed.id, cell, p) {
                    let e = self.edit.as_mut().unwrap();
                    e.caret = at;
                    if !mods.shift {
                        e.anchor = at;
                    }
                    (e.style, e.goal) = (None, None);
                }
                self.drag = Some(Drag::Text);
                return;
            }
            self.stop_edit();
        }
        let orig: Vec<Element> = self.selected().filter(|e| !e.locked).cloned().collect();
        match self.handle_at(pos, map) {
            Some(Handle::Size(handle)) => {
                let bounds = Self::bounds(orig.iter()).unwrap();
                self.drag = Some(Drag::Resize { start: p, handle, orig, bounds });
                return;
            }
            Some(Handle::Rotate) => {
                let c = orig[0].center();
                self.drag = Some(Drag::Rotate { center: c, start: angle(c, p), orig });
                return;
            }
            Some(Handle::End(first)) => {
                self.drag = Some(Drag::LineEnd { first, orig: orig[0].clone() });
                return;
            }
            Some(Handle::Path(i)) => {
                self.drag = Some(Drag::Path(i));
                return;
            }
            Some(Handle::Column(index)) => {
                let e = orig[0].clone();
                self.drag = Some(Drag::Column { index, start: e.to_local(p).0, orig: e });
                return;
            }
            Some(Handle::Row(index)) => {
                let e = orig[0].clone();
                self.drag = Some(Drag::Row { index, start: e.to_local(p).1, orig: e });
                return;
            }
            None => {}
        }
        let Some(hit) = self.pick(p, map.k) else {
            let base = if mods.shift || mods.command { self.sel.clone() } else { vec![] };
            self.sel = base.clone();
            self.drag = Some(Drag::Marquee { start: p, now: p, base });
            return;
        };
        // Whoever is animating wants to pick the next object to animate.
        if self.tab != Tab::Motion {
            self.tab = Tab::Format;
        }
        let was_selected = self.sel.contains(&hit);
        let toggle = mods.shift || mods.command;
        if !was_selected {
            if !toggle {
                self.sel.clear();
            }
            let add = self.with_groups(&[hit]);
            self.sel.extend(add);
        } else if mods.shift {
            let gone = self.with_groups(&[hit]);
            self.sel.retain(|s| !gone.contains(s));
            return;
        }
        let orig = self.selected().filter(|e| !e.locked).cloned().collect();
        self.drag = Some(Drag::Move { start: p, orig, moved: false, was_selected, copy: mods.command, hit });
    }

    /// Adjusts a movement so that edges or centres line up. `xs` and `ys` are the positions
    /// that may snap; returns the correction and remembers the guides to draw.
    fn snap(&mut self, xs: &[f32], ys: &[f32], skip: &[Id], k: f32) -> P {
        self.canvas.guides.clear();
        if !self.settings.snap {
            return (0.0, 0.0);
        }
        let (w, h) = (self.doc.width, self.doc.height);
        let (mut tx, mut ty) = (vec![0.0, w / 2.0, w], vec![0.0, h / 2.0, h]);
        for e in self.slide().elements.iter().filter(|e| !skip.contains(&e.id)) {
            let b = e.bounds();
            tx.extend([b[0], (b[0] + b[2]) / 2.0, b[2]]);
            ty.extend([b[1], (b[1] + b[3]) / 2.0, b[3]]);
        }
        if self.settings.grid {
            let near = |v: &f32| (v / 24.0).round() * 24.0;
            tx.extend(xs.iter().map(near));
            ty.extend(ys.iter().map(near));
        }
        let best = |own: &[f32], targets: &[f32]| {
            own.iter().flat_map(|o| targets.iter().map(move |t| (t - o, *t))).filter(|d| d.0.abs() < 6.0 / k).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
        };
        let (dx, dy) = (best(xs, &tx), best(ys, &ty));
        self.canvas.guides.extend(dx.map(|d| (true, d.1)));
        self.canvas.guides.extend(dy.map(|d| (false, d.1)));
        (dx.map_or(0.0, |d| d.0), dy.map_or(0.0, |d| d.0))
    }

    fn drag_to(&mut self, p: P, map: Map, mods: egui::Modifiers) {
        let Some(mut drag) = self.drag.take() else { return };
        match &mut drag {
            Drag::Move { start, orig, moved, copy, .. } => {
                let mut d = (p.0 - start.0, p.1 - start.1);
                if !*moved && d.0.hypot(d.1) * map.k > 4.0 && !orig.is_empty() {
                    *moved = true;
                    if *copy {
                        // Leave the originals where they are and drag copies.
                        refresh_ids(orig);
                        self.slide_mut().elements.extend(orig.clone());
                        self.sel = orig.iter().map(|e| e.id).collect();
                    }
                }
                if *moved {
                    if mods.shift {
                        if d.0.abs() > d.1.abs() { d.1 = 0.0 } else { d.0 = 0.0 }
                    }
                    let b = Self::bounds(orig.iter()).unwrap();
                    if !mods.alt {
                        let ids = self.sel.clone();
                        let (xs, ys) = ([b[0] + d.0, (b[0] + b[2]) / 2.0 + d.0, b[2] + d.0], [b[1] + d.1, (b[1] + b[3]) / 2.0 + d.1, b[3] + d.1]);
                        let s = self.snap(&xs, &ys, &ids, map.k);
                        d = (d.0 + s.0, d.1 + s.1);
                    }
                    for o in orig.iter() {
                        if let Some(e) = self.slide_mut().el_mut(o.id) {
                            (e.x, e.y) = (o.x + d.0, o.y + d.1);
                        }
                    }
                }
            }
            Drag::Resize { start, handle, orig, bounds } => {
                let d = (p.0 - start.0, p.1 - start.1);
                if let [o] = orig.as_slice() {
                    self.resize_one(o, *handle, d, map.k, mods);
                } else {
                    let [x0, y0, x1, y1] = *bounds;
                    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
                    let mut kx = if handle.0 == 0 { 1.0 } else { ((w + d.0 * handle.0 as f32) / w).max(0.02) };
                    let mut ky = if handle.1 == 0 { 1.0 } else { ((h + d.1 * handle.1 as f32) / h).max(0.02) };
                    if handle.0 != 0 && handle.1 != 0 && !mods.shift {
                        kx = kx.max(ky);
                        ky = kx;
                    }
                    let (ax, ay) = (if handle.0 < 0 { x1 } else { x0 }, if handle.1 < 0 { y1 } else { y0 });
                    for o in orig.iter() {
                        let (cx, cy) = o.center();
                        let side = (45.0..135.0).contains(&o.rot.rem_euclid(180.0));
                        let (kw, kh) = if side { (ky, kx) } else { (kx, ky) };
                        if let Some(e) = self.slide_mut().el_mut(o.id) {
                            *e = o.clone();
                            e.set_size(o.w * kw, o.h * kh);
                            (e.x, e.y) = (ax + (cx - ax) * kx - e.w / 2.0, ay + (cy - ay) * ky - e.h / 2.0);
                        }
                    }
                }
            }
            Drag::Rotate { center, start, orig } => {
                let mut a = angle(*center, p) - *start;
                let base = orig[0].rot;
                if mods.shift {
                    a = ((base + a) / 15.0).round() * 15.0 - base;
                } else {
                    let near = ((base + a) / 90.0).round() * 90.0;
                    if (base + a - near).abs() < 3.0 {
                        a = near - base;
                    }
                }
                for o in orig.iter() {
                    if let Some(e) = self.slide_mut().el_mut(o.id) {
                        e.rot = (o.rot + a).rem_euclid(360.0);
                    }
                }
            }
            Drag::LineEnd { first, orig } => {
                let (a, b) = line_ends(orig);
                let (fixed, id) = (if *first { b } else { a }, orig.id);
                let mut q = p;
                if mods.shift {
                    q = snap_angle(fixed, q);
                } else if !mods.alt {
                    let s = self.snap(&[q.0], &[q.1], &[id], map.k);
                    q = (q.0 + s.0, q.1 + s.1);
                }
                let first = *first;
                if let Some(e) = self.slide_mut().el_mut(id) {
                    if first { set_line(e, q, fixed) } else { set_line(e, fixed, q) }
                }
            }
            Drag::Marquee { start, now, base } => {
                *now = p;
                let (x0, x1, y0, y1) = (start.0.min(p.0), start.0.max(p.0), start.1.min(p.1), start.1.max(p.1));
                let hit: Vec<Id> = self
                    .slide()
                    .elements
                    .iter()
                    .filter(|e| {
                        let b = e.bounds();
                        !e.locked && b[0] >= x0 && b[2] <= x1 && b[1] >= y0 && b[3] <= y1
                    })
                    .map(|e| e.id)
                    .collect();
                self.sel = base.clone();
                let add = self.with_groups(&hit);
                self.sel.extend(add.into_iter().filter(|i| !base.contains(i)));
            }
            Drag::Create { start, now } => {
                let line = self.tool == Tool::Shape(Geom::Line);
                let mut q = p;
                if mods.shift && line {
                    q = snap_angle(*start, q);
                } else if mods.shift {
                    let s = (q.0 - start.0).abs().max((q.1 - start.1).abs());
                    q = (start.0 + s.copysign(q.0 - start.0), start.1 + s.copysign(q.1 - start.1));
                } else if !mods.alt {
                    let s = self.snap(&[q.0], &[q.1], &[], map.k);
                    q = (q.0 + s.0, q.1 + s.1);
                }
                *now = q;
            }
            Drag::Pen(v) => {
                if v.last() != Some(&p) {
                    v.push(p);
                }
            }
            Drag::Text => {
                if let Some(e) = self.edit.clone() {
                    if let Some(at) = self.text_at(e.id, e.cell, p) {
                        self.edit.as_mut().unwrap().caret = at;
                    }
                }
            }
            Drag::Column { index, start, orig } => {
                let d = orig.to_local(p).0 - *start;
                if let (Kind::Table(o), i) = (&orig.kind, *index) {
                    let d = d.clamp(MIN * 3.0 - o.cols[i], o.cols[i + 1] - MIN * 3.0);
                    if let Some(Kind::Table(t)) = self.slide_mut().el_mut(orig.id).map(|e| &mut e.kind) {
                        t.cols[i] = o.cols[i] + d;
                        t.cols[i + 1] = o.cols[i + 1] - d;
                    }
                }
            }
            Drag::Row { index, start, orig } => {
                let d = orig.to_local(p).1 - *start;
                if let Kind::Table(o) = &orig.kind {
                    let base = self.r.table_rows(&self.doc, o)[*index];
                    let i = *index;
                    if let Some(Kind::Table(t)) = self.slide_mut().el_mut(orig.id).map(|e| &mut e.kind) {
                        t.rows[i] = (base + d).max(MIN);
                    }
                }
                self.fit_table(orig.id);
            }
            Drag::Path(i) => {
                if let Some((_, from, _)) = self.paths().into_iter().find(|q| q.0 == *i) {
                    let mut q = p;
                    if mods.shift {
                        q = snap_angle(from, q);
                    } else if !mods.alt {
                        let s = self.snap(&[q.0], &[q.1], &[], map.k);
                        q = (q.0 + s.0, q.1 + s.1);
                    }
                    self.slide_mut().anims[*i].by = (q.0 - from.0, q.1 - from.1);
                }
            }
            Drag::Pan(_) => {}
        }
        self.drag = Some(drag);
    }

    fn resize_one(&mut self, o: &Element, h: (i8, i8), d: P, k: f32, mods: egui::Modifiers) {
        let mut d = d;
        if o.rot == 0.0 && !mods.alt {
            let xs = if h.0 == 0 { vec![] } else { vec![if h.0 < 0 { o.x } else { o.x + o.w } + d.0] };
            let ys = if h.1 == 0 { vec![] } else { vec![if h.1 < 0 { o.y } else { o.y + o.h } + d.1] };
            let s = self.snap(&xs, &ys, &[o.id], k);
            d = (d.0 + s.0, d.1 + s.1);
        }
        let l = rotate(d, -o.rot);
        let from_center = mods.command;
        let f = if from_center { 2.0 } else { 1.0 };
        let (sx, sy) = (h.0 as f32, h.1 as f32);
        let mut w = (o.w + l.0 * sx * f).max(MIN);
        let mut hh = (o.h + l.1 * sy * f).max(MIN);
        // Pictures keep their proportions unless Shift is held; for the rest it is the reverse.
        let keep = matches!(o.kind, Kind::Picture(_)) != mods.shift;
        if keep && h.0 != 0 && h.1 != 0 {
            let r = (w / o.w.max(0.1)).max(hh / o.h.max(0.1));
            (w, hh) = (o.w * r, o.h * r);
        }
        let Some(e) = self.slide_mut().el_mut(o.id) else { return };
        *e = o.clone();
        e.set_size(w, hh);
        // Keep the opposite corner, or the centre, in place.
        let (cx, cy) = o.center();
        let shift = if from_center { (0.0, 0.0) } else { rotate(((w - o.w) / 2.0 * sx, (hh - o.h) / 2.0 * sy), o.rot) };
        (e.x, e.y) = (cx + shift.0 - w / 2.0, cy + shift.1 - hh / 2.0);
        self.fit_table(o.id);
    }

    fn release(&mut self, p: P, mods: egui::Modifiers) {
        self.canvas.guides.clear();
        match self.drag.take() {
            Some(Drag::Move { moved: false, was_selected, copy, hit, .. }) => {
                if copy && was_selected {
                    let gone = self.with_groups(&[hit]);
                    self.sel.retain(|s| !gone.contains(s));
                } else if self.sel == [hit] && !mods.any() {
                    // A click into a selected object, or an empty placeholder, starts typing.
                    let prompt = self.el(hit).is_some_and(|e| e.is_prompt());
                    if was_selected || prompt {
                        let cell = self.table_cell_at(hit, p);
                        self.begin_edit(hit, cell, Some(p));
                    }
                }
            }
            Some(Drag::Resize { .. }) => self.fit_text(),
            Some(Drag::Create { start, now }) => {
                let (w, h) = ((now.0 - start.0).abs(), (now.1 - start.1).abs());
                let small = w < 5.0 && h < 5.0;
                let (x, y) = (start.0.min(now.0), start.1.min(now.1));
                match std::mem::replace(&mut self.tool, Tool::Select) {
                    Tool::Text => {
                        let (x, y, w) = if small { (start.0, start.1 - 14.0, 300.0) } else { (x, y, w.max(30.0)) };
                        let e = Element::text_box("", TextStyle::default(), x, y, w, 29.0);
                        let id = e.id;
                        self.add(e);
                        self.begin_edit(id, None, None);
                        self.fit_text();
                    }
                    Tool::Shape(Geom::Line) => {
                        let mut e = Element::shape(Geom::Line, 0.0, 0.0, 0.0, 0.0);
                        let end = if small { (start.0 + 160.0, start.1) } else { now };
                        set_line(&mut e, start, end);
                        self.add(e);
                    }
                    Tool::Shape(g) => {
                        let e = if small { Element::shape(g, start.0 - 70.0, start.1 - 50.0, 140.0, 100.0) } else { Element::shape(g, x, y, w.max(MIN), h.max(MIN)) };
                        self.add(e);
                    }
                    _ => {}
                }
            }
            Some(Drag::Pen(v)) => {
                let (b, path) = geom::freehand(&v);
                let mut e = Element::shape(Geom::Custom(path), b[0], b[1], b[2], b[3]);
                if let Kind::Shape(s) = &mut e.kind {
                    (s.fill, s.stroke) = (Fill::None, self.pen.clone());
                }
                // Keep the pen active, without selecting what was drawn.
                self.slide_mut().elements.push(e);
            }
            _ => {}
        }
    }

    // ---------- keyboard ----------

    fn object_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            match ev {
                Event::Key { key, pressed: true, modifiers: m, .. } => {
                    let step = if m.shift { 10.0 } else { 1.0 };
                    let nudge = |app: &mut Self, dx: f32, dy: f32| {
                        if app.sel.is_empty() {
                            // With nothing selected the arrows change slides.
                            let n = app.cur as isize + if dx + dy > 0.0 { 1 } else { -1 };
                            if (0..app.doc.slides.len() as isize).contains(&n) {
                                app.go(n as usize);
                            }
                        } else {
                            app.each_selected(|e| {
                                if !e.locked {
                                    (e.x, e.y) = (e.x + dx * step, e.y + dy * step);
                                }
                            });
                            app.merge_now = Some(1);
                        }
                    };
                    match key {
                        Key::ArrowLeft => nudge(self, -1.0, 0.0),
                        Key::ArrowRight => nudge(self, 1.0, 0.0),
                        Key::ArrowUp => nudge(self, 0.0, -1.0),
                        Key::ArrowDown => nudge(self, 0.0, 1.0),
                        Key::PageDown => self.go(self.cur + 1),
                        Key::PageUp => self.go(self.cur.saturating_sub(1)),
                        Key::Delete | Key::Backspace => self.delete(),
                        Key::Escape => {
                            self.tool = Tool::Select;
                            self.drag = None;
                            self.sel.clear();
                        }
                        Key::Enter | Key::F2 if self.sel.len() == 1 => {
                            let (id, table) = (self.sel[0], matches!(self.el(self.sel[0]).map(|e| &e.kind), Some(Kind::Table(_))));
                            self.begin_edit(id, table.then_some((0, 0)), None);
                        }
                        Key::Tab => {
                            let ids: Vec<Id> = self.slide().elements.iter().filter(|e| !e.locked).map(|e| e.id).collect();
                            if !ids.is_empty() {
                                let now = self.sel.first().and_then(|s| ids.iter().position(|i| i == s));
                                let n = ids.len();
                                let next = match now {
                                    Some(i) if m.shift => (i + n - 1) % n,
                                    Some(i) => (i + 1) % n,
                                    None => 0,
                                };
                                self.sel = vec![ids[next]];
                            }
                        }
                        _ => {}
                    }
                }
                Event::Text(t) if self.sel.len() == 1 && !t.trim().is_empty() => {
                    let id = self.sel[0];
                    if self.el(id).is_some_and(|e| e.text(None).is_some()) {
                        self.begin_edit(id, None, None);
                        self.type_text(&t);
                    }
                }
                _ => {}
            }
        }
    }

    /// Replaces the selected text.
    pub fn type_text(&mut self, text: &str) {
        let Some(mut e) = self.edit.take() else { return };
        let (a, z) = e.range();
        if let Some(b) = self.slide_mut().el_mut(e.id).and_then(|q| q.text_mut(e.cell)) {
            let style = e.style.clone().unwrap_or_else(|| textedit::style_at(b, if a == z { a } else { textedit::right(b, a) }));
            let at = textedit::delete(b, a, z);
            e.caret = if text.is_empty() { at } else { textedit::insert(b, at, text, &style) };
            e.anchor = e.caret;
            if !text.is_empty() || a != z {
                e.style = None;
            }
        }
        e.goal = None;
        self.merge_now = Some(e.id);
        self.edit = Some(e);
        self.fit_text();
    }

    /// Grows plain text boxes and tables to the height of their text.
    pub(super) fn fit_text(&mut self) {
        for id in self.sel.clone() {
            let Some(e) = self.el(id) else { continue };
            match &e.kind {
                Kind::Shape(s) if s.geom == Geom::Rect && s.fill == Fill::None && s.stroke.color.is_none() && e.placeholder.is_none() && !s.text.shrink => {
                    let Ok(l) = self.r.lay_shape(&self.doc, &s.text, s, e.w, e.h) else { continue };
                    let (h, old, rot, up) = (l.height, e.h, e.rot, s.text.anchor == Anchor::Bottom);
                    if (h - old).abs() > 0.1 {
                        let e = self.slide_mut().el_mut(id).unwrap();
                        // Rotation is around the centre, so move it to keep the top edge fixed, or the lower one.
                        let (dx, dy) = rotate((0.0, (h - old) / if up { -2.0 } else { 2.0 }), rot);
                        e.x += dx;
                        e.y += dy - (h - old) / 2.0;
                        e.h = h;
                    }
                }
                Kind::Table(_) => self.fit_table(id),
                _ => {}
            }
        }
    }
    pub(super) fn fit_table(&mut self, id: Id) {
        let Some(Kind::Table(t)) = self.el(id).map(|e| &e.kind) else { return };
        let (w, h): (f32, f32) = (t.cols.iter().sum(), self.r.table_rows(&self.doc, t).iter().sum());
        let e = self.el(id).unwrap();
        if (e.w - w).abs() > 0.05 || (e.h - h).abs() > 0.05 {
            let e = self.slide_mut().el_mut(id).unwrap();
            (e.w, e.h) = (w, h);
        }
    }

    fn edit_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for ev in events {
            if self.edit.is_none() {
                return;
            }
            match ev {
                Event::Text(t) => self.type_text(&t),
                Event::Ime(egui::ImeEvent::Preedit { text, .. }) => self.edit.as_mut().unwrap().preedit = text,
                Event::Ime(egui::ImeEvent::Commit(t)) => {
                    self.edit.as_mut().unwrap().preedit.clear();
                    self.type_text(&t);
                }
                Event::Key { key, pressed: true, modifiers: m, .. } => self.edit_key(key, m),
                _ => {}
            }
        }
    }

    fn edit_key(&mut self, key: Key, m: egui::Modifiers) {
        let Some(ed) = self.edit.clone() else { return };
        let Some(b) = self.el(ed.id).and_then(|q| q.text(ed.cell)).cloned() else { return };
        let (a, z) = ed.range();
        let c = ed.caret;
        let cut = |app: &mut Self, from: Pos| {
            if a == z {
                app.edit.as_mut().unwrap().anchor = from;
            }
            app.type_text("");
        };
        // Word by word is Option on a Mac, where Command goes to the ends of lines and texts.
        let mac = super::widgets::mac();
        let word = if mac { m.alt } else { m.command };
        let key = match key {
            Key::ArrowLeft if mac && m.command => Key::Home,
            Key::ArrowRight if mac && m.command => Key::End,
            k => k,
        };
        let target = match key {
            Key::ArrowUp if mac && m.command => Pos::default(),
            Key::ArrowDown if mac && m.command => textedit::end(&b),
            Key::ArrowLeft if word => textedit::word_left(&b, c),
            Key::ArrowLeft if a != z && !m.shift => a,
            Key::ArrowLeft => textedit::left(&b, c),
            Key::ArrowRight if word => textedit::word_right(&b, c),
            Key::ArrowRight if a != z && !m.shift => z,
            Key::ArrowRight => textedit::right(&b, c),
            Key::ArrowUp | Key::ArrowDown => {
                let Some((l, _)) = self.laid(ed.id, ed.cell) else { return };
                let x = ed.goal.unwrap_or_else(|| l.caret(c).0);
                let down = key == Key::ArrowDown;
                let to = l.vertical(c, x, down).unwrap_or(if down { textedit::end(&b) } else { Pos::default() });
                let e = self.edit.as_mut().unwrap();
                e.caret = to;
                if !m.shift {
                    e.anchor = to;
                }
                (e.goal, e.style) = (Some(x), None);
                return;
            }
            Key::Home if m.command && !mac => Pos::default(),
            Key::End if m.command && !mac => textedit::end(&b),
            Key::Home | Key::End => {
                let Some((l, _)) = self.laid(ed.id, ed.cell) else { return };
                let (_, y, h) = l.caret(c);
                l.hit(if key == Key::Home { -1e5 } else { 1e5 }, y + h / 2.0)
            }
            Key::Backspace => {
                let p = &b.paras[c.para];
                if a == z && c.ch == 0 && p.list != List::None {
                    // At the start of a list item, the first Backspace removes the bullet.
                    self.repara(|p| p.list = List::None);
                } else if a == z && c.ch == 0 && p.level > 0 {
                    self.repara(|p| p.level -= 1);
                } else {
                    cut(self, if word { textedit::word_left(&b, c) } else { textedit::left(&b, c) });
                }
                return;
            }
            Key::Delete => return cut(self, if word { textedit::word_right(&b, c) } else { textedit::right(&b, c) }),
            Key::Enter if m.shift => return self.type_text("\u{2028}"),
            Key::Enter => {
                if a == z && b.paras[c.para].is_empty() && b.paras[c.para].list != List::None {
                    // Enter on an empty item ends the list.
                    self.repara(|p| {
                        p.list = List::None;
                        p.level = 0;
                    });
                } else {
                    self.type_text("\n");
                }
                return;
            }
            Key::Tab => {
                if let (Some(cell), Some(Kind::Table(t))) = (ed.cell, self.el(ed.id).map(|e| &e.kind)) {
                    let all: Vec<_> = self.r.table_cells(&self.doc, t).into_iter().map(|c| c.0).collect();
                    let i = all.iter().position(|x| *x == cell).unwrap_or(0);
                    let next = if m.shift { i.checked_sub(1) } else { Some(i + 1) };
                    if next == Some(all.len()) {
                        let at = t.rows.len();
                        if let Some(Kind::Table(t)) = self.slide_mut().el_mut(ed.id).map(|e| &mut e.kind) {
                            t.insert_row(at);
                        }
                        self.fit_table(ed.id);
                        self.begin_edit(ed.id, Some((at, 0)), None);
                    } else if let Some(n) = next {
                        self.begin_edit(ed.id, Some(all[n]), None);
                        self.edit.as_mut().unwrap().anchor = Pos::default();
                    }
                } else if b.paras[a.para].list != List::None || (c.ch == 0 && a == z) {
                    self.repara(|p| p.level = if m.shift { p.level.saturating_sub(1) } else { (p.level + 1).min(8) });
                } else if !m.shift {
                    self.type_text("\t");
                }
                return;
            }
            Key::Escape => {
                self.stop_edit();
                return;
            }
            _ => return,
        };
        let e = self.edit.as_mut().unwrap();
        e.caret = target;
        if !m.shift {
            e.anchor = target;
        }
        (e.goal, e.style) = (None, None);
    }

    fn context_menu(&mut self, resp: &egui::Response, _map: Map) {
        resp.context_menu(|ui| {
            use Cmd::*;
            let any = !self.sel.is_empty();
            let item = |ui: &mut Ui, app: &mut Self, on: bool, name: &str, c: Cmd| {
                if ui.add_enabled(on, egui::Button::new(name)).clicked() {
                    app.run(c, ui.ctx());
                    ui.close();
                }
            };
            item(ui, self, any, "Cut", Cut);
            item(ui, self, any, "Copy", Copy);
            item(ui, self, true, "Paste", Paste);
            item(ui, self, any, "Duplicate", Duplicate);
            item(ui, self, any, "Delete", Delete);
            ui.separator();
            if any {
                item(ui, self, true, "Bring to front", Front);
                item(ui, self, true, "Send to back", Back);
                item(ui, self, self.sel.len() > 1, "Group", Group);
                let grouped = self.selected().any(|e| e.group.is_some());
                item(ui, self, grouped, "Ungroup", Ungroup);
                let locked = self.selected().all(|e| e.locked);
                item(ui, self, true, if locked { "Unlock" } else { "Lock" }, Lock);
                ui.separator();
                item(ui, self, true, "Copy formatting", CopyStyle);
                item(ui, self, self.style_clip.is_some(), "Paste formatting", PasteStyle);
            } else {
                item(ui, self, true, "New slide", NewSlide);
                item(ui, self, true, "Select all", SelectAll);
            }
        });
    }
}

enum Handle {
    Size((i8, i8)),
    Rotate,
    End(bool),
    Path(usize),
    Column(usize),
    Row(usize),
}
fn multi_handle(r: Rect, h: (i8, i8)) -> Pos2 {
    r.center() + vec2(h.0 as f32 * r.width() / 2.0, h.1 as f32 * r.height() / 2.0)
}
fn inside(e: &Element, p: P) -> bool {
    let (x, y) = e.to_local(p);
    x >= 0.0 && y >= 0.0 && x <= e.w && y <= e.h
}
fn angle(c: P, p: P) -> f32 {
    (p.1 - c.1).atan2(p.0 - c.0).to_degrees()
}
