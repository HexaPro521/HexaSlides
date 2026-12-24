//! Drawing with the browser's own 2D canvas, for the web version.
use super::{Block, FaceList, Mat, Paint, Shade, Span};
use crate::model::{Align, Dash, PathCmd};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use std::cell::RefCell;
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;
use wasm_bindgen::{Clamped, JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d as Ctx, CanvasWindingRule::Evenodd, HtmlCanvasElement, ImageData, Path2d};

pub type Error = String;
type Result<T> = std::result::Result<T, Error>;

fn js(e: JsValue) -> Error {
    e.dyn_ref::<js_sys::Error>().map_or_else(|| format!("{e:?}"), |e| String::from(e.message()))
}

/// Figures that are open but should not be filled are only part of `line`.
#[derive(Clone)]
pub struct Path {
    area: Path2d,
    line: Path2d,
}

#[derive(Clone)]
pub struct Image(HtmlCanvasElement);
impl Image {
    pub fn size(&self) -> (f32, f32) {
        (self.0.width() as f32, self.0.height() as f32)
    }
}

/// Something to draw on. `base` comes after every transform.
struct Layer {
    el: HtmlCanvasElement,
    ctx: Ctx,
    base: Mat,
}
impl Layer {
    /// `read`: its pixels will be read, so the browser should not keep them on the graphics chip.
    fn new(w: u32, h: u32, read: bool) -> Result<Self> {
        let doc = web_sys::window().and_then(|w| w.document()).ok_or("There is no page")?;
        let el: HtmlCanvasElement = doc.create_element("canvas").map_err(js)?.unchecked_into();
        el.set_width(w);
        el.set_height(h);
        let how = js_sys::Object::new();
        js_sys::Reflect::set(&how, &"willReadFrequently".into(), &read.into()).map_err(js)?;
        let ctx: Ctx = el.get_context_with_context_options("2d", &how).map_err(js)?.ok_or("The browser has no 2D canvas")?.unchecked_into();
        // Letters keep their exact widths instead of being fitted to pixels.
        let _ = js_sys::Reflect::set(&ctx, &"textRendering".into(), &"geometricPrecision".into());
        ctx.set_image_smoothing_enabled(true);
        let _ = js_sys::Reflect::set(&ctx, &"imageSmoothingQuality".into(), &"high".into());
        Ok(Self { el, ctx, base: Mat::ID })
    }
    fn clear(&self) {
        let _ = self.ctx.reset_transform();
        self.ctx.clear_rect(0.0, 0.0, self.el.width() as f64, self.el.height() as f64);
    }
}
impl Clone for Layer {
    fn clone(&self) -> Self {
        Self { el: self.el.clone(), ctx: self.ctx.clone(), base: self.base }
    }
}

/// A texture of the window, and the canvas that is copied into it by the graphics chip.
pub struct Target {
    layer: Layer,
    texture: wgpu::Texture,
}

