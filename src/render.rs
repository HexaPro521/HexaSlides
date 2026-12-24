//! Draws slides with Direct2D and DirectWrite. The canvas, thumbnails, slide show, picture
//! export and PDF export all go through `Renderer::draw_slide`.
use crate::geom;
use crate::layouts;
use crate::model::*;
use crate::textedit::Pos;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::{BOOL, HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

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
    pub rot: f32,
    /// Visible part of the element, as fractions: left, top, right, bottom.
    pub clip: Option<[f32; 4]>,
}
impl Default for ElMod {
    fn default() -> Self {
        Self { alpha: 1.0, dx: 0.0, dy: 0.0, scale: 1.0, rot: 0.0, clip: None }
    }
}

#[derive(Default)]
pub struct Opts<'a> {
    /// Show hints in empty placeholders (editor only).
    pub prompts: bool,
    pub mods: Option<&'a HashMap<Id, ElMod>>,
    /// Text being edited: drawn literally, without its hint.
    pub editing: Option<(Id, Option<(usize, usize)>)>,
}

fn mat(m11: f32, m12: f32, m21: f32, m22: f32, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 { M11: m11, M12: m12, M21: m21, M22: m22, M31: dx, M32: dy }
}
fn mul(a: &Matrix3x2, b: &Matrix3x2) -> Matrix3x2 {
    mat(
        a.M11 * b.M11 + a.M12 * b.M21,
        a.M11 * b.M12 + a.M12 * b.M22,
        a.M21 * b.M11 + a.M22 * b.M21,
        a.M21 * b.M12 + a.M22 * b.M22,
        a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    )
}
const IDENTITY: Matrix3x2 = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 };
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}
fn rectf(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + h }
}
fn colorf(c: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }
}
fn range(start: u32, length: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition: start, length }
}

/// Left margin and hanging indent of a paragraph whose text has this size.
pub fn indent(p: &Para, size: f32) -> (f32, f32) {
    let hang = if p.list == List::None { 0.0 } else { (size * 0.95).clamp(11.0, 42.0) };
    (p.level as f32 * 24.0 + hang, hang)
}

