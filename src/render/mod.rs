//! Draws slides. The canvas, thumbnails, slide show, picture export and PDF export all go
//! through `Renderer::draw_slide`, which uses one of three engines: Direct2D on Windows, the
//! canvas of the browser in the web version, and Skia everywhere else (or on Windows with the `skia` feature, to compare the two).
use crate::geom;
use crate::layouts;
use crate::model::*;
use crate::textedit::Pos;
use std::collections::{HashMap, HashSet};

#[cfg(not(portable))]
#[path = "d2d.rs"]
mod gfx;
#[cfg(all(portable, not(target_arch = "wasm32")))]
#[path = "skia.rs"]
mod gfx;
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod gfx;

mod shown;

pub use gfx::{Error, pdf};
pub use shown::Shown;
#[cfg(not(target_arch = "wasm32"))]
pub use shown::best_adapter;
use gfx::{Gfx, Image, Path};
type Result<T> = std::result::Result<T, Error>;

/// Family names with the weights each family has.
type FaceList = Vec<(String, HashSet<i32>)>;

/// x' = a x + c y + x0, y' = b x + d y + y0
#[derive(Clone, Copy)]
struct Mat {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    x: f32,
    y: f32,
}
impl Mat {
    const ID: Self = Self { a: 1.0, b: 0.0, c: 0.0, d: 1.0, x: 0.0, y: 0.0 };
}
enum Paint {
    Solid([f32; 4]),
    Linear { from: (f32, f32), to: (f32, f32), stops: Vec<(f32, [f32; 4])> },
    Radial { center: (f32, f32), radii: (f32, f32), stops: Vec<(f32, [f32; 4])> },
}
/// The shadow of a group.
struct Shade {
    sigma: f32,
    color: [f32; 4],
    offset: (f32, f32),
}
/// Text of one style. `len` counts UTF-16 units; `full` is the size before `script` shrinks it.
struct Span<'a> {
    len: u32,
    family: &'a str,
    weight: i32,
    full: f32,
    script: i8,
    italic: bool,
    underline: bool,
    strike: bool,
    color: [f32; 4],
}
impl Span<'_> {
    fn size(&self) -> f32 {
        (self.full * if self.script != 0 { 0.65 } else { 1.0 }).max(0.5)
    }
}
/// How a paragraph is set. `line` is the line spacing, 1 being single.
struct Block {
    width: f32,
    align: Align,
    line: f32,
    tab: f32,
    wrap: bool,
}
/// How far raised or lowered text moves down.
fn shift(script: i8, size: f32) -> f32 {
    match script {
        1 => -size * 0.33,
        -1 => size * 0.12,
        _ => 0.0,
    }
}
/// Lengths of dashes and gaps, in line widths.
fn dashes(d: Dash) -> Option<&'static [f32]> {
    match d {
        Dash::Solid => None,
        Dash::Dash => Some(&[4.0, 3.0]),
        Dash::Dot => Some(&[1.0, 2.0]),
        Dash::DashDot => Some(&[4.0, 3.0, 1.0, 3.0]),
        Dash::LongDash => Some(&[8.0, 3.0]),
    }
}
/// Whether the figure that `rest` continues is closed.
fn closes(rest: &[PathCmd]) -> bool {
    rest.iter().take_while(|c| !matches!(c, PathCmd::M(..))).any(|c| *c == PathCmd::Z)
}

/// Places the slide on the target: pixel = slide point * scale + (x, y).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub scale: f32,
    pub x: f32,
    pub y: f32,
}

/// Momentary change to an element while it is being animated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ElMod {
    pub alpha: f32,
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    /// Width, on top of `scale`.
    pub wide: f32,
    pub rot: f32,
    /// Visible part of the element, as fractions: left, top, right, bottom.
    pub clip: Option<[f32; 4]>,
}
impl Default for ElMod {
    fn default() -> Self {
        Self { alpha: 1.0, dx: 0.0, dy: 0.0, scale: 1.0, wide: 1.0, rot: 0.0, clip: None }
    }
}

/// Changes to elements, or to single paragraphs of them.
pub type Mods = HashMap<(Id, Option<usize>), ElMod>;

/// What to draw of an element.
#[derive(Clone, Copy)]
enum Part<'a> {
    /// Everything but these paragraphs.
    Without(&'a [(usize, ElMod)]),
    Paragraph(usize),
}

#[derive(Default)]
pub struct Opts<'a> {
    /// Show hints in empty placeholders (editor only).
    pub prompts: bool,
    pub mods: Option<&'a Mods>,
    /// Text being edited: drawn literally, without its hint.
    pub editing: Option<(Id, Option<(usize, usize)>)>,
}

fn mat(a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) -> Mat {
    Mat { a, b, c, d, x, y }
}
/// First `a`, then `b`.
fn mul(a: &Mat, b: &Mat) -> Mat {
    mat(
        a.a * b.a + a.b * b.c,
        a.a * b.b + a.b * b.d,
        a.c * b.a + a.d * b.c,
        a.c * b.b + a.d * b.d,
        a.x * b.a + a.y * b.c + b.x,
        a.x * b.b + a.y * b.d + b.y,
    )
}

/// Left margin and hanging indent of a paragraph whose text has this size.
pub fn indent(p: &Para, size: f32) -> (f32, f32) {
    let hang = if p.list == List::None { 0.0 } else { (size * 0.95).clamp(11.0, 42.0) };
    (p.level as f32 * 24.0 + hang, hang)
}

pub struct LaidPara {
    layout: gfx::Layout,
    marker: Option<gfx::Layout>,
    pub x: f32,
    pub y: f32,
    pub h: f32,
    marker_x: f32,
    /// UTF-16 offset of every character, plus the end.
    offs: Vec<u32>,
}
/// A laid out text body; coordinates are relative to the element's box.
pub struct LaidText {
    pub paras: Vec<LaidPara>,
    /// Height of the text including insets.
    pub height: f32,
    pub scale: f32,
}