pub struct Gfx {
    link: Option<RenderState>,
    /// The drawing, with groups on top of it.
    layers: Vec<Layer>,
    /// Canvases of finished groups, to be used again.
    spare: Vec<Layer>,
    text: Texts,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        Ok(Self { link: None, layers: vec![], spare: vec![], text: Texts::new()? })
    }
    pub fn linked(state: &RenderState) -> Result<Self> {
        Ok(Self { link: Some(state.clone()), ..Self::new()? })
    }
    pub fn target(&mut self, texture: &wgpu::Texture, (w, h): (u32, u32)) -> Result<Target> {
        Ok(Target { layer: Layer::new(w, h, false)?, texture: texture.clone() })
    }
    pub fn begin_on(&mut self, t: &mut Target) -> Result<()> {
        t.layer.clear();
        self.layers = vec![t.layer.clone()];
        Ok(())
    }
    pub fn finish_on(&mut self, t: &mut Target) -> Result<()> {
        self.layers.clear();
        let state = self.link.as_ref().ok_or("No device is shared")?;
        let source = wgpu::CopyExternalImageSourceInfo { source: wgpu::ExternalImageSource::HTMLCanvasElement(t.layer.el.clone()), origin: wgpu::Origin2d::ZERO, flip_y: false };
        let to = wgpu::CopyExternalImageDestInfo {
            texture: &t.texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
            color_space: wgpu::PredefinedColorSpace::Srgb,
            premultiplied_alpha: true,
        };
        state.queue.copy_external_image_to_texture(&source, to, t.texture.size());
        Ok(())
    }

    fn top(&self) -> Result<&Layer> {
        self.layers.last().ok_or_else(|| "Nothing is being drawn".into())
    }
    fn ctx(&self) -> Result<&Ctx> {
        self.top().map(|l| &l.ctx)
    }

    pub fn begin(&mut self, w: u32, h: u32) -> Result<()> {
        self.layers = vec![Layer::new(w, h, true)?];
        Ok(())
    }
    /// Ends drawing and returns the premultiplied RGBA pixels.
    pub fn finish(&mut self) -> Result<Vec<u8>> {
        self.layers.truncate(1);
        let l = self.layers.pop().ok_or("The drawing was lost")?;
        let mut px = l.ctx.get_image_data(0.0, 0.0, l.el.width() as f64, l.el.height() as f64).map_err(js)?.data().0;
        for p in px.chunks_exact_mut(4).filter(|p| p[3] < 255) {
            let a = p[3] as u32;
            p[..3].iter_mut().for_each(|v| *v = ((*v as u32 * a + 127) / 255) as u8);
        }
        Ok(px)
    }

    pub fn transform(&mut self, m: &Mat) {
        if let Ok(l) = self.top() {
            let m = super::mul(m, &l.base);
            let _ = l.ctx.set_transform(m.a as f64, m.b as f64, m.c as f64, m.d as f64, m.x as f64, m.y as f64);
        }
    }

    /// An empty canvas like the one being drawn on.
    fn fresh(&mut self) -> Result<Layer> {
        let (w, h) = self.top().map(|l| (l.el.width(), l.el.height()))?;
        if let Some(i) = self.spare.iter().position(|l| (l.el.width(), l.el.height()) == (w, h)) {
            let l = self.spare.swap_remove(i);
            l.clear();
            return Ok(l);
        }
        self.spare.clear();
        Layer::new(w, h, self.link.is_none())
    }
    /// Everything until `end_group` is drawn apart, to be placed as a whole under `world`.
    pub fn begin_group(&mut self, world: &Mat) -> Result<()> {
        let base = super::mul(world, &self.top()?.base);
        let l = Layer { base, ..self.fresh()? };
        self.layers.push(l);
        Ok(())
    }
    pub fn end_group(&mut self, m: &Mat, alpha: f32, clip: Option<[f32; 4]>, shade: Option<Shade>) -> Result<()> {
        let mut group = self.layers.pop().ok_or("The drawing was lost")?;
        if let Some(sh) = shade {
            // The canvas takes shadows in pixels, whatever the transform.
            let b = group.base;
            let k = (b.a * b.d - b.b * b.c).abs().sqrt();
            let with = self.fresh()?;
            with.ctx.save();
            with.ctx.set_shadow_color(&css(sh.color));
            with.ctx.set_shadow_blur((sh.sigma * k * 2.0) as f64);
            with.ctx.set_shadow_offset_x((sh.offset.0 * b.a + sh.offset.1 * b.c) as f64);
            with.ctx.set_shadow_offset_y((sh.offset.0 * b.b + sh.offset.1 * b.d) as f64);
            with.ctx.draw_image_with_html_canvas_element(&group.el, 0.0, 0.0).map_err(js)?;
            with.ctx.restore();
            self.spare.push(std::mem::replace(&mut group, with));
        }
        self.transform(m);
        let c = self.ctx()?;
        c.save();
        if let Some(b) = clip {
            c.begin_path();
            c.rect(b[0] as f64, b[1] as f64, (b[2] - b[0]) as f64, (b[3] - b[1]) as f64);
            c.clip();
        }
        c.reset_transform().map_err(js)?;
        c.set_global_alpha(alpha as f64);
        let drawn = c.draw_image_with_html_canvas_element(&group.el, 0.0, 0.0).map_err(js);
        c.restore();
        self.spare.push(group);
        drawn
    }

    // ---------- shapes ----------

    /// With `hollow_open`, figures that are not closed have no inside to fill.
    pub fn path(&self, path: &[PathCmd], hollow_open: bool) -> Result<Path> {
        let (area, line) = (Path2d::new().map_err(js)?, Path2d::new().map_err(js)?);
        let (mut open, mut filled) = (false, false);
        for (i, c) in path.iter().enumerate() {
            let both = |f: &dyn Fn(&Path2d)| {
                f(&line);
                if filled {
                    f(&area);
                }
            };
            match *c {
                PathCmd::M(x, y) => {
                    open = true;
                    filled = !hollow_open || super::closes(&path[i + 1..]);
                    line.move_to(x as f64, y as f64);
                    if filled {
                        area.move_to(x as f64, y as f64);
                    }
                }
                PathCmd::L(x, y) if open => both(&|p| p.line_to(x as f64, y as f64)),
                PathCmd::C(a, b, c, d, x, y) if open => both(&|p| p.bezier_curve_to(a as f64, b as f64, c as f64, d as f64, x as f64, y as f64)),
                PathCmd::Z if open => {
                    both(&|p| p.close_path());
                    open = false;
                }
                _ => {}
            }
        }
        Ok(Path { area, line })
    }

    pub fn fill(&mut self, g: &Path, paint: &Paint) -> Result<()> {
        let c = self.ctx()?;
        let add = |to: &web_sys::CanvasGradient, stops: &[(f32, [f32; 4])]| {
            let mut stops = stops.to_vec();
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            stops.iter().for_each(|(at, col)| drop(to.add_color_stop(at.clamp(0.0, 1.0), &css(*col))));
        };
        match paint {
            Paint::Solid(col) => c.set_fill_style_str(&css(*col)),
            Paint::Linear { from, to, stops } => {
                let gr = c.create_linear_gradient(from.0 as f64, from.1 as f64, to.0 as f64, to.1 as f64);
                add(&gr, stops);
                c.set_fill_style_canvas_gradient(&gr);
            }
            Paint::Radial { center, radii, stops } => {
                // A circle, stretched to an ellipse.
                let gr = c.create_radial_gradient(0.0, 0.0, 0.0, 0.0, 0.0, 1.0).map_err(js)?;
                add(&gr, stops);
                c.save();
                c.clip_with_path_2d_and_winding(&g.area, Evenodd);
                let _ = c.translate(center.0 as f64, center.1 as f64);
                let _ = c.scale(radii.0.max(0.01) as f64, radii.1.max(0.01) as f64);
                c.set_fill_style_canvas_gradient(&gr);
                c.fill_rect(-1e4, -1e4, 2e4, 2e4);
                c.restore();
                return Ok(());
            }
        }
        c.fill_with_path_2d_and_winding(&g.area, Evenodd);
        Ok(())
    }
    pub fn fill_rect(&mut self, r: [f32; 4], col: [f32; 4]) -> Result<()> {
        let c = self.ctx()?;
        c.set_fill_style_str(&css(col));
        c.fill_rect(r[0] as f64, r[1] as f64, r[2] as f64, r[3] as f64);
        Ok(())
    }
    pub fn stroke(&mut self, g: &Path, col: [f32; 4], width: f32, dash: Dash) -> Result<()> {
        // A canvas ignores a width of zero and keeps the one before.
        if width <= 0.0 {
            return Ok(());
        }
        let c = self.ctx()?;
        c.set_stroke_style_str(&css(col));
        c.set_line_width(width as f64);
        c.set_line_join("round");
        let d: js_sys::Array = super::dashes(dash).unwrap_or(&[]).iter().map(|v| JsValue::from(v * width)).collect();
        c.set_line_dash(&d).map_err(js)?;
        c.stroke_with_path(&g.line);
        Ok(())
    }
    pub fn inside(&self, g: &Path, p: (f32, f32)) -> bool {
        self.text.ctx.is_point_in_path_with_path_2d_and_f64_and_winding(&g.area, p.0 as f64, p.1 as f64, Evenodd)
    }
    pub fn on_line(&self, g: &Path, p: (f32, f32), width: f32) -> bool {
        self.text.ctx.set_line_width(width as f64);
        self.text.ctx.is_point_in_stroke_with_path_and_x_and_y(&g.line, p.0 as f64, p.1 as f64)
    }

    // ---------- pictures ----------

    pub fn image(&self, img: image::RgbaImage) -> Option<Image> {
        let (w, h) = img.dimensions();
        let l = Layer::new(w, h, false).ok()?;
        let data = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&img), w, h).ok()?;
        l.ctx.put_image_data(&data, 0.0, 0.0).ok()?;
        Some(Image(l.el))
    }
    /// Draws the part `src` of a picture (left, top, right, bottom) into a box of size w x h,
    /// cut to the shape `g`.
    pub fn picture(&mut self, g: &Path, img: &Image, src: [f32; 4], w: f32, h: f32) -> Result<()> {
        let s = src.map(|v| v as f64);
        if s[2] - s[0] <= 0.0 || s[3] - s[1] <= 0.0 {
            return Ok(());
        }
        let c = self.ctx()?;
        c.save();
        c.clip_with_path_2d_and_winding(&g.area, Evenodd);
        let drawn = c.draw_image_with_html_canvas_element_and_sw_and_sh_and_dx_and_dy_and_dw_and_dh(&img.0, s[0], s[1], s[2] - s[0], s[3] - s[1], 0.0, 0.0, w as f64, h as f64);
        c.restore();
        drawn.map_err(js)
    }

    // ---------- text ----------

    pub fn layout(&self, text: &str, runs: &[Span], b: &Block) -> Result<Layout> {
        Ok(self.text.layout(text, runs, b))
    }

    pub fn text(&mut self, l: &Layout, x: f32, y: f32) -> Result<()> {
        let c = self.ctx()?;
        c.save();
        let _ = c.translate(x as f64, y as f64);
        let k = 1.0 / BIG as f64;
        for line in &l.lines {
            for t in l.on(line).filter(|t| !t.blank) {
                let s = &l.styles[t.run];
                c.save();
                let _ = c.translate(t.x as f64, (line.top + line.base + s.shift) as f64);
                let _ = c.scale(k, k);
                c.set_font(&s.font);
                c.set_fill_style_str(&s.color);
                let _ = js_sys::Reflect::set(c, &"direction".into(), &(if t.rtl { "rtl" } else { "ltr" }).into());
                c.set_text_align("left");
                let _ = c.fill_text(&t.text, 0.0, 0.0);
                c.restore();
            }
            for (run, x0, x1) in l.stretches(line) {
                let s = &l.styles[run];
                let base = line.top + line.base + s.shift;
                let thick = s.size * 0.06;
                c.set_fill_style_str(&s.color);
                if s.underline {
                    c.fill_rect(x0 as f64, (base + s.size * 0.1) as f64, (x1 - x0) as f64, thick as f64);
                }
                if s.strike {
                    c.fill_rect(x0 as f64, (base - s.size * 0.28) as f64, (x1 - x0) as f64, thick as f64);
                }
            }
        }
        c.restore();
        Ok(())
    }

    /// Font families this computer has, of those people commonly use. A page can't ask for the
    /// whole list, only try names.
    pub fn faces(&self) -> FaceList {
        let c = &self.text.ctx;
        let width = |font: &str| {
            c.set_font(&format!("72px {font}"));
            c.measure_text("mmMwWLlii10&@gQ").map_or(0.0, |m| m.width())
        };
        let plain = ["monospace", "serif"].map(|g| (g, width(g)));
        let mut out: FaceList = vec![];
        for n in KNOWN {
            if plain.iter().any(|(g, w)| (width(&format!("\"{n}\", {g}")) - w).abs() > 0.01) {
                let light: &[i32] = if n == "Segoe UI" { &[300, 350, 400, 600, 700, 900] } else { &[400, 700] };
                out.push((n.into(), light.iter().copied().collect()));
            }
        }
        out
    }
}

