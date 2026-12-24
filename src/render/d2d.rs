//! Drawing with Direct2D and DirectWrite, for Windows.
use super::{Block, FaceList, Mat, Paint, Shade, Span};
use crate::model::{Align, Dash, Document, PathCmd};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::path::Path as File;
use windows::Win32::Foundation::{E_NOINTERFACE, HMODULE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D11on12::*;
use windows::Win32::Graphics::Direct3D12::{D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::Storage::Xps::Printing::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
use windows::core::{BOOL, HSTRING, Interface, w};
use windows_numerics::{Matrix3x2, Vector2};

pub type Error = windows::core::Error;
type Result<T> = std::result::Result<T, Error>;

pub type Path = ID2D1Geometry;

#[derive(Clone)]
pub struct Image(ID2D1Bitmap1);
impl Image {
    pub fn size(&self) -> (f32, f32) {
        let s = unsafe { self.0.GetSize() };
        (s.width, s.height)
    }
}

/// A paragraph with its lines broken. Offsets count UTF-16 units.
pub struct Layout {
    l: IDWriteTextLayout,
    /// Offset, length, colour, raised or lowered, and full size of every run.
    spans: Vec<(u32, u32, [f32; 4], i8, f32)>,
}

impl Layout {
    fn metrics(&self) -> DWRITE_TEXT_METRICS {
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.l.GetMetrics(&mut m).ok() };
        m
    }
    pub fn height(&self) -> f32 {
        self.metrics().height
    }
    pub fn width(&self) -> f32 {
        self.metrics().width
    }
    /// Where the leftmost line starts.
    pub fn left(&self) -> f32 {
        self.metrics().left
    }
    /// Caret at an offset: x, top, height.
    pub fn caret(&self, off: u32) -> (f32, f32, f32) {
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        unsafe { self.l.HitTestTextPosition(off, false, &mut x, &mut y, &mut m).ok() };
        (x, y, m.height)
    }
    pub fn hit(&self, x: f32, y: f32) -> u32 {
        let (mut trail, mut inside, mut m) = (BOOL(0), BOOL(0), DWRITE_HIT_TEST_METRICS::default());
        unsafe { self.l.HitTestPoint(x, y, &mut trail, &mut inside, &mut m).ok() };
        m.textPosition + if trail.as_bool() { m.length } else { 0 }
    }
    /// Boxes (x, y, w, h) around a stretch of text.
    pub fn rects(&self, start: u32, len: u32) -> Vec<[f32; 4]> {
        if len == 0 {
            return vec![];
        }
        let mut buf = vec![DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut n = 0;
        unsafe {
            if self.l.HitTestTextRange(start, len, 0.0, 0.0, Some(&mut buf), &mut n).is_err() {
                buf.resize(n as usize, Default::default());
                if self.l.HitTestTextRange(start, len, 0.0, 0.0, Some(&mut buf), &mut n).is_err() {
                    return vec![];
                }
            }
        }
        buf.truncate(n as usize);
        buf.iter().map(|m| [m.left, m.top, m.width, m.height]).collect()
    }
}

fn mat(m: &Mat) -> Matrix3x2 {
    Matrix3x2 { M11: m.a, M12: m.b, M21: m.c, M22: m.d, M31: m.x, M32: m.y }
}
fn v2(p: (f32, f32)) -> Vector2 {
    Vector2 { X: p.0, Y: p.1 }
}
fn rectf(r: [f32; 4]) -> D2D_RECT_F {
    D2D_RECT_F { left: r[0], top: r[1], right: r[0] + r[2], bottom: r[1] + r[3] }
}
fn colorf(c: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c[0], g: c[1], b: c[2], a: c[3] }
}
fn range(start: u32, length: u32) -> DWRITE_TEXT_RANGE {
    DWRITE_TEXT_RANGE { startPosition: start, length }
}

/// Direct2D needs Direct3D 11; this one passes its work on to the window's Direct3D 12.
struct Link {
    on12: ID3D11On12Device,
    ctx: ID3D11DeviceContext,
}
/// A texture of the window that can be drawn into.
pub struct Target {
    bitmap: ManuallyDrop<ID2D1Bitmap1>,
    resource: ManuallyDrop<ID3D11Resource>,
    ctx: ID3D11DeviceContext,
}
impl Drop for Target {
    fn drop(&mut self) {
        // Direct3D 11 only lets go of what it holds when it is flushed.
        unsafe {
            ManuallyDrop::drop(&mut self.bitmap);
            ManuallyDrop::drop(&mut self.resource);
            self.ctx.Flush();
        }
    }
}

pub struct Gfx {
    link: Option<Link>,
    factory: ID2D1Factory1,
    device: ID2D1Device,
    ctx: ID2D1DeviceContext,
    dw: IDWriteFactory,
    target: Option<(u32, u32, ID2D1Bitmap1, ID2D1Bitmap1)>,
    /// Groups being recorded: what was drawn to before, and the recording.
    groups: Vec<(ID2D1Image, ID2D1CommandList)>,
    heights: RefCell<HashMap<String, f32>>,
}

impl Gfx {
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
            Self::on(&d3d.unwrap(), None)
        }
    }
    /// Shares the device of a window, which has to use DirectX 12.
    pub fn linked(state: &RenderState) -> Result<Self> {
        unsafe {
            let hal = state.device.as_hal::<wgpu::hal::api::Dx12>().ok_or_else(|| Error::new(E_NOINTERFACE, "not DirectX 12"))?;
            let queue = Some(hal.raw_queue().cast()?);
            let (mut d3d, mut ctx) = (None, None);
            D3D11On12CreateDevice(hal.raw_device(), D3D11_CREATE_DEVICE_BGRA_SUPPORT.0, None, Some(&[queue]), 0, Some(&mut d3d), Some(&mut ctx), None)?;
            let d3d: ID3D11Device = d3d.unwrap();
            Self::on(&d3d, Some(Link { on12: d3d.cast()?, ctx: ctx.unwrap() }))
        }
    }
    fn on(d3d: &ID3D11Device, link: Option<Link>) -> Result<Self> {
        unsafe {
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = factory.CreateDevice(&dxgi)?;
            let ctx = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            ctx.SetDpi(96.0, 96.0);
            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self { link, factory, device, ctx, dw, target: None, groups: vec![], heights: RefCell::default() })
        }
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

    pub fn begin(&mut self, w: u32, h: u32) -> Result<()> {
        if self.target.as_ref().is_none_or(|t| t.0 != w || t.1 != h) {
            self.target = None;
            let t = self.bitmap(w, h, D2D1_BITMAP_OPTIONS_TARGET, None)?;
            let s = self.bitmap(w, h, D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, None)?;
            self.target = Some((w, h, t, s));
        }
        let bitmap = self.target.as_ref().unwrap().2.clone();
        self.start(&bitmap);
        Ok(())
    }
    fn start(&self, bitmap: &ID2D1Bitmap1) {
        unsafe {
            self.ctx.SetTarget(bitmap);
            self.ctx.BeginDraw();
            self.ctx.SetTransform(&mat(&Mat::ID));
            self.ctx.Clear(Some(&colorf([0.0; 4])));
            self.ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
    }

    /// Wraps a texture of the window, which is left in the state for being read.
    pub fn target(&self, texture: &wgpu::Texture, _: (u32, u32)) -> Result<Target> {
        let link = self.link.as_ref().unwrap();
        let state = D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE;
        let flags = D3D11_RESOURCE_FLAGS { BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_R8G8B8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        unsafe {
            let hal = texture.as_hal::<wgpu::hal::api::Dx12>().ok_or_else(|| Error::new(E_NOINTERFACE, "not DirectX 12"))?;
            let mut resource: Option<ID3D11Resource> = None;
            link.on12.CreateWrappedResource(hal.raw_resource(), &flags, state, state, &mut resource)?;
            let resource = resource.unwrap();
            let bitmap = self.ctx.CreateBitmapFromDxgiSurface(&resource.cast::<IDXGISurface>()?, Some(&props))?;
            Ok(Target { bitmap: ManuallyDrop::new(bitmap), resource: ManuallyDrop::new(resource), ctx: link.ctx.clone() })
        }
    }
    pub fn begin_on(&mut self, t: &mut Target) -> Result<()> {
        unsafe { self.link.as_ref().unwrap().on12.AcquireWrappedResources(&[Some((*t.resource).clone())]) };
        self.start(&t.bitmap);
        Ok(())
    }
    /// Hands the drawing to the graphics chip, ahead of the window's own.
    pub fn finish_on(&mut self, t: &mut Target) -> Result<()> {
        let link = self.link.as_ref().unwrap();
        self.groups.clear();
        unsafe {
            let ended = self.ctx.EndDraw(None, None);
            self.ctx.SetTarget(None);
            link.on12.ReleaseWrappedResources(&[Some((*t.resource).clone())]);
            link.ctx.Flush();
            ended
        }
    }
    /// Ends drawing and returns the premultiplied RGBA pixels.
    pub fn finish(&mut self) -> Result<Vec<u8>> {
        let (w, h, target, staging) = self.target.clone().unwrap();
        self.groups.clear();
        unsafe {
            let ended = self.ctx.EndDraw(None, None);
            self.ctx.SetTarget(None);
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

    pub fn transform(&mut self, m: &Mat) {
        unsafe { self.ctx.SetTransform(&mat(m)) };
    }

    /// Everything until `end_group` is recorded, to be placed as a whole.
    pub fn begin_group(&mut self, _: &Mat) -> Result<()> {
        unsafe {
            let old = self.ctx.GetTarget()?;
            let list = self.ctx.CreateCommandList()?;
            self.ctx.SetTarget(&list);
            self.groups.push((old, list));
        }
        Ok(())
    }
    /// Draws the group under the transform `m`. `clip` is a box (left, top, right, bottom).
    pub fn end_group(&mut self, m: &Mat, alpha: f32, clip: Option<[f32; 4]>, shade: Option<Shade>) -> Result<()> {
        let Some((old, list)) = self.groups.pop() else { return Ok(()) };
        unsafe {
            self.ctx.SetTarget(&old);
            list.Close()?;
            self.transform(m);
            let layered = alpha < 1.0 || clip.is_some();
            if layered {
                let b = clip.unwrap_or([-1e6, -1e6, 1e6, 1e6]);
                self.push_layer(D2D_RECT_F { left: b[0], top: b[1], right: b[2], bottom: b[3] }, None, alpha);
            }
            if let Some(sh) = shade {
                let fx = self.ctx.CreateEffect(&CLSID_D2D1Shadow)?;
                fx.SetInput(0, &list, true);
                let bytes = |v: &[f32]| v.iter().flat_map(|f| f.to_ne_bytes()).collect::<Vec<u8>>();
                fx.SetValue(D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_UNKNOWN, &bytes(&[sh.sigma]))?;
                fx.SetValue(D2D1_SHADOW_PROP_COLOR.0 as u32, D2D1_PROPERTY_TYPE_UNKNOWN, &bytes(&sh.color))?;
                let out = fx.GetOutput()?;
                self.ctx.DrawImage(&out, Some(&v2(sh.offset)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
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
            maskTransform: mat(&Mat::ID),
            opacity: alpha,
            opacityBrush: ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        };
        unsafe {
            self.ctx.PushLayer(&p, None);
            ManuallyDrop::drop(&mut p.geometricMask);
        }
    }

    // ---------- shapes ----------

    /// With `hollow_open`, figures that are not closed have no inside to fill.
    pub fn path(&self, path: &[PathCmd], hollow_open: bool) -> Result<Path> {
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
                        let hollow = hollow_open && !super::closes(&path[i + 1..]);
                        sink.BeginFigure(v2((x, y)), if hollow { D2D1_FIGURE_BEGIN_HOLLOW } else { D2D1_FIGURE_BEGIN_FILLED });
                        open = true;
                    }
                    PathCmd::L(x, y) if open => sink.AddLine(v2((x, y))),
                    PathCmd::C(a, b, c, d, x, y) if open => {
                        sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v2((a, b)), point2: v2((c, d)), point3: v2((x, y)) })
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

    fn solid(&self, c: [f32; 4]) -> Result<ID2D1Brush> {
        unsafe { self.ctx.CreateSolidColorBrush(&colorf(c), None)?.cast() }
    }
    fn stops(&self, stops: &[(f32, [f32; 4])]) -> Result<ID2D1GradientStopCollection> {
        let s: Vec<_> = stops.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: colorf(*c) }).collect();
        unsafe { self.ctx.cast::<ID2D1RenderTarget>()?.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }
    }

    pub fn fill(&mut self, g: &Path, paint: &Paint) -> Result<()> {
        let brush: ID2D1Brush = match paint {
            Paint::Solid(c) => self.solid(*c)?,
            Paint::Linear { from, to, stops } => unsafe {
                let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v2(*from), endPoint: v2(*to) };
                self.ctx.CreateLinearGradientBrush(&p, None, &self.stops(stops)?)?.cast()?
            },
            Paint::Radial { center, radii, stops } => unsafe {
                let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: v2(*center), gradientOriginOffset: v2((0.0, 0.0)), radiusX: radii.0, radiusY: radii.1 };
                self.ctx.CreateRadialGradientBrush(&p, None, &self.stops(stops)?)?.cast()?
            },
        };
        unsafe { self.ctx.FillGeometry(g, &brush, None) };
        Ok(())
    }
    pub fn fill_rect(&mut self, r: [f32; 4], c: [f32; 4]) -> Result<()> {
        let b = self.solid(c)?;
        unsafe { self.ctx.FillRectangle(&rectf(r), &b) };
        Ok(())
    }
    pub fn stroke(&mut self, g: &Path, c: [f32; 4], width: f32, dash: Dash) -> Result<()> {
        let pattern = super::dashes(dash);
        let p = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_FLAT,
            endCap: D2D1_CAP_STYLE_FLAT,
            dashCap: D2D1_CAP_STYLE_FLAT,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: if pattern.is_some() { D2D1_DASH_STYLE_CUSTOM } else { D2D1_DASH_STYLE_SOLID },
            dashOffset: 0.0,
        };
        let brush = self.solid(c)?;
        unsafe {
            let style = self.factory.cast::<ID2D1Factory>()?.CreateStrokeStyle(&p, pattern)?;
            self.ctx.DrawGeometry(g, &brush, width, &style);
        }
        Ok(())
    }
    pub fn inside(&self, g: &Path, p: (f32, f32)) -> bool {
        unsafe { g.FillContainsPoint(v2(p), None, 0.25).is_ok_and(|b| b.as_bool()) }
    }
    pub fn on_line(&self, g: &Path, p: (f32, f32), width: f32) -> bool {
        unsafe { g.StrokeContainsPoint(v2(p), width, None, None, 0.25).is_ok_and(|b| b.as_bool()) }
    }

    // ---------- pictures ----------

    pub fn image(&self, img: image::RgbaImage) -> Option<Image> {
        let (w, h) = img.dimensions();
        let mut px = img.into_raw();
        for p in px.chunks_exact_mut(4) {
            let a = p[3] as u32;
            let f = |v: u8| ((v as u32 * a + 127) / 255) as u8;
            (p[0], p[1], p[2]) = (f(p[2]), f(p[1]), f(p[0]));
        }
        self.bitmap(w, h, D2D1_BITMAP_OPTIONS_NONE, Some((&px, w * 4))).ok().map(Image)
    }
    /// Draws the part `src` of a picture (left, top, right, bottom) into a box of size w x h,
    /// cut to the shape `g`.
    pub fn picture(&mut self, g: &Path, img: &Image, src: [f32; 4], w: f32, h: f32) -> Result<()> {
        let src = D2D_RECT_F { left: src[0], top: src[1], right: src[2], bottom: src[3] };
        let to = rectf([0.0, 0.0, w, h]);
        self.push_layer(to, Some(g.clone()), 1.0);
        unsafe {
            self.ctx.DrawBitmap(&img.0, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&src), None);
            self.ctx.PopLayer();
        }
        Ok(())
    }

    // ---------- text ----------

    /// Line height of a font relative to its size, before any adjustment.
    fn natural_height(&self, family: &str) -> f32 {
        if let Some(h) = self.heights.borrow().get(family) {
            return *h;
        }
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            let make = || self.dw.CreateTextFormat(&HSTRING::from(family), None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 100.0, w!("en-us"));
            if let Ok(l) = make().and_then(|f| self.dw.CreateTextLayout(&[65], &f, 1e4, 1e4)) {
                l.GetMetrics(&mut m).ok();
            }
        }
        let h = if m.height > 10.0 { m.height / 100.0 } else { super::LINE_HEIGHT };
        self.heights.borrow_mut().insert(family.into(), h);
        h
    }

    pub fn layout(&self, text: &str, runs: &[Span], b: &Block) -> Result<Layout> {
        let first = &runs[0];
        let units: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            let fmt = self.dw.CreateTextFormat(
                &HSTRING::from(first.family),
                None,
                DWRITE_FONT_WEIGHT(first.weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                first.size(),
                w!("en-us"),
            )?;
            fmt.SetIncrementalTabStop(b.tab)?;
            let l = self.dw.CreateTextLayout(&units, &fmt, b.width.max(1.0), 1e6)?;
            let mut at = 0;
            let mut spans = vec![];
            for (i, s) in runs.iter().enumerate() {
                // The last run also styles the end of the paragraph, which matters when it is empty.
                let r = range(at, if i + 1 == runs.len() { u32::MAX - at } else { s.len });
                l.SetFontFamilyName(&HSTRING::from(s.family), r)?;
                l.SetFontSize(s.size(), r)?;
                l.SetFontWeight(DWRITE_FONT_WEIGHT(s.weight), r)?;
                if s.italic {
                    l.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, r)?;
                }
                if s.underline {
                    l.SetUnderline(true, r)?;
                }
                if s.strike {
                    l.SetStrikethrough(true, r)?;
                }
                spans.push((at, s.len, s.color, s.script, s.full));
                at += s.len;
            }
            l.SetTextAlignment(match b.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
                Align::Justify => DWRITE_TEXT_ALIGNMENT_JUSTIFIED,
            })?;
            let spacing = b.line * super::LINE_HEIGHT / self.natural_height(first.family);
            l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_PROPORTIONAL, spacing, spacing)?;
            if !b.wrap {
                l.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            }
            Ok(Layout { l, spans })
        }
    }

    pub fn text(&mut self, l: &Layout, x: f32, y: f32) -> Result<()> {
        let clear = self.solid([0.0; 4])?;
        let first = self.solid(l.spans[0].2)?;
        let brushes = l.spans.iter().map(|s| self.solid(s.2)).collect::<Result<Vec<_>>>()?;
        // DirectWrite cannot shift a run's baseline, so raised and lowered runs are drawn in
        // passes of their own, with everything else made invisible.
        for script in [0i8, 1, -1] {
            if !l.spans.iter().any(|s| s.3 == script && s.1 > 0) {
                continue;
            }
            let mut size = 0.0f32;
            for (s, b) in l.spans.iter().zip(&brushes) {
                let on = s.3 == script;
                unsafe { l.l.SetDrawingEffect(if on { b } else { &clear }, range(s.0, s.1))? };
                if on {
                    size = size.max(s.4);
                }
            }
            let to = v2((x, y + super::shift(script, size)));
            unsafe { self.ctx.DrawTextLayout(to, &l.l, &first, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) };
        }
        Ok(())
    }

    /// Installed font families with the weights each has.
    pub fn faces(&self) -> FaceList {
        let mut out = vec![];
        unsafe {
            let mut col: Option<IDWriteFontCollection> = None;
            if self.dw.GetSystemFontCollection(&mut col, false).is_err() {
                return out;
            }
            let Some(col) = col else { return out };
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
                out.push((name, (0..family.GetFontCount()).filter_map(|i| Some(family.GetFont(i).ok()?.GetWeight().0)).collect()));
            }
        }
        out
    }
}