impl LaidText {
    /// Caret position: x, top, height.
    pub fn caret(&self, p: Pos) -> (f32, f32, f32) {
        let q = &self.paras[p.para.min(self.paras.len() - 1)];
        let off = q.offs[p.ch.min(q.offs.len() - 1)];
        let (x, y, h) = q.layout.caret(off);
        (q.x + x, q.y + y, h)
    }
    pub fn hit(&self, x: f32, y: f32) -> Pos {
        let i = self.paras.iter().rposition(|p| y >= p.y).unwrap_or(0);
        let q = &self.paras[i];
        let off = q.layout.hit(x - q.x, (y - q.y).clamp(0.5, (q.h - 0.5).max(0.5)));
        Pos::new(i, q.offs.iter().position(|o| *o >= off).unwrap_or(q.offs.len() - 1))
    }
    /// Boxes (x, y, w, h) covering the text between two positions.
    pub fn rects(&self, a: Pos, z: Pos) -> Vec<[f32; 4]> {
        let (a, z) = (a.min(z), a.max(z));
        let mut out = vec![];
        for i in a.para..=z.para.min(self.paras.len() - 1) {
            let q = &self.paras[i];
            let last = q.offs.len() - 1;
            let s = q.offs[if i == a.para { a.ch.min(last) } else { 0 }];
            let e = q.offs[if i == z.para { z.ch.min(last) } else { last }];
            out.extend(q.layout.rects(s, e - s).iter().map(|r| [q.x + r[0], q.y + r[1], r[2], r[3]]));
            if i < z.para {
                // Show that the line break is part of the selection.
                let (x, y, h) = self.caret(Pos::new(i, last));
                out.push([x, y, h * 0.25, h]);
            }
        }
        out
    }
    /// The position one line up or down from `p`, keeping horizontal position `x`.
    pub fn vertical(&self, p: Pos, x: f32, down: bool) -> Option<Pos> {
        let (_, y, h) = self.caret(p);
        let q = &self.paras[p.para];
        if down {
            let ny = y + h * 1.02 + 1.0;
            if ny > q.y + q.h {
                let n = self.paras.get(p.para + 1)?;
                return Some(self.hit(x, n.y + 1.0));
            }
            Some(self.hit(x, ny))
        } else {
            if y - 1.0 < q.y {
                let n = &self.paras[p.para.checked_sub(1)?];
                return Some(self.hit(x, n.y + n.h - 1.0));
            }
            Some(self.hit(x, y - 1.0))
        }
    }
}

/// PowerPoint spaces lines at 1.2 times the font size, whatever the font asks for.
const LINE_HEIGHT: f32 = 1.2;
/// Families such as "Segoe UI Semibold" are weights of "Segoe UI" to the text engines.
const WEIGHTS: [(&str, i32); 6] = [(" Semilight", 350), (" Light", 300), (" Medium", 500), (" Semibold", 600), (" SemiBold", 600), (" Black", 900)];