const KNOWN: [&str; 62] = [
    "Aptos", "Arial", "Arial Black", "Arial Narrow", "Avenir", "Avenir Next", "Bahnschrift", "Baskerville", "Book Antiqua", "Bookman Old Style", "Calibri", "Cambria", "Candara",
    "Cantarell", "Carlito", "Century Gothic", "Comic Sans MS", "Consolas", "Constantia", "Corbel", "Courier New", "DejaVu Sans", "DejaVu Serif", "Didot", "Ebrima", "Fira Sans",
    "Franklin Gothic Medium", "Futura", "Gabriola", "Garamond", "Geneva", "Georgia", "Gill Sans", "Gill Sans MT", "Helvetica", "Helvetica Neue", "Hoefler Text", "Impact", "Inter",
    "Lato", "Liberation Mono", "Liberation Sans", "Liberation Serif", "Lucida Console", "Menlo", "Monaco", "Montserrat", "Noto Sans", "Noto Serif", "Open Sans", "Optima", "Palatino",
    "Palatino Linotype", "Roboto", "Rockwell", "Segoe Print", "Segoe Script", "Segoe UI", "Tahoma", "Times New Roman", "Trebuchet MS", "Verdana",
];
/// Fonts to use instead of ones that are often missing outside Windows.
const SIMILAR: [(&str, &str); 12] = [
    ("Calibri", "Carlito"),
    ("Cambria", "Caladea, Georgia, serif"),
    ("Times New Roman", "\"Liberation Serif\", Tinos, Times, serif"),
    ("Georgia", "Gelasio, \"Liberation Serif\", serif"),
    ("Garamond", "\"EB Garamond\", \"Liberation Serif\", serif"),
    ("Palatino Linotype", "Palatino, \"TeX Gyre Pagella\", serif"),
    ("Courier New", "\"Liberation Mono\", Cousine, Courier, monospace"),
    ("Consolas", "Inconsolata, Menlo, \"DejaVu Sans Mono\", monospace"),
    ("Segoe UI", "Selawik, \"Open Sans\", \"Noto Sans\", \"Helvetica Neue\", Roboto"),
    ("Arial", "\"Liberation Sans\", Arimo, Helvetica"),
    ("Century Gothic", "\"URW Gothic\", Futura"),
    ("Verdana", "\"DejaVu Sans\""),
];