/// Prints slides as vectors through Windows' own PDF printer.
pub fn pdf(r: &mut super::Renderer, doc: &Document, pages: &[usize], path: &File) -> std::result::Result<(), String> {
    // Printing needs a device of its own.
    let mut own = if r.g.link.is_some() { Some(super::Renderer::new().map_err(|e| e.to_string())?) } else { None };
    print(own.as_mut().unwrap_or(r), doc, pages, path).map_err(|e| e.to_string())?;
    wait_for_pdf(path)
}

fn print(r: &mut super::Renderer, doc: &Document, pages: &[usize], path: &File) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mode = STGM_CREATE.0 | STGM_WRITE.0 | STGM_SHARE_DENY_WRITE.0;
        let stream = SHCreateStreamOnFileEx(&HSTRING::from(path), mode, 0x80, true, None)?;
        let factory: IPrintDocumentPackageTargetFactory = CoCreateInstance(&PrintDocumentPackageTargetFactory, None, CLSCTX_INPROC_SERVER)?;
        let target = factory.CreateDocumentPackageTargetForPrintJob(w!("Microsoft Print to PDF"), w!("HexaSlides"), &stream, None)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let props = D2D1_PRINT_CONTROL_PROPERTIES { fontSubset: D2D1_PRINT_FONT_SUBSET_MODE_DEFAULT, rasterDPI: 200.0, colorSpace: D2D1_COLOR_SPACE_SRGB };
        let control = r.g.device.CreatePrintControl(&wic, &target, Some(&props))?;
        // Print pages are measured in 1/96 inch, slides in points.
        let k = 96.0 / 72.0;
        let size = D2D_SIZE_F { width: doc.width * k, height: doc.height * k };
        for i in pages {
            let list = r.g.ctx.CreateCommandList()?;
            r.g.ctx.SetTarget(&list);
            r.g.ctx.BeginDraw();
            r.g.ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let drawn = r.draw_slide(doc, *i, super::View { scale: k, x: 0.0, y: 0.0 }, &super::Opts::default());
            r.g.groups.clear();
            let ended = r.g.ctx.EndDraw(None, None);
            r.g.ctx.SetTarget(None);
            drawn?;
            ended?;
            list.Close()?;
            control.AddPage(&list, size, None, None, None)?;
        }
        control.Close()
    }
}

/// The printer finishes in the background; wait until the file is complete.
fn wait_for_pdf(path: &File) -> std::result::Result<(), String> {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut last = (0, Instant::now());
    loop {
        if let Ok(b) = std::fs::read(path) {
            let tail = &b[b.len().saturating_sub(32)..];
            if b.starts_with(b"%PDF") && tail.windows(5).any(|w| w == b"%%EOF") {
                return Ok(());
            }
            if b.len() != last.0 {
                last = (b.len(), Instant::now());
            }
        }
        if last.1.elapsed() > Duration::from_secs(15) || start.elapsed() > Duration::from_secs(180) {
            return Err("The PDF printer did not answer.".into());
        }
        std::thread::sleep(Duration::from_millis(40));
    }
}