pub struct Renderer {
    g: Gfx,
    images: HashMap<String, Option<Image>>,
    world: Mat,
    /// Names offered to the user, weights included.
    fonts: Vec<String>,
    families: HashSet<String>,
    shared: Option<shown::Shared>,
    /// Which engine this is, as textures belong to the one they were made for.
    engine: u64,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        Ok(Self::with(Gfx::new()?))
    }
    fn with(g: Gfx) -> Self {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let engine = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (families, fonts) = font_names(g.faces());
        Self { g, images: HashMap::new(), world: Mat::ID, fonts, families, shared: None, engine }
    }
    pub fn fonts(&self) -> &[String] {
        &self.fonts
    }
    /// Splits a font name into the family and weight the engines know it by.
    fn family<'a>(&self, name: &'a str) -> (&'a str, i32) {
        let split = WEIGHTS.iter().find_map(|(s, w)| Some((name.strip_suffix(s)?, *w)));
        // A missing font keeps its weight, so that its replacement gets it.
        split.filter(|(f, _)| self.families.contains(*f) || !self.families.contains(name)).unwrap_or((name, 400))
    }

    // ---------- targets ----------

    /// Renders a slide to premultiplied RGBA pixels.
    pub fn render(&mut self, doc: &Document, index: usize, w: u32, h: u32, view: View, opts: &Opts) -> Result<Vec<u8>> {
        let (w, h) = (w.clamp(1, 16384), h.clamp(1, 16384));
        self.g.begin(w, h)?;
        let drawn = self.draw_slide(doc, index, view, opts);
        let px = self.g.finish();
        drawn?;
        px
    }
    /// The whole slide at a given pixel width.
    pub fn render_slide(&mut self, doc: &Document, index: usize, width: u32, opts: &Opts) -> Result<(u32, u32, Vec<u8>)> {
        let scale = width as f32 / doc.width;
        let h = (doc.height * scale).round().max(1.0) as u32;
        Ok((width, h, self.render(doc, index, width, h, View { scale, x: 0.0, y: 0.0 }, opts)?))
    }
    // ---------- slide ----------

    fn draw_slide(&mut self, doc: &Document, index: usize, view: View, opts: &Opts) -> Result<()> {
        let base = mat(view.scale, 0.0, 0.0, view.scale, view.x, view.y);
        let Some(slide) = doc.slides.get(index) else { return Ok(()) };
        self.world = base;
        self.local(&Mat::ID);
        let bg = slide.background.clone().unwrap_or(Fill::Solid(Color::theme(BG)));
        let page = geom::path(&Geom::Rect, None, doc.width, doc.height);
        let page = self.g.path(&page, false)?;
        self.fill(doc, &page, &Fill::Solid(Color::theme(BG)), doc.width, doc.height)?;
        self.fill(doc, &page, &bg, doc.width, doc.height)?;
        for e in &slide.elements {
            let m = opts.mods.and_then(|m| m.get(&(e.id, None))).copied().unwrap_or_default();
            if m.alpha > 0.0 {
                self.draw_element(doc, index, e, &base, m, opts)?;
            }
        }
        self.world = base;
        self.local(&Mat::ID);
        self.draw_footer(doc, index, slide)
    }

    fn draw_footer(&mut self, doc: &Document, index: usize, slide: &Slide) -> Result<()> {
        for (text, x, y, w, h, align, size) in footer_items(doc, index, slide) {
            self.label(doc, &text, [x, y, w, h], size, Color::theme(TX2), align, false)?;
        }
        Ok(())
    }

    fn local(&mut self, m: &Mat) {
        self.g.transform(&mul(m, &self.world));
    }

    fn draw_element(&mut self, doc: &Document, index: usize, e: &Element, base: &Mat, m: ElMod, opts: &Opts) -> Result<()> {
        let (hw, hh) = (e.w / 2.0, e.h / 2.0);
        let (s, c) = (e.rot + m.rot).to_radians().sin_cos();
        let k = m.scale.max(0.001);
        let (cx, cy) = (e.x + hw + m.dx, e.y + hh + m.dy);
        let wide = k * m.wide.max(0.001);
        // Centre the box on the origin, rotate and scale it, then move it into place.
        let place = mul(&mat(1.0, 0.0, 0.0, 1.0, -hw, -hh), &mat(c * wide, s * wide, -s * k, c * k, cx, cy));
        let world = mul(&place, base);
        let alpha = (e.opacity * m.alpha).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Ok(());
        }
        let mut paras: Vec<(usize, ElMod)> = opts.mods.into_iter().flatten().filter_map(|((id, p), m)| Some(((*id == e.id).then_some((*p)?)?, *m))).collect();
        paras.sort_by_key(|p| p.0);
        self.draw_part(doc, index, e, &world, alpha, m, Part::Without(&paras), None, opts)?;
        let Kind::Shape(shape) = &e.kind else { return Ok(()) };
        if paras.iter().all(|p| p.1.alpha <= 0.0) || shape.geom == Geom::Line {
            return Ok(());
        }
        let laid = self.lay_shape(doc, &with_number(&shape.text, doc.number(index), false), shape, e.w, e.h)?;
        for (i, pm) in paras {
            let Some(l) = laid.paras.get(i).filter(|_| pm.alpha > 0.0) else { continue };
            // A paragraph moves around its own middle.
            let lines = l.layout.rects(0, *l.offs.last().unwrap());
            let left = lines.iter().map(|r| l.x + r[0]).fold(if l.marker.is_some() { l.marker_x } else { f32::MAX }, f32::min).min(e.w);
            let right = lines.iter().map(|r| l.x + r[0] + r[2]).fold(left + 1.0, f32::max);
            let b = [left, l.y, right, l.y + l.h];
            let (mx, my) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
            let (s, c) = pm.rot.to_radians().sin_cos();
            let (k, wide) = (pm.scale.max(0.001), pm.scale.max(0.001) * pm.wide.max(0.001));
            let d = rotate((pm.dx, pm.dy), -(e.rot + m.rot));
            let own = mul(&mat(1.0, 0.0, 0.0, 1.0, -mx, -my), &mat(c * wide, s * wide, -s * k, c * k, mx + d.0, my + d.1));
            self.draw_part(doc, index, e, &mul(&own, &world), alpha * pm.alpha, pm, Part::Paragraph(i), Some(b), opts)?;
        }
        Ok(())
    }

    /// Draws an element, or a paragraph in the box `b` of it, with everything that applies to it as a whole.
    #[allow(clippy::too_many_arguments)]
    fn draw_part(&mut self, doc: &Document, index: usize, e: &Element, world: &Mat, alpha: f32, m: ElMod, part: Part, b: Option<[f32; 4]>, opts: &Opts) -> Result<()> {
        // The text of a filled shape casts no shadow of its own.
        let shadow = e.shadow.as_ref().filter(|_| b.is_none() || matches!(&e.kind, Kind::Shape(s) if s.fill == Fill::None));
        let world = *world;
        if shadow.is_none() && alpha >= 1.0 && m.clip.is_none() {
            self.world = world;
            return self.draw_content(doc, index, e, part, opts);
        }
        // Shadows, transparency and clipping apply to the element as a whole, so record it first.
        self.g.begin_group(&world)?;
        self.world = Mat::ID;
        let drawn = self.draw_content(doc, index, e, part, opts);
        self.world = world;
        let b = b.unwrap_or([0.0, 0.0, e.w, e.h]);
        let clip = m.clip.map(|c| [b[0] + c[0] * (b[2] - b[0]), b[1] + c[1] * (b[3] - b[1]), b[0] + c[2] * (b[2] - b[0]), b[1] + c[3] * (b[3] - b[1])]);
        let shade = shadow.map(|s| Shade {
            sigma: (s.blur * 0.5).max(0.0),
            color: s.color.resolve(&doc.theme),
            offset: rotate(rotate((s.dist, 0.0), s.angle), -(e.rot + m.rot)),
        });
        self.g.end_group(&world, alpha, clip, shade)?;
        drawn
    }

    fn draw_content(&mut self, doc: &Document, index: usize, e: &Element, part: Part, opts: &Opts) -> Result<()> {
        if let (Part::Paragraph(i), Kind::Shape(s)) = (part, &e.kind) {
            self.local(&Mat::ID);
            let text = with_number(&s.text, doc.number(index), false);
            let l = self.lay_shape(doc, &text, s, e.w, e.h)?;
            return self.draw_paras(doc, &text, &l, |n| n == i);
        }
        let sx = if e.flip_h { -1.0 } else { 1.0 };
        let sy = if e.flip_v { -1.0 } else { 1.0 };
        let flip = mat(sx, 0.0, 0.0, sy, if e.flip_h { e.w } else { 0.0 }, if e.flip_v { e.h } else { 0.0 });
        self.local(&flip);
        match &e.kind {
            Kind::Shape(s) => {
                let path = geom::path(&s.geom, s.adj, e.w, e.h);
                let hollow = matches!(s.geom, Geom::Cylinder | Geom::Arc | Geom::Line);
                let g = self.g.path(&path, hollow)?;
                self.fill(doc, &g, &s.fill, e.w, e.h)?;
                self.outline(doc, &g, &path, &s.stroke)?;
                self.local(&Mat::ID);
                if s.geom == Geom::Line {
                    return Ok(());
                }
                let editing = opts.editing.is_some_and(|x| x.0 == e.id);
                if opts.prompts && !editing && e.is_prompt() {
                    let mut hint = s.text.clone();
                    hint.paras.truncate(1);
                    let r = &mut hint.paras[0].runs[0];
                    r.text = layouts::prompt(e.placeholder.unwrap()).into();
                    r.style.color.alpha *= 0.45;
                    let l = self.lay_shape(doc, &hint, s, e.w, e.h)?;
                    return self.draw_text(doc, &hint, &l);
                }
                if !s.text.is_empty() {
                    let text = with_number(&s.text, doc.number(index), editing);
                    let l = self.lay_shape(doc, &text, s, e.w, e.h)?;
                    let Part::Without(gone) = part else { return Ok(()) };
                    self.draw_paras(doc, &text, &l, |n| gone.iter().all(|g| g.0 != n))?;
                }
            }
            Kind::Picture(p) => {
                let path = geom::path(&p.geom, p.adj, e.w, e.h);
                let g = self.g.path(&path, false)?;
                self.picture(doc, &g, &p.media, p.crop, e.w, e.h)?;
                self.outline(doc, &g, &path, &p.stroke)?;
                self.local(&Mat::ID);
            }
            Kind::Table(t) => {
                self.local(&Mat::ID);
                self.draw_table(doc, index, e, t, opts)?;
            }
            Kind::Chart(c) => {
                self.local(&Mat::ID);
                self.draw_chart(doc, c, e.w, e.h)?;
            }
        }
        Ok(())
    }

    // ---------- primitives ----------

    fn fill(&mut self, doc: &Document, g: &Path, f: &Fill, w: f32, h: f32) -> Result<()> {
        let ends = |stops: &[(f32, Color)]| stops.iter().map(|(p, c)| (*p, c.resolve(&doc.theme))).collect();
        let paint = match f {
            Fill::None => return Ok(()),
            Fill::Solid(c) => Paint::Solid(c.resolve(&doc.theme)),
            Fill::Picture(m) => {
                let crop = self.cover_crop(doc, m, w, h);
                return self.picture(doc, g, m, crop, w, h);
            }
            Fill::Gradient { stops, radial: true, .. } => Paint::Radial { center: (w / 2.0, h / 2.0), radii: (w * 0.7072, h * 0.7072), stops: ends(stops) },
            Fill::Gradient { stops, angle, .. } => {
                let (sn, cs) = angle.to_radians().sin_cos();
                let half = (cs.abs() * w + sn.abs() * h) / 2.0;
                Paint::Linear { from: (w / 2.0 - cs * half, h / 2.0 - sn * half), to: (w / 2.0 + cs * half, h / 2.0 + sn * half), stops: ends(stops) }
            }
        };
        self.g.fill(g, &paint)
    }

    fn outline(&mut self, doc: &Document, g: &Path, path: &[PathCmd], s: &Stroke) -> Result<()> {
        let Some(color) = s.color.filter(|_| s.width > 0.0) else { return Ok(()) };
        let color = color.resolve(&doc.theme);
        let ends = (s.start != Head::None || s.end != Head::None).then(|| path_ends(path)).flatten();
        let Some([(p0, t0), (p1, t1)]) = ends else {
            return self.g.stroke(g, color, s.width, s.dash);
        };
        // Pull the line back so that its square end does not poke through the arrow tip.
        let size = s.width.max(1.5) * 3.0;
        let mut path = path.to_vec();
        for (head, first, p, t) in [(s.start, true, p0, t0), (s.end, false, p1, t1)] {
            let back = match head {
                Head::Triangle => size * 0.8,
                Head::Open => s.width * 0.9,
                _ => 0.0,
            };
            let q = (p.0 - t.0 * back, p.1 - t.1 * back);
            let i = if first { 0 } else { path.len() - 1 };
            match &mut path[i] {
                PathCmd::M(x, y) | PathCmd::L(x, y) | PathCmd::C(_, _, _, _, x, y) => (*x, *y) = q,
                PathCmd::Z => {}
            }
            self.head(color, head, p, t, size, s.width)?;
        }
        let g = self.g.path(&path, true)?;
        self.g.stroke(&g, color, s.width, s.dash)
    }

    fn head(&mut self, color: [f32; 4], head: Head, p: (f32, f32), t: (f32, f32), size: f32, width: f32) -> Result<()> {
        // `t` points out of the line, `n` is perpendicular to it.
        let n = (-t.1, t.0);
        let at = |a: f32, b: f32| (p.0 - t.0 * a + n.0 * b, p.1 - t.1 * a + n.1 * b);
        let r = size / 2.0;
        let poly = |v: &[(f32, f32)], close: bool| {
            let mut c: Vec<_> = v.iter().enumerate().map(|(i, p)| if i == 0 { PathCmd::M(p.0, p.1) } else { PathCmd::L(p.0, p.1) }).collect();
            if close {
                c.push(PathCmd::Z);
            }
            c
        };
        let path = match head {
            Head::None => return Ok(()),
            Head::Triangle => poly(&[at(0.0, 0.0), at(size, r), at(size, -r)], true),
            Head::Diamond => poly(&[at(-r, 0.0), at(0.0, r), at(r, 0.0), at(0.0, -r)], true),
            Head::Open => poly(&[at(size, r), at(width * 0.5, 0.0), at(size, -r)], false),
            Head::Circle => {
                let mut v = vec![];
                geom::arc(&mut v, p.0, p.1, r, r, 0.0, 360.0, true);
                v.push(PathCmd::Z);
                v
            }
        };
        let g = self.g.path(&path, true)?;
        if head == Head::Open { self.g.stroke(&g, color, width, Dash::Solid) } else { self.g.fill(&g, &Paint::Solid(color)) }
    }

    // ---------- pictures ----------

    fn image(&mut self, doc: &Document, key: &str) -> Option<Image> {
        if let Some(b) = self.images.get(key) {
            return b.clone();
        }
        let img = doc.media.get(key).and_then(|bytes| decode(bytes)).and_then(|i| self.g.image(i));
        self.images.insert(key.into(), img.clone());
        img
    }
    /// Crop that fills a box without distorting the picture.
    fn cover_crop(&mut self, doc: &Document, key: &str, w: f32, h: f32) -> [f32; 4] {
        let Some(b) = self.image(doc, key) else { return [0.0; 4] };
        let (iw, ih) = b.size();
        cover(iw, ih, w, h)
    }

    fn picture(&mut self, doc: &Document, g: &Path, key: &str, crop: [f32; 4], w: f32, h: f32) -> Result<()> {
        let Some(bmp) = self.image(doc, key) else {
            self.g.fill(g, &Paint::Solid([0.5, 0.5, 0.5, 0.25]))?;
            return self.label(doc, "Picture can't be shown", [0.0, 0.0, w, h], 12.0, Color::theme(TX), Align::Center, false);
        };
        let (iw, ih) = bmp.size();
        self.g.picture(g, &bmp, [crop[0] * iw, crop[1] * ih, (1.0 - crop[2]) * iw, (1.0 - crop[3]) * ih], w, h)
    }

    // ---------- text ----------

    fn span<'a>(&self, doc: &'a Document, s: &'a TextStyle, len: u32, k: f32) -> Span<'a> {
        let (family, weight) = self.family(s.font.resolve(&doc.theme));
        Span {
            len,
            family,
            weight: if s.bold { weight.max(700) } else { weight },
            full: s.size * k,
            script: s.script,
            italic: s.italic,
            underline: s.underline,
            strike: s.strike,
            color: s.color.resolve(&doc.theme),
        }
    }

    pub fn lay_shape(&self, doc: &Document, text: &TextBody, s: &Shape, w: f32, h: f32) -> Result<LaidText> {
        self.lay_text(doc, text, geom::text_rect(&s.geom, s.adj, w, h))
    }

    /// Lays text out in a box (left, top, right, bottom).
    pub fn lay_text(&self, doc: &Document, t: &TextBody, r: [f32; 4]) -> Result<LaidText> {
        let avail = r[3] - r[1] - t.inset[1] - t.inset[3];
        let mut k = 1.0;
        let mut laid = self.lay_scaled(doc, t, r, k)?;
        if t.shrink && laid.1 > avail + 0.5 {
            let (mut lo, mut hi) = (0.2f32, 1.0f32);
            for _ in 0..7 {
                k = (lo + hi) / 2.0;
                if self.lay_scaled(doc, t, r, k)?.1 > avail + 0.5 { hi = k } else { lo = k }
            }
            k = lo;
            laid = self.lay_scaled(doc, t, r, k)?;
        }
        let (mut paras, h) = laid;
        let dy = r[1]
            + t.inset[1]
            + match t.anchor {
                Anchor::Top => 0.0,
                Anchor::Middle => (avail - h) / 2.0,
                Anchor::Bottom => avail - h,
            };
        paras.iter_mut().for_each(|p| p.y += dy);
        Ok(LaidText { paras, height: h + t.inset[1] + t.inset[3], scale: k })
    }

    fn lay_scaled(&self, doc: &Document, t: &TextBody, r: [f32; 4], k: f32) -> Result<(Vec<LaidPara>, f32)> {
        let mut y = 0.0;
        let mut out = vec![];
        for (i, p) in t.paras.iter().enumerate() {
            let text = p.text();
            let first = &p.runs[0].style;
            let runs: Vec<_> = p.runs.iter().map(|r| self.span(doc, &r.style, units(&r.text), k)).collect();
            let size = first.size * k;
            let (margin, hang) = indent(p, size);
            let x = r[0] + t.inset[0] + margin;
            let width = r[2] - t.inset[2] - x;
            let block = Block { width, align: p.align, line: p.line, tab: 72.0 * k, wrap: true };
            let l = self.g.layout(&text, &runs, &block)?;
            let mark = match &p.list {
                List::None => None,
                List::Bullet(b) => Some(b.clone()),
                List::Number => Some(format!("{}.", number_of(&t.paras, i))),
            };
            let marker = match mark.filter(|_| !text.is_empty()) {
                Some(b) => {
                    let mut s = first.clone();
                    (s.underline, s.strike, s.script) = (false, false, 0);
                    let span = self.span(doc, &s, units(&b), k);
                    Some(self.g.layout(&b, &[span], &Block { width: 400.0, align: Align::Left, wrap: false, ..block })?)
                }
                None => None,
            };
            // Centred and right-aligned text takes its bullet along.
            let marker_x = x - hang + if matches!(p.align, Align::Center | Align::Right) { l.left() } else { 0.0 };
            if i > 0 {
                y += p.before * k;
            }
            let mut offs = vec![0];
            let mut o = 0;
            for c in text.chars() {
                o += c.len_utf16() as u32;
                offs.push(o);
            }
            let h = l.height();
            out.push(LaidPara { layout: l, marker, x, y, h, marker_x, offs });
            y += h + if i + 1 < t.paras.len() { p.after * k } else { 0.0 };
        }
        Ok((out, y))
    }

    fn draw_text(&mut self, doc: &Document, t: &TextBody, laid: &LaidText) -> Result<()> {
        self.draw_paras(doc, t, laid, |_| true)
    }
    fn draw_paras(&mut self, doc: &Document, t: &TextBody, laid: &LaidText, which: impl Fn(usize) -> bool) -> Result<()> {
        for (_, (p, l)) in t.paras.iter().zip(&laid.paras).enumerate().filter(|(i, _)| which(*i)) {
            if let Some(m) = &l.marker {
                self.g.text(m, l.marker_x, l.y)?;
            }
            let mut at = 0;
            for r in &p.runs {
                let n = units(&r.text);
                if let Some(c) = r.style.highlight {
                    for b in l.layout.rects(at, n) {
                        self.g.fill_rect([l.x + b[0], l.y + b[1], b[2], b[3]], c.resolve(&doc.theme))?;
                    }
                }
                at += n;
            }
            self.g.text(&l.layout, l.x, l.y)?;
        }
        Ok(())
    }

    /// One line of plain text, centred vertically in a box (x, y, w, h).
    #[allow(clippy::too_many_arguments)]
    fn label(&mut self, doc: &Document, text: &str, r: [f32; 4], size: f32, color: Color, align: Align, bold: bool) -> Result<()> {
        let mut t = TextBody::new(text, TextStyle { size, color, bold, ..Default::default() }, align, Anchor::Middle);
        t.inset = [0.0; 4];
        t.paras.truncate(1);
        let l = self.lay_text(doc, &t, [r[0], r[1], r[0] + r[2], r[1] + r[3]])?;
        self.draw_text(doc, &t, &l)
    }
    /// Width of one line of plain text in the body font.
    fn measure(&self, doc: &Document, text: &str, size: f32) -> f32 {
        let s = TextStyle { size, ..Default::default() };
        let block = Block { width: 1e5, align: Align::Left, line: 1.0, tab: 72.0, wrap: false };
        self.g.layout(text, &[self.span(doc, &s, units(text), 1.0)], &block).map_or(0.0, |l| l.width())
    }

    // ---------- tables ----------

    /// Row heights after growing rows to fit their text.
    pub fn table_rows(&self, doc: &Document, t: &Table) -> Vec<f32> {
        let mut rows = t.rows.clone();
        for (r, row) in t.cells.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if cell.span.1 != 1 || cell.span.0 == 0 {
                    continue;
                }
                let w: f32 = t.cols[c..(c + cell.span.0).min(t.cols.len())].iter().sum();
                if let Ok(l) = self.lay_text(doc, &cell.text, [0.0, 0.0, w, 1.0]) {
                    rows[r] = rows[r].max(l.height);
                }
            }
        }
        rows
    }
    /// Boxes (x, y, w, h) of all visible cells.
    pub fn table_cells(&self, doc: &Document, t: &Table) -> Vec<((usize, usize), [f32; 4])> {
        let rows = self.table_rows(doc, t);
        let mut out = vec![];
        for (r, row) in t.cells.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if cell.span.0 == 0 {
                    continue;
                }
                let x: f32 = t.cols[..c].iter().sum();
                let y: f32 = rows[..r].iter().sum();
                let w: f32 = t.cols[c..(c + cell.span.0).min(t.cols.len())].iter().sum();
                let h: f32 = rows[r..(r + cell.span.1).min(rows.len())].iter().sum();
                out.push(((r, c), [x, y, w, h]));
            }
        }
        out
    }

    fn draw_table(&mut self, doc: &Document, index: usize, e: &Element, t: &Table, opts: &Opts) -> Result<()> {
        let cells = self.table_cells(doc, t);
        for ((r, c), b) in &cells {
            let fill = t.cell_fill(*r, *c);
            self.local(&mat(1.0, 0.0, 0.0, 1.0, b[0], b[1]));
            let g = self.g.path(&geom::path(&Geom::Rect, None, b[2], b[3]), false)?;
            self.fill(doc, &g, &fill, b[2], b[3])?;
            if let Some(color) = t.border.color.filter(|_| t.border.width > 0.0) {
                self.g.stroke(&g, color.resolve(&doc.theme), t.border.width, t.border.dash)?;
            }
        }
        for ((r, c), b) in &cells {
            self.local(&mat(1.0, 0.0, 0.0, 1.0, b[0], b[1]));
            let editing = opts.editing == Some((e.id, Some((*r, *c))));
            let text = with_number(&t.cells[*r][*c].text, doc.number(index), editing);
            if !text.is_empty() {
                let l = self.lay_text(doc, &text, [0.0, 0.0, b[2], b[3]])?;
                self.draw_text(doc, &text, &l)?;
            }
        }
        self.local(&Mat::ID);
        Ok(())
    }

    // ---------- charts ----------

    fn draw_path(&mut self, doc: &Document, path: &[PathCmd], color: Color, width: Option<f32>) -> Result<()> {
        let g = self.g.path(path, width.is_some())?;
        let color = color.resolve(&doc.theme);
        match width {
            Some(w) => self.g.stroke(&g, color, w, Dash::Solid),
            None => self.g.fill(&g, &Paint::Solid(color)),
        }
    }
    fn draw_box(&mut self, doc: &Document, r: [f32; 4], color: Color) -> Result<()> {
        self.g.fill_rect(r, color.resolve(&doc.theme))
    }

    fn draw_chart(&mut self, doc: &Document, c: &Chart, w: f32, h: f32) -> Result<()> {
        let (fs, lh) = (c.size, c.size * 1.5);
        let (mut top, mut bottom) = (0.0, h);
        if !c.title.is_empty() {
            self.label(doc, &c.title, [0.0, 0.0, w, lh * 1.3], fs * 1.3, c.color, Align::Center, true)?;
            top = lh * 1.5;
        }
        if c.legend {
            let items: Vec<(String, Color)> = if c.is_round() {
                c.cats.iter().enumerate().map(|(i, n)| (n.clone(), palette(i))).collect()
            } else {
                c.series.iter().enumerate().map(|(i, s)| (s.name.clone(), c.series_color(i))).collect()
            };
            // Wrap the entries into centred rows below the chart.
            let mut rows: Vec<(f32, Vec<(String, Color, f32)>)> = vec![(0.0, vec![])];
            for (n, col) in items {
                let iw = self.measure(doc, &n, fs) + fs * 2.2;
                if rows.last().unwrap().0 + iw > w && !rows.last().unwrap().1.is_empty() {
                    rows.push((0.0, vec![]));
                }
                let row = rows.last_mut().unwrap();
                row.0 += iw;
                row.1.push((n, col, iw));
            }
            bottom -= rows.len() as f32 * lh;
            for (i, (rw, row)) in rows.into_iter().enumerate() {
                let (mut x, y) = (((w - rw) / 2.0).max(0.0), bottom + i as f32 * lh);
                for (n, col, iw) in row {
                    self.draw_box(doc, [x, y + (lh - fs * 0.7) / 2.0, fs * 0.7, fs * 0.7], col)?;
                    self.label(doc, &n, [x + fs, y, iw - fs, lh], fs, c.color, Align::Left, false)?;
                    x += iw;
                }
            }
            bottom -= lh * 0.4;
        }
        if c.series.is_empty() || c.cats.is_empty() || bottom - top < 10.0 {
            return Ok(());
        }
        if c.is_round() { self.draw_pie(doc, c, w, top, bottom) } else { self.draw_axes(doc, c, w, top, bottom) }
    }

    fn draw_pie(&mut self, doc: &Document, c: &Chart, w: f32, top: f32, bottom: f32) -> Result<()> {
        let vals: Vec<f64> = (0..c.cats.len()).map(|i| c.value(0, i).max(0.0)).collect();
        let total: f64 = vals.iter().sum();
        if total <= 0.0 {
            return Ok(());
        }
        let r = (w.min(bottom - top) / 2.0 - 2.0).max(1.0);
        let (cx, cy) = (w / 2.0, (top + bottom) / 2.0);
        let hole = if c.kind == ChartKind::Doughnut { r * 0.55 } else { 0.0 };
        let mut a = -90.0f32;
        for (i, v) in vals.iter().enumerate() {
            let sweep = (v / total * 360.0) as f32;
            if sweep <= 0.0 {
                continue;
            }
            let mut p = vec![];
            geom::arc(&mut p, cx, cy, r, r, a, sweep, true);
            if hole > 0.0 {
                geom::arc(&mut p, cx, cy, hole, hole, a + sweep, -sweep, false);
            } else if sweep < 359.99 {
                p.push(PathCmd::L(cx, cy));
            }
            p.push(PathCmd::Z);
            self.draw_path(doc, &p, palette(i), None)?;
            if vals.iter().filter(|v| **v > 0.0).count() > 1 {
                self.draw_path(doc, &p, Color::theme(BG), Some(1.5))?;
            }
            if c.labels && sweep > 12.0 {
                let mid = (a + sweep / 2.0).to_radians();
                let d = if hole > 0.0 { (r + hole) / 2.0 } else { r * 0.65 };
                let (x, y) = (cx + d * mid.cos(), cy + d * mid.sin());
                let t = format!("{:.0}%", v / total * 100.0);
                self.label(doc, &t, [x - 40.0, y - c.size, 80.0, c.size * 2.0], c.size, Color::theme(BG), Align::Center, true)?;
            }
            a += sweep;
        }
        Ok(())
    }

    fn draw_axes(&mut self, doc: &Document, c: &Chart, w: f32, top: f32, bottom: f32) -> Result<()> {
        let (fs, lh) = (c.size, c.size * 1.5);
        let (nc, ns) = (c.cats.len(), c.series.len());
        let horiz = c.kind == ChartKind::Bar;
        let (mut lo, mut hi) = (0.0f64, 0.0f64);
        for i in 0..nc {
            let (mut neg, mut pos) = (0.0, 0.0);
            for s in 0..ns {
                let v = c.value(s, i);
                if c.stacked {
                    if v < 0.0 { neg += v } else { pos += v }
                } else {
                    (neg, pos) = (v.min(neg), v.max(pos));
                }
            }
            (lo, hi) = (lo.min(neg), hi.max(pos));
        }
        let (lo, hi, step) = nice(lo, hi);
        let n = ((hi - lo) / step).round() as usize;
        let ticks: Vec<f64> = (0..=n).map(|i| lo + step * i as f64).collect();
        let widest = |r: &Self, it: Vec<String>| it.iter().map(|s| r.measure(doc, s, fs)).fold(0.0f32, f32::max);
        let left = if horiz { widest(self, c.cats.clone()).min(w * 0.3) } else { widest(self, ticks.iter().map(|t| num(*t, step)).collect()) } + fs * 0.6;
        let (x0, x1) = (left, w - fs * 0.8);
        let (y0, y1) = (top + fs * 0.6, bottom - lh);
        if x1 - x0 < 10.0 || y1 - y0 < 10.0 {
            return Ok(());
        }
        let at = |v: f64| {
            let f = ((v - lo) / (hi - lo)) as f32;
            if horiz { x0 + f * (x1 - x0) } else { y1 - f * (y1 - y0) }
        };
        let faint = Color { alpha: 0.15, ..c.color };
        for t in &ticks {
            let p = at(*t);
            if c.grid {
                let r = if horiz { [p - 0.4, y0, 0.8, y1 - y0] } else { [x0, p - 0.4, x1 - x0, 0.8] };
                self.draw_box(doc, r, faint)?;
            }
            let t = num(*t, step);
            if horiz {
                self.label(doc, &t, [p - 60.0, y1, 120.0, lh], fs, c.color, Align::Center, false)?;
            } else {
                self.label(doc, &t, [-60.0, p - lh / 2.0, x0 - fs * 0.5 + 60.0, lh], fs, c.color, Align::Right, false)?;
            }
        }
        let slot = if horiz { (y1 - y0) / nc as f32 } else { (x1 - x0) / nc as f32 };
        // With many categories, name only as many as fit.
        let every = if horiz { (lh * 0.9 / slot).ceil() } else { ((widest(self, c.cats.clone()) + fs * 0.5) / slot).ceil().min(nc as f32) }.max(1.0) as usize;
        for (i, name) in c.cats.iter().enumerate().step_by(every) {
            let mid = (i as f32 + 0.5) * slot;
            if horiz {
                self.label(doc, name, [0.0, y0 + mid - lh / 2.0, x0 - fs * 0.5, lh], fs, c.color, Align::Right, false)?;
            } else {
                self.label(doc, name, [x0 + mid - 150.0, y1, 300.0, lh], fs, c.color, Align::Center, false)?;
            }
        }
        let show = |v: f64| num(v, 0.0);
        if matches!(c.kind, ChartKind::Column | ChartKind::Bar) {
            let group = slot * 0.68;
            let bw = if c.stacked { group } else { group / ns as f32 };
            for i in 0..nc {
                let (mut neg, mut pos) = (0.0f64, 0.0f64);
                for s in 0..ns {
                    let v = c.value(s, i);
                    let from = if !c.stacked { 0.0 } else if v < 0.0 { neg } else { pos };
                    if v < 0.0 { neg += v } else { pos += v }
                    let (a, b) = (at(from), at(from + v));
                    let o = i as f32 * slot + (slot - group) / 2.0 + if c.stacked { 0.0 } else { s as f32 * bw };
                    let gap = if c.stacked { 0.0 } else { (bw * 0.06).min(2.0) };
                    let r = if horiz { [a.min(b), y0 + o + gap, (a - b).abs(), bw - 2.0 * gap] } else { [x0 + o + gap, a.min(b), bw - 2.0 * gap, (a - b).abs()] };
                    self.draw_box(doc, r, c.series_color(s))?;
                    if c.labels {
                        let inside = c.stacked;
                        let col = if inside { Color::theme(BG) } else { c.color };
                        let (lx, ly) = if horiz {
                            (if inside { (a + b) / 2.0 - 60.0 } else if v < 0.0 { b - 122.0 } else { b + 4.0 }, r[1] + r[3] / 2.0 - lh / 2.0)
                        } else {
                            (r[0] + r[2] / 2.0 - 60.0, if inside { (a + b) / 2.0 - lh / 2.0 } else if v < 0.0 { b } else { b - lh })
                        };
                        let al = if !horiz || inside { Align::Center } else if v < 0.0 { Align::Right } else { Align::Left };
                        self.label(doc, &show(v), [lx, ly, 120.0, lh], fs * 0.85, col, al, false)?;
                    }
                }
            }
        } else {
            let mut below = vec![0.0f64; nc];
            for s in 0..ns {
                let vals: Vec<f64> = (0..nc).map(|i| c.value(s, i) + if c.stacked { below[i] } else { 0.0 }).collect();
                let pts: Vec<(f32, f32)> = vals.iter().enumerate().map(|(i, v)| (x0 + (i as f32 + 0.5) * slot, at(*v))).collect();
                let mut p: Vec<PathCmd> = pts.iter().enumerate().map(|(i, q)| if i == 0 { PathCmd::M(q.0, q.1) } else { PathCmd::L(q.0, q.1) }).collect();
                let col = c.series_color(s);
                if c.kind == ChartKind::Area {
                    let mut a = p.clone();
                    a.extend((0..nc).rev().map(|i| PathCmd::L(pts[i].0, at(if c.stacked { below[i] } else { 0.0 }))));
                    a.push(PathCmd::Z);
                    self.draw_path(doc, &a, Color { alpha: col.alpha * if c.stacked { 0.85 } else { 0.55 }, ..col }, None)?;
                } else {
                    for q in &pts {
                        let mut dot = vec![];
                        geom::arc(&mut dot, q.0, q.1, 3.8, 3.8, 0.0, 360.0, true);
                        dot.push(PathCmd::Z);
                        self.draw_path(doc, &dot, col, None)?;
                    }
                }
                if nc > 1 {
                    self.draw_path(doc, &std::mem::take(&mut p), col, Some(2.5))?;
                }
                if c.labels {
                    for (i, q) in pts.iter().enumerate() {
                        self.label(doc, &show(c.value(s, i)), [q.0 - 60.0, q.1 - lh - 2.0, 120.0, lh], fs * 0.85, c.color, Align::Center, false)?;
                    }
                }
                if c.stacked {
                    below = vals;
                }
            }
        }
        // Baseline at zero.
        let z = at(0.0);
        let r = if horiz { [z - 0.5, y0, 1.0, y1 - y0] } else { [x0, z - 0.5, x1 - x0, 1.0] };
        self.draw_box(doc, r, Color { alpha: 0.5, ..c.color })
    }

    // ---------- hit testing ----------

    /// Whether a slide point touches the element. `tol` is the slack around lines, in points.
    pub fn hit(&self, e: &Element, p: (f32, f32), tol: f32) -> bool {
        let (x, y) = e.to_local(p);
        let inside = x >= -tol && y >= -tol && x <= e.w + tol && y <= e.h + tol;
        let Kind::Shape(s) = &e.kind else { return inside };
        if inside && (!s.text.is_empty() || e.placeholder.is_some()) && s.geom != Geom::Line {
            return true;
        }
        let q = (if e.flip_h { e.w - x } else { x }, if e.flip_v { e.h - y } else { y });
        let hollow = matches!(s.geom, Geom::Arc | Geom::Line);
        let Ok(g) = self.g.path(&geom::path(&s.geom, s.adj, e.w, e.h), hollow) else { return inside };
        let width = s.stroke.width.max(1.0) + tol * 2.0;
        (s.fill != Fill::None && self.g.inside(&g, q)) || self.g.on_line(&g, q, width)
    }
}