pub struct LaidPara {
    layout: IDWriteTextLayout,
    marker: Option<IDWriteTextLayout>,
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
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe { q.layout.HitTestTextPosition(off, false, &mut x, &mut y, &mut m).ok() };
        (q.x + x, q.y + y, m.height)
    }
    pub fn hit(&self, x: f32, y: f32) -> Pos {
        let i = self.paras.iter().rposition(|p| y >= p.y).unwrap_or(0);
        let q = &self.paras[i];
        let (mut trail, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        let y = (y - q.y).clamp(0.5, (q.h - 0.5).max(0.5));
        unsafe { q.layout.HitTestPoint(x - q.x, y, &mut trail, &mut inside, &mut m).ok() };
        let off = m.textPosition + if trail.as_bool() { m.length } else { 0 };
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
            for m in hit_range(&q.layout, s, e - s) {
                out.push([q.x + m.left, q.y + m.top, m.width, m.height]);
            }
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

fn hit_range(l: &IDWriteTextLayout, start: u32, len: u32) -> Vec<DWRITE_HIT_TEST_METRICS> {
    if len == 0 {
        return vec![];
    }
    let mut buf = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
    let mut n = 0;
    unsafe {
        if l.HitTestTextRange(start, len, 0.0, 0.0, Some(&mut buf), &mut n).is_err() {
            buf.resize(n as usize, Default::default());
            if l.HitTestTextRange(start, len, 0.0, 0.0, Some(&mut buf), &mut n).is_err() {
                return vec![];
            }
        }
    }
    buf.truncate(n as usize);
    buf
}

/// PowerPoint spaces lines at 1.2 times the font size, whatever the font asks for.
const LINE_HEIGHT: f32 = 1.2;
/// Families such as "Segoe UI Semibold" are weights of "Segoe UI" to DirectWrite.
const WEIGHTS: [(&str, i32); 6] = [(" Semilight", 350), (" Light", 300), (" Medium", 500), (" Semibold", 600), (" SemiBold", 600), (" Black", 900)];

pub struct Renderer {
    factory: ID2D1Factory1,
    pub(crate) device: ID2D1Device,
    ctx: ID2D1DeviceContext,
    dw: IDWriteFactory,
    target: Option<(u32, u32, ID2D1Bitmap1, ID2D1Bitmap1)>,
    images: HashMap<String, Option<ID2D1Bitmap1>>,
    world: Matrix3x2,
    /// Names offered to the user, weights included.
    fonts: Vec<String>,
    families: HashSet<String>,
    heights: RefCell<HashMap<String, f32>>,
}

impl Renderer {
    pub fn new() -> Result<Self> {
        unsafe {
            let mut d3d: Option<ID3D11Device> = None;
            for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
                let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
                let r = D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None);
                if r.is_ok() {
                    break;
                }
                if kind == D3D_DRIVER_TYPE_WARP {
                    r?;
                }
            }
            let dxgi: IDXGIDevice = d3d.unwrap().cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&dxgi)?;
            let ctx = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ctx.SetDpi(96.0, 96.0);
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let (families, fonts) = font_names(&dw);
            Ok(Self { factory, device, ctx, dw, target: None, images: HashMap::new(), world: IDENTITY, fonts, families, heights: RefCell::default() })
        }
    }
    pub fn fonts(&self) -> &[String] {
        &self.fonts
    }
    /// Splits a font name into the family and weight DirectWrite knows it by.
    fn family<'a>(&self, name: &'a str) -> (&'a str, i32) {
        let split = WEIGHTS.iter().find_map(|(s, w)| Some((name.strip_suffix(s)?, *w)));
        split.filter(|(f, _)| self.families.contains(*f)).unwrap_or((name, 400))
    }

    // ---------- targets ----------

    fn bitmap(&self, w: u32, h: u32, options: D2D1_BITMAP_OPTIONS, data: Option<(&[u8], u32)>) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            colorContext: ManuallyDrop::new(None),
        };
        let (ptr, pitch) = data.map_or((None, 0), |d| (Some(d.0.as_ptr() as *const _), d.1));
        unsafe { self.ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, ptr, pitch, &props) }
    }

    /// Renders a slide to premultiplied RGBA pixels.
    pub fn render(&mut self, doc: &Document, index: usize, w: u32, h: u32, view: View, opts: &Opts) -> Result<Vec<u8>> {
        let (w, h) = (w.clamp(1, 16384), h.clamp(1, 16384));
        if self.target.as_ref().is_none_or(|t| t.0 != w || t.1 != h) {
            self.target = None;
            let t = self.bitmap(w, h, D2D1_BITMAP_OPTIONS_TARGET, None)?;
            let s = self.bitmap(w, h, D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, None)?;
            self.target = Some((w, h, t, s));
        }
        let (_, _, target, staging) = self.target.clone().unwrap();
        unsafe {
            self.ctx.SetTarget(&target);
            self.ctx.BeginDraw();
            self.ctx.SetTransform(&IDENTITY);
            self.ctx.Clear(Some(&colorf([0.0; 4])));
            let drawn = self.draw_slide(doc, index, view, opts);
            let ended = self.ctx.EndDraw(None, None);
            self.ctx.SetTarget(None);
            drawn?;
            ended?;
            staging.CopyFromBitmap(None, &target, None)?;
            let map = staging.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut out = vec![0u8; (w * h * 4) as usize];
            for y in 0..h as usize {
                let src = std::slice::from_raw_parts(map.bits.add(y * map.pitch as usize), w as usize * 4);
                let dst = &mut out[y * w as usize * 4..][..w as usize * 4];
                for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
                }
            }
            staging.Unmap()?;
            Ok(out)
        }
    }
    /// The whole slide at a given pixel width.
    pub fn render_slide(&mut self, doc: &Document, index: usize, width: u32, opts: &Opts) -> Result<(u32, u32, Vec<u8>)> {
        let scale = width as f32 / doc.width;
        let h = (doc.height * scale).round().max(1.0) as u32;
        Ok((width, h, self.render(doc, index, width, h, View { scale, x: 0.0, y: 0.0 }, opts)?))
    }
    /// Records a slide as vector commands, for printing.
    pub fn record(&mut self, doc: &Document, index: usize, scale: f32) -> Result<ID2D1CommandList> {
        unsafe {
            let list = self.ctx.CreateCommandList()?;
            self.ctx.SetTarget(&list);
            self.ctx.BeginDraw();
            let drawn = self.draw_slide(doc, index, View { scale, x: 0.0, y: 0.0 }, &Opts::default());
            let ended = self.ctx.EndDraw(None, None);
            self.ctx.SetTarget(None);
            drawn?;
            ended?;
            list.Close()?;
            Ok(list)
        }
    }

    // ---------- slide ----------

    fn draw_slide(&mut self, doc: &Document, index: usize, view: View, opts: &Opts) -> Result<()> {
        let base = mat(view.scale, 0.0, 0.0, view.scale, view.x, view.y);
        unsafe { self.ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        let Some(slide) = doc.slides.get(index) else { return Ok(()) };
        self.world = base;
        self.local(&IDENTITY);
        let bg = slide.background.clone().unwrap_or(Fill::Solid(Color::theme(BG)));
        let page = geom::path(&Geom::Rect, None, doc.width, doc.height);
        let page = self.geometry(&page, false)?;
        self.fill(doc, &page, &Fill::Solid(Color::theme(BG)), doc.width, doc.height)?;
        self.fill(doc, &page, &bg, doc.width, doc.height)?;
        for e in &slide.elements {
            let m = opts.mods.and_then(|m| m.get(&e.id)).copied().unwrap_or_default();
            if m.alpha > 0.0 {
                self.draw_element(doc, index, e, &base, m, opts)?;
            }
        }
        self.world = base;
        self.local(&IDENTITY);
        self.draw_footer(doc, index, slide)
    }

    fn draw_footer(&mut self, doc: &Document, index: usize, slide: &Slide) -> Result<()> {
        for (text, x, y, w, h, align, size) in footer_items(doc, index, slide) {
            self.label(doc, &text, [x, y, w, h], size, Color::theme(TX2), align, false)?;
        }
        Ok(())
    }

    fn local(&self, m: &Matrix3x2) {
        unsafe { self.ctx.SetTransform(&mul(m, &self.world)) };
    }

    fn draw_element(&mut self, doc: &Document, index: usize, e: &Element, base: &Matrix3x2, m: ElMod, opts: &Opts) -> Result<()> {
        let (hw, hh) = (e.w / 2.0, e.h / 2.0);
        let (s, c) = (e.rot + m.rot).to_radians().sin_cos();
        let k = m.scale.max(0.001);
        let (cx, cy) = (e.x + hw + m.dx, e.y + hh + m.dy);
        // Centre the box on the origin, rotate and scale it, then move it into place.
        let place = mul(&mat(1.0, 0.0, 0.0, 1.0, -hw, -hh), &mat(c * k, s * k, -s * k, c * k, cx, cy));
        let world = mul(&place, base);
        let alpha = (e.opacity * m.alpha).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Ok(());
        }
        if e.shadow.is_none() && alpha >= 1.0 && m.clip.is_none() {
            self.world = world;
            return self.draw_content(doc, index, e, opts);
        }
        // Shadows, transparency and clipping apply to the element as a whole, so record it first.
        unsafe {
            let old = self.ctx.GetTarget()?;
            let list = self.ctx.CreateCommandList()?;
            self.ctx.SetTarget(&list);
            self.world = IDENTITY;
            let drawn = self.draw_content(doc, index, e, opts);
            self.ctx.SetTarget(&old);
            list.Close()?;
            drawn?;
            self.world = world;
            self.local(&IDENTITY);
            let layered = alpha < 1.0 || m.clip.is_some();
            if layered {
                let huge = D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 };
                let b = m.clip.map_or(huge, |c| D2D_RECT_F { left: c[0] * e.w, top: c[1] * e.h, right: c[2] * e.w, bottom: c[3] * e.h });
                self.push_layer(b, None, alpha);
            }
            if let Some(sh) = &e.shadow {
                let fx = self.ctx.CreateEffect(&CLSID_D2D1Shadow)?;
                fx.SetInput(0, &list, true);
                let dev = (sh.blur * 0.5).max(0.0);
                let bytes = |v: &[f32]| v.iter().flat_map(|f| f.to_ne_bytes()).collect::<Vec<u8>>();
                fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_UNKNOWN, &bytes(&[dev]))?;
                fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_UNKNOWN, &bytes(&sh.color.resolve(&doc.theme)))?;
                let (dx, dy) = rotate(rotate((sh.dist, 0.0), sh.angle), -(e.rot + m.rot));
                let out = fx.GetOutput()?;
                self.ctx.DrawImage(&out, Some(&v2(dx, dy)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            }
            self.ctx.DrawImage(&list, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            if layered {
                self.ctx.PopLayer();
            }
        }
        Ok(())
    }

    fn push_layer(&self, bounds: D2D_RECT_F, mask: Option<ID2D1Geometry>, alpha: f32) {
        let mut p = D2D1_LAYER_PARAMETERS1 {
            contentBounds: bounds,
            geometricMask: ManuallyDrop::new(mask),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: IDENTITY,
            opacity: alpha,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe {
            self.ctx.PushLayer(&p, None);
            ManuallyDrop::drop(&mut p.geometricMask);
        }
    }

    fn draw_content(&mut self, doc: &Document, index: usize, e: &Element, opts: &Opts) -> Result<()> {
        let sx = if e.flip_h { -1.0 } else { 1.0 };
        let sy = if e.flip_v { -1.0 } else { 1.0 };
        let flip = mat(sx, 0.0, 0.0, sy, if e.flip_h { e.w } else { 0.0 }, if e.flip_v { e.h } else { 0.0 });
        self.local(&flip);
        match &e.kind {
            Kind::Shape(s) => {
                let path = geom::path(&s.geom, s.adj, e.w, e.h);
                let hollow = matches!(s.geom, Geom::Cylinder | Geom::Arc | Geom::Line);
                let g = self.geometry(&path, hollow)?;
                self.fill(doc, &g, &s.fill, e.w, e.h)?;
                self.outline(doc, &g, &path, &s.stroke)?;
                self.local(&IDENTITY);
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
                    self.draw_text(doc, &text, &l)?;
                }
            }
            Kind::Picture(p) => {
                let path = geom::path(&p.geom, p.adj, e.w, e.h);
                let g = self.geometry(&path, false)?;
                self.picture(doc, &g, &p.media, p.crop, e.w, e.h)?;
                self.outline(doc, &g, &path, &p.stroke)?;
                self.local(&IDENTITY);
            }
            Kind::Table(t) => {
                self.local(&IDENTITY);
                self.draw_table(doc, index, e, t, opts)?;
            }
            Kind::Chart(c) => {
                self.local(&IDENTITY);
                self.draw_chart(doc, c, e.w, e.h)?;
            }
        }
        Ok(())
    }

    // ---------- primitives ----------

    fn geometry(&self, path: &[PathCmd], hollow_open: bool) -> Result<ID2D1Geometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
            let mut open = false;
            for (i, c) in path.iter().enumerate() {
                match *c {
                    PathCmd::M(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        let rest = &path[i + 1..];
                        let n = rest.iter().position(|c| matches!(c, PathCmd::M(..))).unwrap_or(rest.len());
                        let closed = rest[..n].contains(&PathCmd::Z);
                        let hollow = hollow_open && !closed;
                        sink.BeginFigure(v2(x, y), if hollow { D2D1_FIGURE_BEGIN_HOLLOW } else { D2D1_FIGURE_BEGIN_FILLED });
                        open = true;
                    }
                    PathCmd::L(x, y) if open => sink.AddLine(v2(x, y)),
                    PathCmd::C(a, b, c, d, x, y) if open => {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2(a, b), point2: v2(c, d), point3: v2(x, y) })
                    }
                    PathCmd::Z if open => {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    _ => {}
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            sink.Close()?;
            g.cast()
        }
    }

    fn solid(&self, doc: &Document, c: Color) -> Result<ID2D1Brush> {
        unsafe { self.ctx.CreateSolidColorBrush(&colorf(c.resolve(&doc.theme)), None)?.cast() }
    }

    fn fill(&mut self, doc: &Document, g: &ID2D1Geometry, f: &Fill, w: f32, h: f32) -> Result<()> {
        let brush: ID2D1Brush = match f {
            Fill::None => return Ok(()),
            Fill::Solid(c) => self.solid(doc, *c)?,
            Fill::Picture(m) => {
                let crop = self.cover_crop(doc, m, w, h);
                return self.picture(doc, g, m, crop, w, h);
            }
            Fill::Gradient { stops, angle, radial } => unsafe {
                let s: Vec<_> = stops
                    .iter()
                    .map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: colorf(c.resolve(&doc.theme)) })
                    .collect();
                let s = self.ctx.cast::<ID2D1RenderTarget>()?.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
                if *radial {
                    let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: v2(w / 2.0, h / 2.0),
                        gradientOriginOffset: v2(0.0, 0.0),
                        radiusX: w * 0.7072,
                        radiusY: h * 0.7072,
                    };
                    self.ctx.CreateRadialGradientBrush(&p, None, &s)?.cast()?
                } else {
                    let (sn, cs) = angle.to_radians().sin_cos();
                    let half = (cs.abs() * w + sn.abs() * h) / 2.0;
                    let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: v2(w / 2.0 - cs * half, h / 2.0 - sn * half),
                        endPoint: v2(w / 2.0 + cs * half, h / 2.0 + sn * half),
                    };
                    self.ctx.CreateLinearGradientBrush(&p, None, &s)?.cast()?
                }
            },
        };
        unsafe { self.ctx.FillGeometry(g, &brush, None) };
        Ok(())
    }

    fn stroke_style(&self, dash: Dash) -> Result<ID2D1StrokeStyle> {
        let pattern: Option<&[f32]> = match dash {
            Dash::Solid => None,
            Dash::Dash => Some(&[4.0, 3.0]),
            Dash::Dot => Some(&[1.0, 2.0]),
            Dash::DashDot => Some(&[4.0, 3.0, 1.0, 3.0]),
            Dash::LongDash => Some(&[8.0, 3.0]),
        };
        let p = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_FLAT,
            endCap: D2D1_CAP_STYLE_FLAT,
            dashCap: D2D1_CAP_STYLE_FLAT,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: if pattern.is_some() { D2D1_DASH_STYLE_CUSTOM } else { D2D1_DASH_STYLE_SOLID },
            dashOffset: 0.0,
        };
        unsafe { self.factory.cast::<ID2D1Factory>()?.CreateStrokeStyle(&p, pattern) }
    }

    fn outline(&self, doc: &Document, g: &ID2D1Geometry, path: &[PathCmd], s: &Stroke) -> Result<()> {
        let Some(color) = s.color.filter(|_| s.width > 0.0) else { return Ok(()) };
        let brush = self.solid(doc, color)?;
        let style = self.stroke_style(s.dash)?;
        let ends = (s.start != Head::None || s.end != Head::None).then(|| path_ends(path)).flatten();
        let Some([(p0, t0), (p1, t1)]) = ends else {
            unsafe { self.ctx.DrawGeometry(g, &brush, s.width, &style) };
            return Ok(());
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
            self.head(&brush, head, p, t, size, s.width)?;
        }
        let g = self.geometry(&path, true)?;
        unsafe { self.ctx.DrawGeometry(&g, &brush, s.width, &style) };
        Ok(())
    }

    fn head(&self, brush: &ID2D1Brush, head: Head, p: (f32, f32), t: (f32, f32), size: f32, width: f32) -> Result<()> {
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
        let g = self.geometry(&path, true)?;
        unsafe {
            if head == Head::Open {
                self.ctx.DrawGeometry(&g, brush, width, None);
            } else {
                self.ctx.FillGeometry(&g, brush, None);
            }
        }
        Ok(())
    }

    // ---------- pictures ----------

    fn image(&mut self, doc: &Document, key: &str) -> Option<ID2D1Bitmap1> {
        if let Some(b) = self.images.get(key) {
            return b.clone();
        }
        let bmp = doc.media.get(key).and_then(|bytes| decode(bytes)).and_then(|img| {
            let (w, h) = img.dimensions();
            let mut px = img.into_raw();
            for p in px.chunks_exact_mut(4) {
                let a = p[3] as u32;
                let f = |v: u8| ((v as u32 * a + 127) / 255) as u8;
                (p[0], p[1], p[2]) = (f(p[2]), f(p[1]), f(p[0]));
            }
            self.bitmap(w, h, D2D1_BITMAP_OPTIONS_NONE, Some((&px, w * 4))).ok()
        });
        self.images.insert(key.into(), bmp.clone());
        bmp
    }
    /// Crop that fills a box without distorting the picture.
    fn cover_crop(&mut self, doc: &Document, key: &str, w: f32, h: f32) -> [f32; 4] {
        let Some(b) = self.image(doc, key) else { return [0.0; 4] };
        let s = unsafe { b.GetSize() };
        cover(s.width, s.height, w, h)
    }

    fn picture(&mut self, doc: &Document, g: &ID2D1Geometry, key: &str, crop: [f32; 4], w: f32, h: f32) -> Result<()> {
        let Some(bmp) = self.image(doc, key) else {
            let gray = self.solid(doc, Color::rgb(128, 128, 128).alpha(0.25))?;
            unsafe { self.ctx.FillGeometry(g, &gray, None) };
            return self.label(doc, "Picture can't be shown", [0.0, 0.0, w, h], 12.0, Color::theme(TX), Align::Center, false);
        };
        unsafe {
            let s = bmp.GetSize();
            let src = D2D_RECT_F {
                left: crop[0] * s.width,
                top: crop[1] * s.height,
                right: (1.0 - crop[2]) * s.width,
                bottom: (1.0 - crop[3]) * s.height,
            };
            self.push_layer(rectf(0.0, 0.0, w, h), Some(g.clone()), 1.0);
            self.ctx.DrawBitmap(&bmp, Some(&rectf(0.0, 0.0, w, h)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&src), None);
            self.ctx.PopLayer();
        }
        Ok(())
    }

    // ---------- text ----------

    fn para_layout(&self, doc: &Document, text: &str, runs: &[(u32, &TextStyle)], width: f32, k: f32) -> Result<IDWriteTextLayout> {
        let first = runs[0].1;
        let size = |s: &TextStyle| (s.size * k * if s.script != 0 { 0.65 } else { 1.0 }).max(0.5);
        let units: Vec<u16> = text.encode_utf16().collect();
        let (family, weight) = self.family(first.font.resolve(&doc.theme));
        unsafe {
            let fmt = self.dw.CreateTextFormat(
                &HSTRING::from(family),
                None,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size(first),
                w!("en-us"),
            )?;
            fmt.SetIncrementalTabStop(72.0 * k)?;
            let l = self.dw.CreateTextLayout(&units, &fmt, width.max(1.0), 1e6)?;
            let mut at = 0;
            for (i, (len, s)) in runs.iter().enumerate() {
                // The last run also styles the end of the paragraph, which matters when it is empty.
                let r = range(at, if i + 1 == runs.len() { u32::MAX - at } else { *len });
                let (family, weight) = self.family(s.font.resolve(&doc.theme));
                l.SetFontFamilyName(&HSTRING::from(family), r)?;
                l.SetFontSize(size(s), r)?;
                l.SetFontWeight(DWRITE_FONT_WEIGHT(if s.bold { weight.max(700) } else { weight }), r)?;
                if s.italic {
                    l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r)?;
                }
                if s.underline {
                    l.SetUnderline(true, r)?;
                }
                if s.strike {
                    l.SetStrikethrough(true, r)?;
                }
                at += len;
            }
            Ok(l)
        }
    }

    /// Line height of a font relative to its size, before any adjustment.
    fn natural_height(&self, name: &str) -> f32 {
        if let Some(h) = self.heights.borrow().get(name) {
            return *h;
        }
        let (family, _) = self.family(name);
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let make = || self.dw.CreateTextFormat(&HSTRING::from(family), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 100.0, w!("en-us"));
            if let Ok(l) = make().and_then(|f| self.dw.CreateTextLayout(&[65], &f, 1e4, 1e4)) {
                l.GetMetrics(&mut m).ok();
            }
        }
        let h = if m.height > 10.0 { m.height / 100.0 } else { LINE_HEIGHT };
        self.heights.borrow_mut().insert(name.into(), h);
        h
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
            let runs: Vec<_> = p.runs.iter().map(|r| (r.text.encode_utf16().count() as u32, &r.style)).collect();
            let size = runs[0].1.size * k;
            let (margin, hang) = indent(p, size);
            let spacing = p.line * LINE_HEIGHT / self.natural_height(runs[0].1.font.resolve(&doc.theme));
            let x = r[0] + t.inset[0] + margin;
            let width = r[2] - t.inset[2] - x;
            let l = self.para_layout(doc, &text, &runs, width, k)?;
            unsafe {
                l.SetTextAlignment(match p.align {
                    Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                    Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                    Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    Align::Justify => DWRITE_TEXT_ALIGNMENT_JUSTIFIED,
                })?;
                l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_PROPORTIONAL, spacing, spacing)?;
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe { l.GetMetrics(&mut m)? };
            let mark = match &p.list {
                List::None => None,
                List::Bullet(b) => Some(b.clone()),
                List::Number => Some(format!("{}.", number_of(&t.paras, i))),
            };
            let marker = match mark.filter(|_| !text.is_empty()) {
                Some(b) => {
                    let mut s = runs[0].1.clone();
                    (s.underline, s.strike, s.script) = (false, false, 0);
                    let ml = self.para_layout(doc, &b, &[(b.encode_utf16().count() as u32, &s)], 400.0, k)?;
                    unsafe {
                        ml.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                        ml.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_PROPORTIONAL, spacing, spacing)?;
                    }
                    Some(ml)
                }
                None => None,
            };
            // Centred and right-aligned text takes its bullet along.
            let marker_x = x - hang + if matches!(p.align, Align::Center | Align::Right) { m.left } else { 0.0 };
            if i > 0 {
                y += p.before * k;
            }
            let mut offs = vec![0];
            let mut o = 0;
            for c in text.chars() {
                o += c.len_utf16() as u32;
                offs.push(o);
            }
            out.push(LaidPara { layout: l, marker, x, y, h: m.height, marker_x, offs });
            y += m.height + if i + 1 < t.paras.len() { p.after * k } else { 0.0 };
        }
        Ok((out, y))
    }

    fn draw_text(&self, doc: &Document, t: &TextBody, laid: &LaidText) -> Result<()> {
        let clear: ID2D1Brush = self.solid(doc, Color::rgb(0, 0, 0).alpha(0.0))?;
        for (p, l) in t.paras.iter().zip(&laid.paras) {
            let first = self.solid(doc, p.runs[0].style.color)?;
            if let Some(m) = &l.marker {
                unsafe { self.ctx.DrawTextLayout(v2(l.marker_x, l.y), m, &first, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
            }
            let mut at = 0;
            let mut spans = vec![];
            for r in &p.runs {
                let n = r.text.encode_utf16().count() as u32;
                if let Some(c) = r.style.highlight {
                    let b = self.solid(doc, c)?;
                    for m in hit_range(&l.layout, at, n) {
                        unsafe { self.ctx.FillRectangle(&rectf(l.x + m.left, l.y + m.top, m.width, m.height), &b) };
                    }
                }
                spans.push((range(at, n), self.solid(doc, r.style.color)?, &r.style));
                at += n;
            }
            // DirectWrite cannot shift a run's baseline, so raised and lowered runs are drawn in
            // passes of their own, with everything else made invisible.
            for script in [0i8, 1, -1] {
                if !p.runs.iter().any(|r| r.style.script == script && !r.text.is_empty()) {
                    continue;
                }
                let mut size = 0.0f32;
                for (r, b, s) in &spans {
                    let on = s.script == script;
                    unsafe { l.layout.SetDrawingEffect(if on { b } else { &clear }, *r)? };
                    if on {
                        size = size.max(s.size * laid.scale);
                    }
                }
                let dy = match script {
                    1 => -size * 0.33,
                    -1 => size * 0.12,
                    _ => 0.0,
                };
                unsafe { self.ctx.DrawTextLayout(v2(l.x, l.y + dy), &l.layout, &first, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
            }
        }
        Ok(())
    }

    /// One line of plain text, centred vertically in a box (x, y, w, h).
    #[allow(clippy::too_many_arguments)]
    fn label(&self, doc: &Document, text: &str, r: [f32; 4], size: f32, color: Color, align: Align, bold: bool) -> Result<()> {
        let mut t = TextBody::new(text, TextStyle { size, color, bold, ..Default::default() }, align, Anchor::Middle);
        t.inset = [0.0; 4];
        t.paras.truncate(1);
        let l = self.lay_text(doc, &t, [r[0], r[1], r[0] + r[2], r[1] + r[3]])?;
        self.draw_text(doc, &t, &l)
    }
    /// Width and height of one line of plain text in the body font.
    fn measure(&self, doc: &Document, text: &str, size: f32) -> (f32, f32) {
        let s = TextStyle { size, ..Default::default() };
        let n = text.encode_utf16().count() as u32;
        let mut m = DWRITE_TEXT_METRICS::default();
        if let Ok(l) = self.para_layout(doc, text, &[(n, &s)], 1e5, 1.0) {
            unsafe { l.GetMetrics(&mut m).ok() };
        }
        (m.width, m.height)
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
            let g = self.geometry(&geom::path(&Geom::Rect, None, b[2], b[3]), false)?;
            self.fill(doc, &g, &fill, b[2], b[3])?;
            if let Some(color) = t.border.color.filter(|_| t.border.width > 0.0) {
                let (brush, style) = (self.solid(doc, color)?, self.stroke_style(t.border.dash)?);
                unsafe { self.ctx.DrawGeometry(&g, &brush, t.border.width, &style) };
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
        self.local(&IDENTITY);
        Ok(())
    }

    // ---------- charts ----------

    fn draw_path(&mut self, doc: &Document, path: &[PathCmd], color: Color, width: Option<f32>) -> Result<()> {
        let g = self.geometry(path, width.is_some())?;
        let b = self.solid(doc, color)?;
        unsafe {
            match width {
                Some(w) => self.ctx.DrawGeometry(&g, &b, w, &self.stroke_style(Dash::Solid)?),
                None => self.ctx.FillGeometry(&g, &b, None),
            }
        }
        Ok(())
    }
    fn draw_box(&mut self, doc: &Document, r: [f32; 4], color: Color) -> Result<()> {
        let b = self.solid(doc, color)?;
        unsafe { self.ctx.FillRectangle(&rectf(r[0], r[1], r[2], r[3]), &b) };
        Ok(())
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
                let iw = self.measure(doc, &n, fs).0 + fs * 2.2;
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
        let widest = |r: &Self, it: Vec<String>| it.iter().map(|s| r.measure(doc, s, fs).0).fold(0.0f32, f32::max);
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
        let q = v2(if e.flip_h { e.w - x } else { x }, if e.flip_v { e.h - y } else { y });
        let hollow = matches!(s.geom, Geom::Arc | Geom::Line);
        let Ok(g) = self.geometry(&geom::path(&s.geom, s.adj, e.w, e.h), hollow) else { return inside };
        let width = s.stroke.width.max(1.0) + tol * 2.0;
        unsafe {
            (s.fill != Fill::None && g.FillContainsPoint(q, None, 0.25).is_ok_and(|b| b.as_bool()))
                || g.StrokeContainsPoint(q, width, None, None, 0.25).is_ok_and(|b| b.as_bool())
        }
    }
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
fn font_names(dw: &IDWriteFactory) -> (HashSet<String>, Vec<String>) {
    let (mut families, mut names) = (HashSet::new(), vec![]);
    unsafe {
        let mut col: Option<IDWriteFontCollection> = None;
        if dw.GetSystemFontCollection(&mut col, false).is_err() {
            return (families, names);
        }
        let Some(col) = col else { return (families, names) };
        for i in 0..col.GetFontFamilyCount() {
            let Ok(family) = col.GetFontFamily(i) else { continue };
            let Ok(s) = family.GetFamilyNames() else { continue };
            let (mut idx, mut found) = (0, BOOL(0));
            let _ = s.FindLocaleName(w!("en-us"), &mut idx, &mut found);
            let idx = if found.as_bool() { idx } else { 0 };
            let Ok(n) = s.GetStringLength(idx) else { continue };
            let mut buf = vec![0u16; n as usize + 1];
            if s.GetString(idx, &mut buf).is_err() {
                continue;
            }
            let name = String::from_utf16_lossy(&buf[..n as usize]);
            let has: HashSet<i32> = (0..family.GetFontCount()).filter_map(|i| Some(family.GetFont(i).ok()?.GetWeight().0)).collect();
            if has.contains(&400) {
                let extra = WEIGHTS.iter().filter(|w| w.0 != " SemiBold" && has.contains(&w.1));
                names.extend(extra.map(|w| format!("{name}{}", w.0)));
            }
            families.insert(name.clone());
            names.push(name);
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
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
}
