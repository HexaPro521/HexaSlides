//! The slide show: steps, animations, transitions and the presenter's view.
use super::App;
use super::widgets::{c32, icon, tool};
use crate::model::*;
use crate::motion::{self, length, state};
use crate::render::{Opts, Shown, View};
use eframe::egui::{self, Color32, Key, Pos2, Rect, RichText, Sense, Stroke as Line, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Marker {
    None,
    Laser,
    /// Everything but a circle around the pointer is dark.
    Spot,
    Pen,
}

pub struct Show {
    pub cur: usize,
    /// Click steps already started on this slide; 0 is what plays by itself.
    pub step: usize,
    /// When the current step began. In the future while a transition is running.
    since: f64,
    transition: Option<(Transition, f64)>,
    pub ended: bool,
    began: f64,
    blank: Option<Color32>,
    marker: Marker,
    ink: HashMap<Id, Vec<Vec<(f32, f32)>>>,
    drawing: bool,
    /// Texture of the slide, and what it shows.
    tex: Option<Shown>,
    key: Option<(usize, usize, (u32, u32), bool)>,
    from: Option<Shown>,
    /// The slide that is morphing into this one.
    morph: Option<Arc<Slide>>,
    presenter: bool,
    windowed: bool,
    typed: String,
    pointer_moved: f64,
    seen: bool,
    /// Whether the browser was showing the page full screen.
    #[cfg(target_arch = "wasm32")]
    full: bool,
}

fn screen() -> ViewportId {
    ViewportId::from_hash_of("show")
}

impl App {
    pub(super) fn start_show(&mut self, ctx: &egui::Context, from: usize, windowed: bool) {
        self.stop_edit();
        self.sel.clear();
        self.drag = None;
        let now = ctx.input(|i| i.time);
        self.commit(now, false);
        // Starting on a hidden slide is allowed; it was asked for explicitly.
        let first = if from == 0 { (0..self.doc.slides.len()).find(|i| !self.doc.slides[*i].hidden) } else { Some(from) };
        let Some(first) = first else {
            self.toast(ctx, "Every slide is hidden");
            return;
        };
        self.show = Some(Show {
            cur: first,
            step: 0,
            since: now,
            transition: None,
            ended: false,
            began: now,
            blank: None,
            marker: Marker::None,
            ink: HashMap::new(),
            drawing: false,
            tex: None,
            key: None,
            from: None,
            morph: None,
            presenter: windowed || (self.settings.presenter && !self.monitors.is_empty()),
            windowed,
            typed: String::new(),
            pointer_moved: now,
            seen: false,
            #[cfg(target_arch = "wasm32")]
            full: false,
        });
        #[cfg(target_arch = "wasm32")]
        crate::web::fullscreen(!windowed);
        ctx.request_repaint();
    }
    pub fn end_show(&mut self, ctx: &egui::Context) {
        if let Some(s) = self.show.take() {
            #[cfg(target_arch = "wasm32")]
            crate::web::fullscreen(false);
            self.go(s.cur);
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            ctx.request_repaint();
        }
    }

    fn jump(&mut self, to: usize, step: usize, now: f64, animate: bool) {
        let Some(s) = &mut self.show else { return };
        let t = self.doc.slides[to].transition.clone();
        s.morph = (animate && t.kind == TransKind::Morph).then(|| self.doc.slides[s.cur].clone());
        (s.cur, s.step, s.ended, s.blank) = (to, step, false, None);
        s.from = s.tex.take();
        s.key = None;
        if animate && t.kind != TransKind::None && s.from.is_some() {
            s.since = now + t.dur as f64;
            s.transition = Some((t, now));
        } else {
            s.since = now;
            s.transition = None;
        }
    }
    pub fn advance(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let Some(s) = &mut self.show else { return };
        ctx.request_repaint();
        if s.blank.take().is_some() {
            return;
        }
        if s.ended {
            return self.end_show(ctx);
        }
        let slide = &self.doc.slides[s.cur];
        // A click during a transition or animation completes it.
        if s.transition.take().is_some() || now - s.since < length(slide, s.step) as f64 {
            s.since = now - 1e4;
            return;
        }
        if s.step + 1 < slide.steps().len() {
            (s.step, s.since) = (s.step + 1, now);
            return;
        }
        match (s.cur + 1..self.doc.slides.len()).find(|i| !self.doc.slides[*i].hidden) {
            Some(n) => self.jump(n, 0, now, true),
            None if self.doc.repeat => {
                let first = (0..self.doc.slides.len()).find(|i| !self.doc.slides[*i].hidden).unwrap_or(s.cur);
                self.jump(first, 0, now, true);
            }
            None => s.ended = true,
        }
    }
    pub fn retreat(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let Some(s) = &mut self.show else { return };
        ctx.request_repaint();
        s.blank = None;
        if s.ended {
            s.ended = false;
        } else if s.step > 0 {
            (s.step, s.since, s.transition) = (s.step - 1, now - 1e4, None);
        } else if let Some(p) = (0..s.cur).rev().find(|i| !self.doc.slides[*i].hidden) {
            // Going back shows the previous slide as it was left.
            let last = self.doc.slides[p].steps().len() - 1;
            self.jump(p, last, now - 1e4, false);
        }
    }

    pub(super) fn show_frame(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        #[cfg(target_arch = "wasm32")]
        {
            // Browsers use Esc to leave full screen without telling the page about the key.
            let full = crate::web::is_fullscreen();
            let s = self.show.as_mut().unwrap();
            if std::mem::replace(&mut s.full, full) && !full {
                return self.end_show(&ctx);
            }
        }
        let s = self.show.as_ref().unwrap();
        let (presenter, windowed) = (s.presenter, s.windowed);
        if presenter {
            self.show_keys(&ctx);
        }
        if self.show.is_some() {
            let mut b = ViewportBuilder::default().with_title("HexaSlides show");
            b = if windowed {
                b.with_inner_size(vec2(960.0, 540.0))
            } else {
                match self.monitors.first().filter(|_| presenter) {
                    Some(m) => b.with_decorations(false).with_monitor(*m),
                    None => b.with_decorations(false).with_fullscreen(true),
                }
            };
            if ctx.embed_viewports() {
                // No second window available (as in tests): play inside this one.
                if !presenter {
                    self.audience(ui);
                }
            } else {
                ctx.show_viewport_immediate(screen(), b, |ui, _| self.audience(ui));
            }
        }
        if self.show.is_none() {
            ctx.request_repaint();
            return;
        }
        if presenter {
            self.presenter(ui);
        } else if !ctx.embed_viewports() {
            ui.centered_and_justified(|ui| ui.label("Presenting. Press Esc to stop."));
        }
    }

    fn show_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            let Some(s) = &mut self.show else { return };
            match e {
                egui::Event::Key { key, pressed: true, repeat: false, .. } => match key {
                    Key::Escape if s.marker != Marker::None => s.marker = Marker::None,
                    Key::Escape => return self.end_show(ctx),
                    Key::Enter if !s.typed.is_empty() => {
                        // A number followed by Enter goes to that slide.
                        let n = s.typed.parse::<usize>().unwrap_or(0);
                        s.typed.clear();
                        if (1..=self.doc.slides.len()).contains(&n) {
                            self.jump(n - 1, 0, ctx.input(|i| i.time), true);
                        }
                    }
                    Key::ArrowRight | Key::ArrowDown | Key::PageDown | Key::Space | Key::Enter | Key::N => self.advance(ctx),
                    Key::ArrowLeft | Key::ArrowUp | Key::PageUp | Key::Backspace | Key::P => self.retreat(ctx),
                    Key::Home => self.jump(0, 0, ctx.input(|i| i.time), false),
                    Key::End => {
                        let last = self.doc.slides.len() - 1;
                        self.jump(last, 0, ctx.input(|i| i.time), false);
                    }
                    Key::B => s.blank = if s.blank.is_some() { None } else { Some(Color32::BLACK) },
                    Key::W => s.blank = if s.blank.is_some() { None } else { Some(Color32::WHITE) },
                    Key::L => s.marker = if s.marker == Marker::Laser { Marker::None } else { Marker::Laser },
                    Key::S => s.marker = if s.marker == Marker::Spot { Marker::None } else { Marker::Spot },
                    Key::D => s.marker = if s.marker == Marker::Pen { Marker::None } else { Marker::Pen },
                    Key::E => s.ink.clear(),
                    _ => {}
                },
                egui::Event::Text(t) if t.chars().all(|c| c.is_ascii_digit()) => s.typed.push_str(&t),
                _ => {}
            }
            ctx.request_repaint();
        }
    }

    /// Renders the slide of the show if its picture is out of date.
    fn show_texture(&mut self, ctx: &egui::Context, px: (u32, u32), now: f64) {
        let Some(s) = &mut self.show else { return };
        let slide = self.doc.slides[s.cur].clone();
        let len = length(&slide, s.step);
        let t = (now - s.since) as f32;
        let done = t >= len;
        let key = (s.cur, s.step, px, done);
        // Finished steps never change again; running ones are drawn anew every frame.
        let still = done || s.transition.is_some();
        if s.key == Some(key) && still {
            return;
        }
        let view = View { scale: px.0 as f32 / self.doc.width, x: 0.0, y: 0.0 };
        if let (Some((tr, at)), Some(old)) = (&s.transition, &s.morph) {
            let mut doc = self.doc.clone();
            let (between, mods) = motion::morph(&doc, old, &slide, ((now - at) as f32 / tr.dur.max(0.01)).clamp(0.0, 1.0));
            doc.slides[s.cur] = Arc::new(between);
            s.key = None;
            if self.r.show(ctx, &mut s.tex, &doc, s.cur, px, view, &Opts { mods: Some(&mods), ..Default::default() }, true).is_err() {
                self.r.recover();
            }
            return;
        }
        let mods = state(&self.doc, &slide, s.step, if t < 0.0 { -1.0 } else { t });
        match self.r.show(ctx, &mut s.tex, &self.doc, s.cur, px, view, &Opts { mods: Some(&mods), ..Default::default() }, true) {
            Ok(_) => s.key = Some(key),
            Err(_) => self.r.recover(),
        }
        if !done {
            ctx.request_repaint();
        }
    }

    /// What the audience sees. Also drives time: automatic advance and transitions.
    pub(super) fn audience(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let main = !self.show.as_ref().is_some_and(|s| s.presenter);
        if ctx.input(|i| i.viewport().close_requested()) {
            return self.end_show(&ctx);
        }
        if !self.show.as_ref().is_some_and(|s| s.seen) {
            self.show.as_mut().unwrap().seen = true;
            if main {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        }
        self.show_keys(&ctx);
        if self.show.is_none() {
            return;
        }
        let area = ui.max_rect();
        let resp = ui.interact(area, egui::Id::unique("audience"), Sense::click_and_drag());
        let p = ui.painter().clone();
        p.rect_filled(area, 0.0, Color32::BLACK);
        let k = (area.width() / self.doc.width).min(area.height() / self.doc.height);
        let r = Rect::from_center_size(area.center(), vec2(self.doc.width, self.doc.height) * k);
        self.play(ui, &p, r, true);
        self.show_pointer(ui, &resp, r, k);
        let Some(s) = &self.show else { return };
        // The pointer hides when it rests.
        let now = ctx.input(|i| i.time);
        if matches!(s.marker, Marker::Laser | Marker::Spot) || now - s.pointer_moved > 2.0 {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(2));
        }
    }

    /// Paints the show into a rectangle.
    fn play(&mut self, ui: &Ui, p: &egui::Painter, r: Rect, clock: bool) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        let ppp = ctx.pixels_per_point();
        let px = ((r.width() * ppp).round().max(1.0) as u32, (r.height() * ppp).round().max(1.0) as u32);
        if clock {
            let s = self.show.as_mut().unwrap();
            if s.transition.as_ref().is_some_and(|(t, at)| now - at >= t.dur as f64) {
                s.transition = None;
                s.from = None;
            }
            self.show_texture(&ctx, px, now);
            let s = self.show.as_ref().unwrap();
            let slide = &self.doc.slides[s.cur];
            if let (Some(a), false, None) = (slide.transition.auto, s.ended, s.blank) {
                let at = s.since + a.max(length(slide, s.step)) as f64;
                if now >= at {
                    self.advance(&ctx);
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - now).max(0.01)));
                }
            }
        }
        let Some(s) = &self.show else { return };
        if let Some(c) = s.blank {
            p.rect_filled(r, 0.0, c);
            return;
        }
        if s.ended {
            p.rect_filled(r, 0.0, Color32::BLACK);
            p.text(r.center_top() + vec2(0.0, 30.0), egui::Align2::CENTER_TOP, "End of show. Click to exit.", egui::FontId::proportional(16.0), Color32::from_gray(170));
            return;
        }
        let Some(new) = s.tex.as_ref().map(|t| t.id()) else { return };
        let q = p.with_clip_rect(r.intersect(p.clip_rect()));
        match (&s.transition, &s.from) {
            (Some((t, at)), Some(old)) => {
                let f = ((now - at) as f32 / t.dur.max(0.01)).clamp(0.0, 1.0);
                blend(&q, r, old.id(), new, t, f);
                ctx.request_repaint();
            }
            _ => image(&q, new, r, 1.0),
        }
        let k = r.width() / self.doc.width;
        if let Some(ink) = s.ink.get(&self.doc.slides[s.cur].id) {
            for l in ink {
                q.line(l.iter().map(|a| r.min + vec2(a.0, a.1) * k).collect(), Line::new(3.0 * k, Color32::from_rgb(230, 40, 40)));
            }
        }
    }

    fn show_pointer(&mut self, ui: &mut Ui, resp: &egui::Response, r: Rect, k: f32) {
        let ctx = ui.ctx().clone();
        let (pos, moved, down, now, wheel) = ui.input(|i| (i.pointer.hover_pos(), i.pointer.delta() != Vec2::ZERO, i.pointer.primary_down(), i.time, i.raw_scroll_delta_y()));
        let Some(s) = &mut self.show else { return };
        if moved {
            s.pointer_moved = now;
        }
        let at = |p: Pos2| ((p.x - r.left()) / k, (p.y - r.top()) / k);
        if let Some(p) = pos {
            match s.marker {
                Marker::Laser => {
                    ui.painter().circle_filled(p, 9.0, Color32::from_rgba_unmultiplied(255, 30, 30, 70));
                    ui.painter().circle_filled(p, 5.0, Color32::from_rgb(255, 40, 40));
                }
                Marker::Spot => {
                    // A dark ring that reaches past the slide, with a soft inner edge.
                    let inner = r.height() * 0.16;
                    let mut ring = egui::Mesh::default();
                    const N: u32 = 96;
                    for i in 0..=N {
                        let way = Vec2::angled(i as f32 / N as f32 * std::f32::consts::TAU);
                        for (far, dark) in [(inner, 0), (inner * 1.06, 185), (inner + r.width() * 2.5, 185)] {
                            ring.colored_vertex(p + way * far, Color32::from_black_alpha(dark));
                        }
                    }
                    for i in 0..N {
                        for a in [i * 3, i * 3 + 1] {
                            ring.add_triangle(a, a + 1, a + 3);
                            ring.add_triangle(a + 1, a + 4, a + 3);
                        }
                    }
                    ui.painter().with_clip_rect(r).add(ring);
                }
                Marker::Pen => {
                    let ink = s.ink.entry(self.doc.slides[s.cur].id).or_default();
                    if down {
                        if !s.drawing {
                            ink.push(vec![]);
                        }
                        ink.last_mut().unwrap().push(at(p));
                    }
                    s.drawing = down;
                    ui.painter().circle_filled(p, 3.0, Color32::from_rgb(230, 40, 40));
                    return;
                }
                Marker::None => {
                    let q = at(p);
                    let hit = self.doc.slides[s.cur].elements.iter().rev().find(|e| e.link.is_some() && self.r.hit(e, q, 2.0)).cloned();
                    // An element that has not appeared yet can't be clicked.
                    let mods = state(&self.doc, &self.doc.slides[s.cur], s.step, (now - s.since) as f32);
                    let hit = hit.filter(|e| mods.get(&(e.id, None)).is_none_or(|m| m.alpha > 0.0) && !s.ended && s.blank.is_none());
                    if let Some(e) = hit {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        s.pointer_moved = now;
                        if resp.clicked() {
                            match e.link.unwrap() {
                                Link::Url(u) => {
                                    if ["http://", "https://", "mailto:"].iter().any(|x| u.to_lowercase().starts_with(x)) {
                                        ctx.open_url(egui::OpenUrl::new_tab(u));
                                    }
                                }
                                Link::Slide(id) => {
                                    if let Some(i) = self.doc.slides.iter().position(|s| s.id == id) {
                                        self.jump(i, 0, now, true);
                                    }
                                }
                                Link::Next => {
                                    if let Some(i) = (s.cur + 1..self.doc.slides.len()).find(|i| !self.doc.slides[*i].hidden) {
                                        self.jump(i, 0, now, true);
                                    }
                                }
                                Link::Prev => {
                                    if let Some(i) = (0..s.cur).rev().find(|i| !self.doc.slides[*i].hidden) {
                                        self.jump(i, 0, now, true);
                                    }
                                }
                            }
                            return;
                        }
                    }
                }
            }
        }
        if resp.clicked() || wheel < 0.0 {
            self.advance(&ctx);
        } else if resp.secondary_clicked() || wheel > 0.0 {
            self.retreat(&ctx);
        }
    }

    fn presenter(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let now = ctx.input(|i| i.time);
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let (cur, steps, began) = {
            let s = self.show.as_ref().unwrap();
            (s.cur, self.doc.slides[s.cur].steps().len() - 1 - s.step.min(self.doc.slides[s.cur].steps().len() - 1), s.began)
        };
        let mut act: Option<i32> = None;
        egui::Panel::bottom("presenter bar").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("Previous").clicked() {
                    act = Some(-1);
                }
                if hexa_ui::primary(ui, &hexa_ui::SLIDES, "Next").clicked() {
                    act = Some(1);
                }
                ui.label(format!("Slide {} of {}", cur + 1, self.doc.slides.len()));
                if steps > 0 {
                    ui.weak(format!("{steps} more click(s) on this slide"));
                }
                let s = self.show.as_mut().unwrap();
                ui.separator();
                for (m, n) in [(Marker::Laser, "Laser (L)"), (Marker::Spot, "Spotlight (S)"), (Marker::Pen, "Pen (D)")] {
                    if ui.selectable_label(s.marker == m, n).clicked() {
                        s.marker = if s.marker == m { Marker::None } else { m };
                    }
                }
                if ui.selectable_label(s.blank.is_some(), "Black (B)").clicked() {
                    s.blank = if s.blank.is_some() { None } else { Some(Color32::BLACK) };
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("End show").clicked() {
                        act = Some(0);
                    }
                    if tool(ui, icon::REDO, "Restart the timer", false, true) {
                        self.show.as_mut().unwrap().began = now;
                    }
                    let t = (now - began).max(0.0) as u64;
                    ui.label(RichText::new(format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)).size(20.0).monospace());
                });
            });
            ui.add_space(4.0);
        });
        let next = (cur + 1..self.doc.slides.len()).find(|i| !self.doc.slides[*i].hidden);
        egui::Panel::right("presenter side").default_size(ui.available_width() * 0.36).show(ui, |ui| {
            ui.strong("Next slide");
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(vec2(w, w * self.doc.height / self.doc.width), Sense::hover());
            match next {
                Some(n) => {
                    if let Some(t) = self.thumb(&ctx, n, (w * ctx.pixels_per_point()).round() as u32) {
                        image(ui.painter(), t, r, 1.0);
                    }
                }
                None => {
                    ui.painter().rect_filled(r, 0.0, Color32::BLACK);
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "End of show", egui::FontId::proportional(16.0), Color32::GRAY);
                }
            }
            ui.add_space(8.0);
            ui.strong("Notes");
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let n = &self.doc.slides[cur].notes;
                if n.trim().is_empty() { ui.weak("No notes for this slide") } else { ui.label(RichText::new(n).size(17.0)) };
            });
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let a = ui.available_rect_before_wrap();
            let k = (a.width() / self.doc.width).min(a.height() / self.doc.height);
            let r = Rect::from_min_size(a.min, vec2(self.doc.width, self.doc.height) * k);
            let p = ui.painter().clone();
            // Without a separate audience window this view keeps the show running itself.
            let clock = ctx.embed_viewports();
            self.play(ui, &p, r, clock);
            p.rect_stroke(r, 0.0, Line::new(1.0, c32(Color::theme(TX).alpha(0.4), &self.doc.theme)), egui::StrokeKind::Outside);
        });
        match act {
            Some(1) => self.advance(&ctx),
            Some(-1) => self.retreat(&ctx),
            Some(_) => self.end_show(&ctx),
            None => {}
        }
    }
}