/// Length in UTF-16 units, which is what the text engines count in.
fn units(s: &str) -> u32 {
    s.encode_utf16().count() as u32
}

/// End points of an open path with the outward direction at each.
#[allow(clippy::type_complexity)]
fn path_ends(p: &[PathCmd]) -> Option<[((f32, f32), (f32, f32)); 2]> {
    let mut pts = vec![];
    for (i, c) in p.iter().enumerate() {
        match *c {
            PathCmd::M(x, y) if i == 0 => pts.push((x, y)),
            PathCmd::L(x, y) => pts.push((x, y)),
            PathCmd::C(a, b, c, d, x, y) => pts.extend([(a, b), (c, d), (x, y)]),
            _ => return None,
        }
    }
    let n = pts.len();
    let dir = |tip: (f32, f32), mut others: Box<dyn Iterator<Item = &(f32, f32)> + '_>| {
        let q = others.find(|q| (tip.0 - q.0).hypot(tip.1 - q.1) > 0.01)?;
        let d = (tip.0 - q.0).hypot(tip.1 - q.1);
        Some(((tip.0 - q.0) / d, (tip.1 - q.1) / d))
    };
    let a = dir(*pts.first()?, Box::new(pts.iter()))?;
    let b = dir(pts[n - 1], Box::new(pts.iter().rev()))?;
    Some([(pts[0], a), (pts[n - 1], b)])
}