fn css(c: [f32; 4]) -> String {
    let [r, g, b] = [c[0], c[1], c[2]].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("rgba({r},{g},{b},{})", c[3].clamp(0.0, 1.0))
}

/// Text is measured and drawn this many times larger, then scaled down. That keeps its lines
/// broken in the same places at every zoom.
const BIG: f32 = 8.0;

struct Style {
    font: String,
    color: String,
    size: f32,
    shift: f32,
    underline: bool,
    strike: bool,
    /// How far a line of this style reaches above and below its baseline.
    up: f32,
    down: f32,
}
/// A piece of text that is drawn in one go: a word, or the spaces between two.
struct Token {
    start: u32,
    len: u32,
    run: usize,
    text: String,
    blank: bool,
    rtl: bool,
    x: f32,
    w: f32,
    /// A line may be broken after it.
    last: bool,
}
struct Line {
    start: u32,
    /// Without the line break that may follow.
    end: u32,
    left: f32,
    top: f32,
    height: f32,
    base: f32,
    w: f32,
    /// Its tokens.
    from: usize,
    to: usize,
    /// Broken because the text did not fit.
    soft: bool,
}
/// A paragraph with its lines broken. Offsets count UTF-16 units.
pub struct Layout {
    tokens: Vec<Token>,
    lines: Vec<Line>,
    styles: Vec<Style>,
    /// For each token, x of every place a caret can be: (offset in the token, distance).
    stops: Vec<Vec<(u32, f32)>>,
}

