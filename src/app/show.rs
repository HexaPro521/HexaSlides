//! The slide show: steps, animations, transitions and the presenter's view.
use super::App;
use super::widgets::{BLUE, c32, icon, tool};
use crate::model::*;
use crate::render::{ElMod, Opts, Shown, View};
use eframe::egui::{self, Color32, Key, Pos2, Rect, RichText, Sense, Stroke as Line, Ui, Vec2, ViewportBuilder, ViewportCommand, ViewportId, pos2, vec2};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Marker {
    None,
    Laser,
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
    presenter: bool,
    windowed: bool,
    typed: String,
    pointer_moved: f64,
    seen: bool,
    /// Whether the browser was showing the page full screen.
    #[cfg(target_arch = "wasm32")]
    full: bool,
}

/// State of every animated element at a moment `t` seconds into a step.
pub fn state(doc: &Document, slide: &Slide, step: usize, t: f32) -> HashMap<Id, ElMod> {
    let mut out: HashMap<Id, ElMod> = HashMap::new();
    // What enters later is hidden at first.
    let mut seen = vec![];
    for a in slide.anims.iter().filter(|a| !a.emphasis()) {
        if !seen.contains(&a.target) {
            seen.push(a.target);
            if !a.exit {
                out.insert(a.target, ElMod { alpha: 0.0, ..Default::default() });
            }
        }
    }
    for (n, s) in slide.steps().iter().enumerate().take(step + 1) {
        for (i, start) in s {
            let a = &slide.anims[*i];
            let time = if n < step { f32::MAX } else { t - start };
            if time < 0.0 {
                continue;
            }
            let len = a.length();
            let p = if len <= 0.0 { 1.0 } else { (time / len).min(1.0) };
            let Some(e) = slide.el(a.target) else { continue };
            let mut m = ElMod::default();
            if a.emphasis() {
                // Emphasis plays on top of whatever state the element is in.
                m = out.get(&a.target).copied().unwrap_or_default();
                match a.effect {
                    Effect::Pulse => m.scale = 1.0 + 0.12 * (p * std::f32::consts::PI).sin(),
                    _ => m.rot = if p < 1.0 { ease(p) * 360.0 } else { 0.0 },
                }
                out.insert(a.target, m);
                continue;
            }
            // `v` is how much of the element is there: 0 to 1 when entering, 1 to 0 when leaving.
            let v = if a.exit { 1.0 - p } else { p };
            if v <= 0.0 {
                m.alpha = 0.0;
            } else if v < 1.0 {
                match a.effect {
                    Effect::Fade => m.alpha = v,
                    Effect::Zoom => m.scale = ease(v),
                    Effect::Wipe => {
                        m.clip = Some(match a.dir {
                            Dir::Left => [-0.1, -0.1, v, 1.1],
                            Dir::Right => [1.0 - v, -0.1, 1.1, 1.1],
                            Dir::Up => [-0.1, -0.1, 1.1, v],
                            Dir::Down => [-0.1, 1.0 - v, 1.1, 1.1],
                        })
                    }
                    Effect::Fly => {
                        let b = e.bounds();
                        let q = 1.0 - ease(v);
                        match a.dir {
                            Dir::Left => m.dx = -b[2] * q,
                            Dir::Right => m.dx = (doc.width - b[0]) * q,
                            Dir::Up => m.dy = -b[3] * q,
                            Dir::Down => m.dy = (doc.height - b[1]) * q,
                        }
                    }
                    _ => {}
                }
            }
            out.insert(a.target, m);
        }
    }
    out
}
fn ease(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}
/// How long a step takes until everything in it has finished.
pub fn length(slide: &Slide, step: usize) -> f32 {
    slide.steps().get(step).map_or(0.0, |s| s.iter().map(|(i, t)| t + slide.anims[*i].length()).fold(0.0, f32::max))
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
        let mods = state(&self.doc, &slide, s.step, if t < 0.0 { -1.0 } else { t });
        let view = View { scale: px.0 as f32 / self.doc.width, x: 0.0, y: 0.0 };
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
        if s.marker == Marker::Laser || now - s.pointer_moved > 2.0 {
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
            self.show_texture(&ctx, px, now);
            let s = self.show.as_mut().unwrap();
            if s.transition.as_ref().is_some_and(|(t, at)| now - at >= t.dur as f64) {
                s.transition = None;
                s.from = None;
            }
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
                    let hit = hit.filter(|e| mods.get(&e.id).is_none_or(|m| m.alpha > 0.0) && !s.ended && s.blank.is_none());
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
                if ui.add(egui::Button::new(RichText::new("Next").color(Color32::WHITE)).fill(BLUE).min_size(vec2(90.0, 0.0))).clicked() {
                    act = Some(1);
                }
                ui.label(format!("Slide {} of {}", cur + 1, self.doc.slides.len()));
                if steps > 0 {
                    ui.weak(format!("{steps} more click(s) on this slide"));
                }
                let s = self.show.as_mut().unwrap();
                ui.separator();
                for (m, n) in [(Marker::Laser, "Laser (L)"), (Marker::Pen, "Pen (D)")] {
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
fn blend(p: &egui::Painter, r: Rect, old: egui::TextureId, new: egui::TextureId, t: &Transition, f: f32) {
    let e = f * f * (3.0 - 2.0 * f);
    let size = r.size();
    // Unit vector from the slide towards the side the new one comes from.
    let d = match t.dir {
        Dir::Left => vec2(-1.0, 0.0),
        Dir::Right => vec2(1.0, 0.0),
        Dir::Up => vec2(0.0, -1.0),
        Dir::Down => vec2(0.0, 1.0),
    };
    let part = |tex, c: Rect| p.with_clip_rect(c.intersect(p.clip_rect())).image(tex, r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    match t.kind {
        TransKind::None => image(p, new, r, 1.0),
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steps_and_states() {
        let mut s = Slide::default();
        s.elements = (0..2).map(|i| Element::shape(Geom::Rect, i as f32 * 100.0, 0.0, 50.0, 50.0)).collect();
        let (a, b) = (s.elements[0].id, s.elements[1].id);
        let an = |target, effect, exit, trigger| Anim { target, effect, exit, dir: Dir::Left, trigger, dur: 1.0, delay: 0.0 };
        s.anims = vec![an(a, Effect::Fade, false, Trigger::Click), an(b, Effect::Fly, false, Trigger::After), an(a, Effect::Fade, true, Trigger::Click)];
        assert_eq!(s.steps(), vec![vec![], vec![(0, 0.0), (1, 1.0)], vec![(2, 0.0)]]);
        assert_eq!(length(&s, 1), 2.0);
        let d = Document::default();
        let at = |step, t| state(&d, &s, step, t);
        assert_eq!((at(0, 9.0)[&a].alpha, at(0, 9.0)[&b].alpha), (0.0, 0.0));
        assert_eq!((at(1, 0.5)[&a].alpha, at(1, 0.5)[&b].alpha), (0.5, 0.0));
        assert!(at(1, 1.2)[&b].dx < 0.0);
        assert_eq!(at(1, 5.0)[&b], ElMod::default());
        assert_eq!((at(2, 1.0)[&a].alpha, at(2, 1.0)[&b].alpha), (0.0, 1.0));
    }
}