fn image(p: &egui::Painter, t: egui::TextureId, r: Rect, alpha: f32) {
    p.image(t, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_white_alpha((alpha * 255.0) as u8));
}

/// One frame of a transition; `f` runs from 0 to 1.
pub(super) fn blend(p: &egui::Painter, r: Rect, old: egui::TextureId, new: egui::TextureId, t: &Transition, f: f32) {
    let e = motion::smooth(f);
    let size = r.size();
    // Unit vector from the slide towards the side the new one comes from.
    let d = match t.dir {
        Dir::Left => vec2(-1.0, 0.0),
        Dir::Right => vec2(1.0, 0.0),
        Dir::Up => vec2(0.0, -1.0),
        Dir::Down => vec2(0.0, 1.0),
    };
    let part = |tex, c: Rect| p.with_clip_rect(c.intersect(p.clip_rect())).image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    // Pieces of the slide, given as fractions of it.
    let tiles = |tex, tiles: &mut dyn Iterator<Item = [f32; 4]>| {
        let mut m = egui::Mesh::with_texture(tex);
        for [x0, y0, x1, y1] in tiles {
            let uv = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1));
            m.add_rect_with_uv(Rect::from_min_max(r.min + uv.min.to_vec2() * size, r.min + uv.max.to_vec2() * size), uv, Color32::WHITE);
        }
        p.add(m);
    };
    // A slice of the slide around its middle, from the top clockwise.
    let fan = |tex, turn: f32, radius: f32| {
        let mut m = egui::Mesh::with_texture(tex);
        let mut at = |pos: Pos2| m.vertices.push(egui::epaint::Vertex { pos, uv: ((pos - r.min) / size).to_pos2(), color: Color32::WHITE });
        let n = 96;
        at(r.center());
        for i in 0..=n {
            let a = turn * std::f32::consts::TAU * i as f32 / n as f32;
            at(r.center() + vec2(a.sin(), -a.cos()) * radius);
        }
        (1..=n).for_each(|i| m.add_triangle(0, i, i + 1));
        p.with_clip_rect(r.intersect(p.clip_rect())).add(m);
    };
    match t.kind {
        // A morph is drawn as a slide of its own.
        TransKind::None | TransKind::Morph => image(p, new, r, 1.0),
        TransKind::Fade => {
            image(p, old, r, 1.0);
            image(p, new, r, f);
        }
        TransKind::Push => {
            image(p, old, r.translate(-d * size * e), 1.0);
            image(p, new, r.translate(d * size * (1.0 - e)), 1.0);
        }
        TransKind::Cover => {
            image(p, old, r, 1.0);
            image(p, new, r.translate(d * size * (1.0 - e)), 1.0);
        }
        TransKind::Uncover => {
            image(p, new, r, 1.0);
            image(p, old, r.translate(-d * size * e), 1.0);
        }
        TransKind::Wipe => {
            image(p, old, r, 1.0);
            part(new, r.translate(d * size * (1.0 - e)).intersect(r));
        }
        TransKind::Split => {
            image(p, old, r, 1.0);
            part(new, Rect::from_center_size(r.center(), vec2(size.x * e, size.y)));
        }
        TransKind::Zoom => {
            image(p, old, r, 1.0);
            image(p, new, Rect::from_center_size(r.center(), size * (0.3 + 0.7 * e)), f);
        }
        TransKind::Circle => {
            image(p, old, r, 1.0);
            fan(new, 1.0, size.length() * 0.505 * e);
        }
        TransKind::Clock => {
            image(p, old, r, 1.0);
            fan(new, e, size.length());
        }
        TransKind::Blinds => {
            image(p, old, r, 1.0);
            let n = 8;
            tiles(new, &mut (0..n).map(|i| {
                // Each slat opens from the side the new slide comes from.
                let (a, w) = (i as f32 / n as f32, 1.0 / n as f32);
                let (a, z) = if d.x + d.y < 0.0 { (a, a + w * e) } else { (a + w * (1.0 - e), a + w) };
                if d.x != 0.0 { [a, 0.0, z, 1.0] } else { [0.0, a, 1.0, z] }
            }));
        }
        TransKind::Checker => {
            image(p, old, r, 1.0);
            let (nx, ny) = (8, 6);
            tiles(new, &mut (0..nx * ny).map(|i| {
                let (x, y) = (i % nx, i / nx);
                let open = (f * 2.0 - ((x + y) % 2) as f32).clamp(0.0, 1.0);
                let (w, h) = (1.0 / nx as f32, 1.0 / ny as f32);
                [x as f32 * w, y as f32 * h, (x as f32 + open) * w, (y + 1) as f32 * h]
            }));
        }
        TransKind::Dissolve => {
            image(p, old, r, 1.0);
            let (nx, ny) = (64u32, 36);
            // An even scattering that is the same in every frame.
            let order = |i: u32| (i.wrapping_mul(2654435761) ^ (i.wrapping_mul(40503) << 7)).wrapping_mul(2246822519) >> 8;
            tiles(new, &mut (0..nx * ny).filter(|i| (order(*i) as f32 / (1u32 << 24) as f32) < f).map(|i| {
                let (x, y) = ((i % nx) as f32, (i / nx) as f32);
                [x / nx as f32, y / ny as f32, (x + 1.0) / nx as f32, (y + 1.0) / ny as f32]
            }));
        }
        TransKind::Flip => {
            // The slide turns around like a card, away from the side it is pushed on.
            let (tex, turn) = if e < 0.5 { (old, e) } else { (new, e - 1.0) };
            let (sin, cos) = (turn * std::f32::consts::PI * (d.x + d.y)).sin_cos();
            let across = d.x != 0.0;
            let mut m = egui::Mesh::with_texture(tex);
            let n = 48;
            for i in 0..=n {
                let u = i as f32 / n as f32;
                let near = 1.0 / (1.0 + (u - 0.5) * sin * 0.7);
                for v in [0.0, 1.0] {
                    let (a, b) = ((u - 0.5) * cos * near, (v - 0.5) * near);
                    let (at, uv) = if across { (vec2(a, b), pos2(u, v)) } else { (vec2(b, a), pos2(v, u)) };
                    m.vertices.push(egui::epaint::Vertex { pos: r.center() + at * size, uv, color: Color32::WHITE });
                }
                if i > 0 {
                    let k = i * 2;
                    m.add_triangle(k - 2, k - 1, k);
                    m.add_triangle(k - 1, k + 1, k);
                }
            }
            p.add(m);
        }
    }
}

/// Mouse wheel movement of this frame, one notch at a time.
trait Wheel {
    fn raw_scroll_delta_y(&self) -> f32;
}
impl Wheel for egui::InputState {
    fn raw_scroll_delta_y(&self) -> f32 {
        self.events.iter().map(|e| if let egui::Event::MouseWheel { delta, .. } = e { delta.y } else { 0.0 }).sum()
    }
}