impl Layout {
    fn on(&self, l: &Line) -> impl Iterator<Item = &Token> {
        self.tokens[l.from..l.to].iter()
    }
    /// Stretches of one style on a line: style, left, right.
    fn stretches(&self, l: &Line) -> Vec<(usize, f32, f32)> {
        let mut out: Vec<(usize, f32, f32)> = vec![];
        for t in self.on(l) {
            match out.last_mut() {
                Some(o) if o.0 == t.run && (o.2 - t.x).abs() < 0.01 => o.2 = t.x + t.w,
                _ => out.push((t.run, t.x, t.x + t.w)),
            }
        }
        out
    }
    pub fn height(&self) -> f32 {
        self.lines.iter().map(|l| l.height).sum()
    }
    pub fn width(&self) -> f32 {
        self.lines.iter().map(|l| l.w).fold(0.0, f32::max)
    }
    /// Where the leftmost line starts.
    pub fn left(&self) -> f32 {
        self.lines.iter().map(|l| l.left).fold(f32::MAX, f32::min)
    }
    /// x of an offset within token `i`.
    fn at(&self, i: usize, off: u32) -> f32 {
        let t = &self.tokens[i];
        let d = self.stops[i].iter().find(|s| s.0 >= off - t.start).map_or(t.w, |s| s.1);
        if t.rtl { t.x + t.w - d } else { t.x + d }
    }
    /// Caret at an offset: x, top, height.
    pub fn caret(&self, off: u32) -> (f32, f32, f32) {
        let l = self.lines.iter().rev().find(|l| l.start <= off).unwrap_or(&self.lines[0]);
        let r = l.from..l.to;
        let x = match r.clone().find(|i| (self.tokens[*i].start..self.tokens[*i].start + self.tokens[*i].len).contains(&off)) {
            Some(i) => self.at(i, off),
            // Behind the last character.
            None => r.max_by_key(|i| self.tokens[*i].start).map_or(l.left, |i| self.at(i, self.tokens[i].start + self.tokens[i].len)),
        };
        (x, l.top, l.height)
    }
    pub fn hit(&self, x: f32, y: f32) -> u32 {
        let l = self.lines.iter().rev().find(|l| l.top <= y).unwrap_or(&self.lines[0]);
        let spots = (l.from..l.to).flat_map(|i| self.stops[i].iter().map(move |s| (i, self.tokens[i].start + s.0)));
        let best = spots.map(|(i, off)| (off, (self.at(i, off) - x).abs())).min_by(|a, b| a.1.total_cmp(&b.1));
        // The end of a line that was broken belongs to the next one.
        let last = self.tokens[l.from..l.to].iter().max_by_key(|t| t.start).filter(|_| l.soft);
        let end = last.map_or(l.end, |t| t.start + self.stops_before_end(t));
        best.map_or(l.start, |b| b.0).clamp(l.start, end.max(l.start))
    }
    fn stops_before_end(&self, t: &Token) -> u32 {
        let i = self.tokens.iter().position(|q| std::ptr::eq(q, t)).unwrap_or(0);
        self.stops[i].iter().rev().map(|s| s.0).find(|o| *o < t.len).unwrap_or(0)
    }
    /// Boxes (x, y, w, h) around a stretch of text.
    pub fn rects(&self, start: u32, len: u32) -> Vec<[f32; 4]> {
        let end = start + len;
        let mut out: Vec<[f32; 4]> = vec![];
        for l in &self.lines {
            for i in l.from..l.to {
                let t = &self.tokens[i];
                let (a, z) = (start.max(t.start), end.min(t.start + t.len));
                if a >= z {
                    continue;
                }
                let (p, q) = (self.at(i, a), self.at(i, z));
                let (x, w) = (p.min(q), (p - q).abs());
                match out.last_mut() {
                    Some(o) if o[1] == l.top && (o[0] + o[2] - x).abs() < 0.01 => o[2] += w,
                    _ => out.push([x, l.top, w, l.height]),
                }
            }
        }
        out
    }
}