/// Crop (left, top, right, bottom fractions) that makes an iw x ih picture cover w x h.
pub fn cover(iw: f32, ih: f32, w: f32, h: f32) -> [f32; 4] {
    let (a, b) = (iw / ih.max(1.0), w / h.max(0.1));
    if a > b {
        let c = (1.0 - b / a) / 2.0;
        [c, 0.0, c, 0.0]
    } else {
        let c = (1.0 - a / b) / 2.0;
        [0.0, c, 0.0, c]
    }
}

pub fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    use image::ImageDecoder;
    let mut d = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    let turn = d.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(d).ok()?;
    if let Some(t) = turn {
        img.apply_orientation(t);
    }
    if img.width().max(img.height()) > 4096 {
        img = img.resize(4096, 4096, image::imageops::FilterType::Triangle);
    }
    Some(img.to_rgba8())
}

/// Replaces the slide number token, unless the text is being edited.
fn with_number(t: &TextBody, n: usize, editing: bool) -> TextBody {
    let mut t = t.clone();
    if !editing {
        for r in t.paras.iter_mut().flat_map(|p| &mut p.runs) {
            if r.text.contains(SLIDE_NUMBER) {
                r.text = r.text.replace(SLIDE_NUMBER, &n.to_string());
            }
        }
    }
    t
}