/// Measures text, remembering what it has seen.
struct Texts {
    ctx: Ctx,
    _el: HtmlCanvasElement,
    widths: RefCell<HashMap<String, HashMap<String, f32>>>,
    /// Ascent and descent of a font, as parts of its size.
    heights: RefCell<HashMap<String, (f32, f32)>>,
}
impl Texts {
    fn new() -> Result<Self> {
        let l = Layer::new(1, 1, true)?;
        Ok(Self { ctx: l.ctx, _el: l.el, widths: Default::default(), heights: Default::default() })
    }

    fn width(&self, font: &str, text: &str) -> f32 {
        let mut all = self.widths.borrow_mut();
        if let Some(w) = all.get(font).and_then(|m| m.get(text)) {
            return *w;
        }
        self.ctx.set_font(font);
        let w = self.ctx.measure_text(text).map_or(0.0, |m| m.width() as f32) / BIG;
        if all.len() > 200 {
            all.clear();
        }
        let m = all.entry(font.into()).or_default();
        if m.len() > 20_000 {
            m.clear();
        }
        m.insert(text.into(), w);
        w
    }

    fn style(&self, s: &Span, line: f32) -> Style {
        let like = SIMILAR.iter().find(|n| n.0 == s.family).map_or(String::new(), |n| format!("{}, ", n.1));
        let name: String = s.family.chars().filter(|c| !"\"\\\n\r".contains(*c)).collect();
        let family = format!("\"{name}\", {like}sans-serif");
        let slant = if s.italic { "italic " } else { "" };
        let size = s.size();
        let font = format!("{slant}{} {}px {family}", s.weight, size * BIG);
        let key = format!("{slant}{} {family}", s.weight);
        let (up, down) = *self.heights.borrow_mut().entry(key).or_insert_with(|| {
            self.ctx.set_font(&format!("{slant}{} 100px {family}", s.weight));
            let m = self.ctx.measure_text("x").ok();
            m.map(|m| (m.font_bounding_box_ascent() as f32, m.font_bounding_box_descent() as f32)).filter(|m| m.0 + m.1 > 1.0).unwrap_or((80.0, 20.0))
        });
        // The line height is shared out as the font does it.
        let high = size * line * super::LINE_HEIGHT;
        let share = up / (up + down);
        Style { font, color: css(s.color), size, shift: super::shift(s.script, s.full), underline: s.underline, strike: s.strike, up: high * share, down: high * (1.0 - share) }
    }

    fn layout(&self, text: &str, runs: &[Span], b: &Block) -> Layout {
        // Both kinds of break are one unit long, so offsets stay the same.
        let text = text.replace('\u{2028}', "\n");
        let styles: Vec<Style> = runs.iter().map(|s| self.style(s, b.line)).collect();
        // Where each run ends, in units.
        let ends: Vec<u32> = runs.iter().scan(0, |at, r| { *at += r.len; Some(*at) }).collect();
        let run_at = |off: u32| ends.iter().position(|e| off < *e).unwrap_or(runs.len().max(1) - 1);
        let width = if b.wrap { b.width.max(1.0) } else { 1e5 };

        let mut out = Layout { tokens: vec![], lines: vec![], styles, stops: vec![] };
        let mut start = 0;
        let mut top = 0.0;
        for part in text.split('\n') {
            let tokens = self.tokens(part, start, &out.styles, &run_at);
            let end = start + super::units(part);
            self.lines(&mut out, tokens, (start, end), run_at(start), width, b, &mut top);
            start = end + 1;
        }
        out.stops = out.tokens.iter().map(|t| self.stops(t, &out.styles[t.run].font)).collect();
        out
    }

    fn stops(&self, t: &Token, font: &str) -> Vec<(u32, f32)> {
        let mut out = vec![(0, 0.0)];
        let count = t.text.graphemes(true).count();
        let (mut units, mut bytes) = (0, 0);
        for (i, g) in t.text.graphemes(true).enumerate() {
            units += super::units(g);
            bytes += g.len();
            // Justified spaces are wider than the text itself.
            let d = if i + 1 == count { t.w } else if t.blank { t.w * (i + 1) as f32 / count as f32 } else { self.width(font, &t.text[..bytes]) };
            out.push((units, d));
        }
        out
    }