/// Position of a numbered paragraph in its list.
pub fn number_of(paras: &[Para], i: usize) -> usize {
    let level = paras[i].level;
    1 + paras[..i]
        .iter()
        .rev()
        .take_while(|p| p.level > level || (p.level == level && p.list == List::Number))
        .filter(|p| p.level == level)
        .count()
}

/// Footer texts of a slide: text, x, y, w, h, alignment, size.
#[allow(clippy::type_complexity)]
pub fn footer_items(doc: &Document, index: usize, slide: &Slide) -> Vec<(String, f32, f32, f32, f32, Align, f32)> {
    let f = &doc.footer;
    let mut v = vec![];
    if f.skip_title && slide.layout == Layout::Title {
        return v;
    }
    let (k, y) = ((doc.height / 540.0), doc.height - 36.0 * doc.height / 540.0);
    if f.show_text && !f.text.is_empty() {
        v.push((f.text.clone(), 60.0 * k, y, doc.width * 0.6, 22.0 * k, Align::Left, 12.0 * k));
    }
    if f.show_number {
        v.push((doc.number(index).to_string(), doc.width - 160.0 * k, y, 100.0 * k, 22.0 * k, Align::Right, 12.0 * k));
    }
    v
}

/// Rounded axis limits and tick distance.
fn nice(lo: f64, hi: f64) -> (f64, f64, f64) {
    let span = if hi - lo <= 0.0 { 1.0 } else { hi - lo };
    let raw = span / 5.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].into_iter().map(|m| m * mag).find(|s| *s >= raw * 0.999).unwrap_or(mag * 10.0);
    ((lo / step).floor() * step, ((lo + span) / step).ceil() * step, step)
}
/// Formats a number with as many decimals as the tick distance needs, and thousands separators.
fn num(v: f64, step: f64) -> String {
    let s = if step > 0.0 {
        let d = (0..6).find(|d| ((step * 10f64.powi(*d)).round() - step * 10f64.powi(*d)).abs() < 1e-6).unwrap_or(6);
        format!("{v:.*}", d as usize)
    } else {
        format!("{}", (v * 1000.0).round() / 1000.0)
    };
    let (sign, s) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
    let (int, frac) = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    let sign = if v == 0.0 { "" } else { sign };
    frac.map_or(format!("{sign}{out}"), |f| format!("{sign}{out}.{f}"))
}