    /// Cuts one line of the text into words and spaces.
    fn tokens(&self, text: &str, start: u32, styles: &[Style], run_at: &dyn Fn(u32) -> usize) -> Vec<Token> {
        let breaks: Vec<usize> = unicode_linebreak::linebreaks(text).map(|b| b.0).collect();
        let right = |c: char| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF);
        let levels = text.chars().any(right).then(|| unicode_bidi::BidiInfo::new(text, Some(unicode_bidi::Level::ltr())).levels);
        let mut out: Vec<Token> = vec![];
        let mut off = start;
        let mut next = breaks.iter().peekable();
        for (at, g) in text.grapheme_indices(true) {
            let (run, rtl, tab) = (run_at(off), levels.as_ref().is_some_and(|l| l[at].is_rtl()), g == "\t");
            let blank = g.chars().all(|c| c == ' ' || c == '\t' || c == '\u{3000}');
            let len = super::units(g);
            match out.last_mut() {
                Some(t) if !t.last && t.run == run && t.rtl == rtl && t.blank == blank && !tab && t.text != "\t" => {
                    t.text.push_str(g);
                    t.len += len;
                }
                _ => out.push(Token { start: off, len, run, text: g.into(), blank, rtl, x: 0.0, w: 0.0, last: false }),
            }
            off += len;
            while next.next_if(|b| **b <= at + g.len()).is_some_and(|b| *b == at + g.len()) {
                out.last_mut().unwrap().last = true;
            }
        }
        out.iter_mut().filter(|t| t.text != "\t").for_each(|t| t.w = self.width(&styles[t.run].font, &t.text));
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn lines(&self, out: &mut Layout, tokens: Vec<Token>, (start, end): (u32, u32), run: usize, width: f32, b: &Block, top: &mut f32) {
        let mut rows: Vec<Vec<Token>> = vec![vec![]];
        let mut x = 0.0;
        let mut it = tokens.into_iter().peekable();
        while it.peek().is_some() {
            // Everything up to the next place where a line may end.
            let mut word: Vec<Token> = vec![];
            while let Some(t) = it.next() {
                let last = t.last;
                word.push(t);
                if last {
                    break;
                }
            }
            let ink: f32 = word.iter().rev().skip_while(|t| t.blank).map(|t| t.w).sum();
            if x > 0.0 && ink > 0.0 && x + ink > width + 0.01 {
                rows.push(vec![]);
                x = 0.0;
            }
            for mut t in word {
                if t.text == "\t" {
                    t.w = ((x / b.tab).floor() + 1.0) * b.tab - x;
                }
                // A word wider than the box is broken anywhere.
                while !t.blank && x + t.w > width + 0.01 && ink > width {
                    let font = &out.styles[t.run].font;
                    let mut cut = 0;
                    for (i, g) in t.text.grapheme_indices(true) {
                        if x + self.width(font, &t.text[..i + g.len()]) > width + 0.01 && (i > 0 || x > 0.0) {
                            break;
                        }
                        cut = i + g.len();
                    }
                    if cut >= t.text.len() {
                        break;
                    }
                    let rest = t.text.split_off(cut);
                    let len = super::units(&t.text);
                    let after = Token { start: t.start + len, len: t.len - len, w: self.width(font, &rest), text: rest, last: t.last, ..t };
                    if cut > 0 {
                        let w = self.width(font, &t.text);
                        rows.last_mut().unwrap().push(Token { len, w, text: t.text, last: true, ..after_copy(&after, t.start) });
                    }
                    rows.push(vec![]);
                    x = 0.0;
                    t = after;
                }
                x += t.w;
                rows.last_mut().unwrap().push(t);
            }
        }
        let n = rows.len();
        for (i, mut row) in rows.into_iter().enumerate() {
            let soft = i + 1 < n;
            let from = row.first().map_or(start, |t| t.start);
            let to = if soft { row.last().map_or(end, |t| t.start + t.len) } else { end };
            let trailing = row.iter().rev().take_while(|t| t.blank).count();
            let inner = row.len() - trailing;
            let mut w: f32 = row[..inner].iter().map(|t| t.w).sum();
            if b.align == Align::Justify && soft {
                let gaps = row[..inner].iter().filter(|t| t.blank).count();
                if gaps > 0 {
                    let more = ((width - w) / gaps as f32).max(0.0);
                    row[..inner].iter_mut().filter(|t| t.blank).for_each(|t| t.w += more);
                    w = width;
                }
            }
            let left = match b.align {
                Align::Center => (width - w) / 2.0,
                Align::Right => width - w,
                _ => 0.0,
            };
            // Stretches written from right to left are turned around as a whole.
            let mut order: Vec<usize> = vec![];
            let mut k = 0;
            while k < row.len() {
                let z = (k..row.len()).find(|j| row[*j].rtl != row[k].rtl).unwrap_or(row.len());
                if row[k].rtl { order.extend((k..z).rev()) } else { order.extend(k..z) }
                k = z;
            }
            let mut x = left;
            for j in order {
                row[j].x = x;
                x += row[j].w;
            }
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            let used = |f: &dyn Fn(&Style) -> f32| row.iter().map(|t| f(&out.styles[t.run])).reduce(f32::max).unwrap_or_else(|| f(&out.styles[run]));
            let (up, down) = (used(&|s| s.up), used(&|s| s.down));
            let first = out.tokens.len();
            out.tokens.extend(row);
            out.lines.push(Line { start: from, end: to, left, top: *top, height: up + down, base: up, w, from: first, to: out.tokens.len(), soft });
            *top += up + down;
        }
    }
}
/// A token like `t` that starts elsewhere, for its text to be filled in.
fn after_copy(t: &Token, start: u32) -> Token {
    Token { start, len: 0, run: t.run, text: String::new(), blank: t.blank, rtl: t.rtl, x: 0.0, w: 0.0, last: false }
}

/// Pages can't write vector files, so slides are always exported as pictures.
pub fn pdf(_: &mut super::Renderer, _: &crate::model::Document, _: &[usize], _: &std::path::Path) -> Result<()> {
    Err("Not available in a browser".into())
}