/// Installed families, and the names to offer: families plus their light, semibold... weights.
fn font_names(faces: FaceList) -> (HashSet<String>, Vec<String>) {
    let (mut families, mut names) = (HashSet::new(), vec![]);
    for (name, has) in faces {
        if has.contains(&400) {
            let extra = WEIGHTS.iter().filter(|w| w.0 != " SemiBold" && has.contains(&w.1));
            names.extend(extra.map(|w| format!("{name}{}", w.0)));
        }
        families.insert(name.clone());
        names.push(name);
    }
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    (families, names)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn axis_and_numbers() {
        assert_eq!(nice(0.0, 4.5), (0.0, 5.0, 1.0));
        assert_eq!(nice(-3.0, 10.0).0, -5.0);
        assert_eq!(num(1234567.0, 1.0), "1,234,567");
        assert_eq!(num(-0.25, 0.25), "-0.25");
        assert_eq!(num(-1500.0, 500.0), "-1,500");
    }
    #[test]
    fn list_numbers() {
        let p = |l: u8, n: bool| Para { level: l, list: if n { List::Number } else { List::None }, ..Default::default() };
        let v = [p(0, true), p(1, true), p(1, true), p(0, true), p(0, false), p(0, true)];
        assert_eq!((0..6).filter(|i| *i != 4).map(|i| number_of(&v, i)).collect::<Vec<_>>(), [1, 1, 2, 2, 1]);
    }
    #[test]
    fn text_hit_testing_round_trips() {
        let r = Renderer::new().unwrap();
        let doc = Document::default();
        let t = TextBody::new("Hello 😀 world, wrapping over lines\nsecond", TextStyle::default(), Align::Left, Anchor::Top);
        let l = r.lay_text(&doc, &t, [0.0, 0.0, 120.0, 400.0]).unwrap();
        for (pi, p) in t.paras.iter().enumerate() {
            for ch in 0..p.len() {
                let (x, y, h) = l.caret(Pos::new(pi, ch));
                assert_eq!(l.hit(x + 0.5, y + h / 2.0), Pos::new(pi, ch));
            }
        }
        let below = l.vertical(Pos::new(0, 1), l.caret(Pos::new(0, 1)).0, true).unwrap();
        assert!(below.para == 0 && below.ch > 5);
        assert!(l.vertical(Pos::new(0, 0), 0.0, false).is_none());
    }

    /// Both engines must agree on what a caret, a click and a tab do.
    #[test]
    fn carets_clicks_and_tabs() {
        let r = Renderer::new().unwrap();
        let doc = Document::default();
        let st = TextStyle::default();
        let block = |align| Block { width: 400.0, align, line: 1.0, tab: 72.0, wrap: true };
        let lay = |t: &str, align| r.g.layout(t, &[r.span(&doc, &st, units(t), 1.0)], &block(align)).unwrap();

        let empty = lay("", Align::Center);
        assert!((empty.caret(0).0 - 200.0).abs() < 1.0 && empty.caret(0).2 > 5.0, "{:?}", empty.caret(0));
        assert!(empty.height() > 5.0 && empty.hit(50.0, 3.0) == 0);

        let l = lay("", Align::Right);
        assert!((l.caret(0).0 - 400.0).abs() < 1.0, "{:?}", l.caret(0));

        let l = lay("ab\u{2028}cd", Align::Left);
        let (a, b, c) = (l.caret(0), l.caret(2), l.caret(3));
        assert!(a.0 < 1.0 && b.0 > a.0 && (a.1 - b.1).abs() < 0.1, "{a:?} {b:?}");
        assert!(c.0 < 1.0 && c.1 > a.1 + 5.0, "{c:?}");
        // Clicking behind the end of a line stays on that line.
        assert_eq!((l.hit(300.0, 3.0), l.hit(300.0, c.1 + 3.0), l.hit(-5.0, c.1 + 3.0)), (2, 5, 3));
        for off in 0..=5 {
            let p = l.caret(off);
            assert_eq!(l.hit(p.0, p.1 + 3.0), off);
        }
        assert_eq!(l.rects(0, 5).len(), 2);

        let end = lay("ab\u{2028}", Align::Left);
        assert!(end.caret(3).1 > 5.0 && end.caret(3).0 < 1.0, "{:?}", end.caret(3));

        let t = lay("a\tb\tc", Align::Left);
        assert!((t.caret(2).0 - 72.0).abs() < 0.5 && (t.caret(4).0 - 144.0).abs() < 0.5, "{:?} {:?}", t.caret(2), t.caret(4));

        // Two units, one character.
        let e = lay("x\u{1F600}y", Align::Left);
        assert!(e.caret(1).0 < e.caret(3).0 && e.caret(3).0 < e.caret(4).0);
    }
}
