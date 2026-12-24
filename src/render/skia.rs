//! Drawing with Skia, for Linux and macOS.
use super::{Block, FaceList, Mat, Paint, Shade, Span};
use crate::model::{Align, Dash, Document, PathCmd};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use skia_safe::textlayout::{
    FontCollection, Paragraph, ParagraphBuilder, ParagraphStyle, RectHeightStyle, RectWidthStyle, TextAlign, TextDecoration, TextDirection, TextHeightBehavior, TextStyle,
};
use skia_safe::{
    self as sk, AlphaType, Canvas, Color4f, ColorType, Data, FontMgr, FontStyle, ImageInfo, M44, Matrix, PaintJoin, PaintStyle, PathBuilder, PathEffect, PathFillType, PictureRecorder, Rect,
    SamplingOptions, TileMode, canvas::SrcRectConstraint, font_style, gradient, image_filters, path_utils,
};
use skia_safe::gpu;
use std::path::Path as File;

pub type Error = String;
type Result<T> = std::result::Result<T, Error>;

/// Figures that are open but should not be filled are only part of `line`.
#[derive(Clone)]
pub struct Path {
    area: sk::Path,
    line: sk::Path,
}

#[derive(Clone)]
pub struct Image(sk::Image);
impl Image {
    pub fn size(&self) -> (f32, f32) {
        (self.0.width() as f32, self.0.height() as f32)
    }
}

/// Fonts to use instead of ones that are often missing outside Windows. The first few have
/// letters of exactly the same width, so that lines break in the same places.
const SIMILAR: [(&str, &[&str]); 14] = [
    ("Calibri", &["Carlito"]),
    ("Cambria", &["Caladea"]),
    ("Arial", &["Liberation Sans", "Arimo", "Helvetica"]),
    ("Helvetica", &["Liberation Sans", "Arimo", "Arial"]),
    ("Times New Roman", &["Liberation Serif", "Tinos", "Times"]),
    ("Courier New", &["Liberation Mono", "Cousine", "Courier"]),
    ("Georgia", &["Gelasio", "Liberation Serif", "Times"]),
    ("Segoe UI", &["Selawik", "Open Sans", "Noto Sans", "Helvetica Neue"]),
    ("Consolas", &["Inconsolata", "DejaVu Sans Mono", "Menlo"]),
    ("Garamond", &["EB Garamond", "Liberation Serif", "Times"]),
    ("Palatino Linotype", &["Palatino", "TeX Gyre Pagella", "Liberation Serif"]),
    ("Century Gothic", &["URW Gothic", "Futura", "Open Sans"]),
    ("Trebuchet MS", &["Fira Sans", "Open Sans"]),
    ("Verdana", &["DejaVu Sans"]),
];
const ANY: [&str; 7] = ["Noto Sans", "Open Sans", "DejaVu Sans", "Liberation Sans", "Helvetica Neue", "Arial", "Segoe UI"];

/// A paragraph with its lines broken. Offsets count UTF-16 units.
pub struct Layout {
    p: Paragraph,
    lines: Vec<Line>,
}
#[derive(Clone, Copy, Debug)]
struct Line {
    start: u32,
    /// Without the line break that may follow.
    end: u32,
    left: f32,
    top: f32,
    height: f32,
}
const BREAK: u16 = b'\n' as u16;

impl Layout {
    fn new(p: Paragraph, units: &[u16], empty: f32) -> Self {
        let mut top = 0.0;
        let mut lines: Vec<Line> = p
            .get_line_metrics()
            .iter()
            .map(|m| {
                let height = (m.ascent + m.descent) as f32;
                let l = Line { start: m.start_index as u32, end: m.end_including_newline.max(m.end_index) as u32, left: m.left as f32, top, height };
                top += height;
                l
            })
            .collect();
        for l in &mut lines {
            l.end = l.end.min(units.len() as u32);
            if l.end > l.start && units[l.end as usize - 1] == BREAK {
                l.end -= 1;
            }
            // Skia does not align lines without text.
            if l.start >= l.end {
                l.left = empty;
            }
        }
        if lines.is_empty() {
            lines.push(Line { start: 0, end: 0, left: empty, top: 0.0, height: p.height() });
        }
        Self { p, lines }
    }
    pub fn height(&self) -> f32 {
        self.p.height()
    }
    pub fn width(&self) -> f32 {
        self.p.longest_line()
    }
    /// Where the leftmost line starts.
    pub fn left(&self) -> f32 {
        self.lines.iter().map(|l| l.left).fold(f32::MAX, f32::min)
    }
    fn boxes(&self, a: u32, z: u32) -> Vec<sk::textlayout::TextBox> {
        self.p.get_rects_for_range(a as usize..z as usize, RectHeightStyle::Max, RectWidthStyle::Tight)
    }
    /// Caret at an offset: x, top, height.
    pub fn caret(&self, off: u32) -> (f32, f32, f32) {
        let l = self.lines.iter().rev().find(|l| l.start <= off).unwrap_or(&self.lines[0]);
        let at = |x: f32| (x, l.top, l.height);
        // In front of the character that follows. Some characters, such as emoji, are several
        // units long and have no box until all of them are included.
        if off < l.end {
            for n in 1..=(l.end - off).min(16) {
                if let Some(b) = self.boxes(off, off + n).first() {
                    return at(if b.direct == TextDirection::RTL { b.rect.right } else { b.rect.left });
                }
            }
        }
        // Or behind the one before.
        for n in 1..=(off.min(l.end) - l.start).min(16) {
            if let Some(b) = self.boxes(off - n, off).last() {
                return at(if b.direct == TextDirection::RTL { b.rect.left } else { b.rect.right });
            }
        }
        at(l.left)
    }
    pub fn hit(&self, x: f32, y: f32) -> u32 {
        let l = self.lines.iter().rev().find(|l| l.top <= y).unwrap_or(&self.lines[0]);
        let p = self.p.get_glyph_position_at_coordinate((x, l.top + l.height / 2.0)).position.max(0) as u32;
        p.clamp(l.start, l.end)
    }
    /// Boxes (x, y, w, h) around a stretch of text.
    pub fn rects(&self, start: u32, len: u32) -> Vec<[f32; 4]> {
        let (start, end) = (start, start + len);
        let mut out = vec![];
        for l in &self.lines {
            let (a, z) = (start.max(l.start), end.min(l.end));
            if a < z {
                out.extend(self.boxes(a, z).iter().map(|b| [b.rect.left, l.top, b.rect.width(), l.height]));
            }
        }
        out
    }
}

fn mat(m: &Mat) -> Matrix {
    Matrix::new_all(m.a, m.c, m.x, m.b, m.d, m.y, 0.0, 0.0, 1.0)
}
fn color(c: [f32; 4]) -> Color4f {
    Color4f::new(c[0], c[1], c[2], c[3])
}
fn solid(c: [f32; 4]) -> sk::Paint {
    let mut p = sk::Paint::new(color(c), None);
    p.set_anti_alias(true);
    p
}
fn pen(c: [f32; 4], width: f32, dash: Dash) -> sk::Paint {
    let mut p = solid(c);
    p.set_style(PaintStyle::Stroke).set_stroke_width(width).set_stroke_join(PaintJoin::Round);
    if let Some(d) = super::dashes(dash) {
        let d: Vec<f32> = d.iter().map(|v| v * width).collect();
        p.set_path_effect(PathEffect::dash(&d, 0.0));
    }
    p
}
const HUGE: Rect = Rect { left: -1e5, top: -1e5, right: 1e5, bottom: 1e5 };

/// Skia working with the graphics device of the window.
struct Link {
    // Goes before the device it uses.
    ctx: gpu::DirectContext,
    _state: RenderState,
}
/// A texture of the window that can be drawn into.
pub struct Target {
    surface: sk::Surface,
    ctx: gpu::DirectContext,
}

#[cfg(target_os = "macos")]
mod share {
    //! Skia on the window's Metal device.
    use super::*;
    use eframe::wgpu::hal::api::Metal;
    use skia_safe::gpu::mtl;

    fn raw<T: ?Sized>(r: &T) -> mtl::Handle {
        r as *const T as *const std::ffi::c_void as _
    }
    pub fn context(state: &RenderState) -> Option<gpu::DirectContext> {
        unsafe {
            let (device, queue) = (state.device.as_hal::<Metal>()?, state.queue.as_hal::<Metal>()?);
            let backend = mtl::BackendContext::new(raw(&**device.raw_device()), raw(queue.as_raw()));
            gpu::direct_contexts::make_metal(&backend, None)
        }
    }
    pub fn texture(t: &wgpu::Texture, (w, h): (u32, u32)) -> Option<gpu::BackendTexture> {
        unsafe {
            let info = mtl::TextureInfo::new(raw(t.as_hal::<Metal>()?.raw_handle()));
            Some(gpu::backend_textures::make_mtl((w as i32, h as i32), gpu::Mipmapped::No, &info, "slide"))
        }
    }
    pub fn submit(ctx: &mut gpu::DirectContext, s: &mut sk::Surface) -> bool {
        ctx.flush_and_submit_surface(s, None).is_ok()
    }
}
#[cfg(not(target_os = "macos"))]
mod share {
    //! Skia on the window's Vulkan device.
    use super::*;
    use ash::vk::{self as avk, Handle};
    use eframe::wgpu::hal::api::Vulkan;
    use skia_safe::gpu::vk;

    /// How the window leaves its textures and expects them back.
    const READ: vk::ImageLayout = vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL;

    pub fn context(state: &RenderState) -> Option<gpu::DirectContext> {
        unsafe {
            let device = state.device.as_hal::<Vulkan>()?;
            let shared = device.shared_instance();
            if shared.instance_api_version() < avk::API_VERSION_1_1 {
                return None;
            }
            let (entry, instance) = (shared.entry(), shared.raw_instance());
            let get = |of: vk::GetProcOf| {
                let f = match of {
                    vk::GetProcOf::Instance(i, name) => (entry.static_fn().get_instance_proc_addr)(avk::Instance::from_raw(i as _), name),
                    vk::GetProcOf::Device(d, name) => (instance.fp_v1_0().get_device_proc_addr)(avk::Device::from_raw(d as _), name),
                };
                f.map_or(std::ptr::null(), |f| f as *const std::ffi::c_void)
            };
            let queue = (device.raw_queue().as_raw() as _, device.queue_family_index() as usize);
            let version = vk::Version::new(1, 1, 0);
            let extensions: Vec<&str> = device.enabled_device_extensions().iter().filter_map(|e| e.to_str().ok()).collect();
            let builder = vk::BackendContext::new_builder(
                instance.handle().as_raw() as _,
                device.raw_physical_device().as_raw() as _,
                device.raw_device().handle().as_raw() as _,
                queue,
                &get,
                Some(version),
            );
            let backend = builder.with_extensions(&[], &extensions).build();
            gpu::direct_contexts::make_vulkan(&backend, None)
        }
    }
    pub fn texture(t: &wgpu::Texture, (w, h): (u32, u32)) -> Option<gpu::BackendTexture> {
        unsafe {
            let image = t.as_hal::<Vulkan>()?.raw_handle().as_raw();
            let mut info = vk::ImageInfo::new(image as _, vk::Alloc::default(), vk::ImageTiling::OPTIMAL, READ, vk::Format::R8G8B8A8_UNORM, 1, None, None, None, None);
            info.image_usage_flags =
                (avk::ImageUsageFlags::COLOR_ATTACHMENT | avk::ImageUsageFlags::SAMPLED | avk::ImageUsageFlags::TRANSFER_SRC | avk::ImageUsageFlags::TRANSFER_DST).as_raw();
            Some(gpu::backend_textures::make_vk((w as i32, h as i32), &info, "slide"))
        }
    }
    pub fn submit(ctx: &mut gpu::DirectContext, s: &mut sk::Surface) -> bool {
        let state = gpu::vk::mutable_texture_states::new_vulkan(READ, avk::QUEUE_FAMILY_IGNORED);
        ctx.flush_surface_with_texture_state(s, &gpu::FlushInfo::default(), Some(&state)).is_ok() && ctx.submit(None)
    }
}

pub struct Gfx {
    link: Option<Link>,
    size: (u32, u32),
    /// The drawing, with groups being recorded on top of it.
    layers: Vec<PictureRecorder>,
    mgr: FontMgr,
    fonts: FontCollection,
    installed: Vec<String>,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        let mgr = FontMgr::new();
        let mut fonts = FontCollection::new();
        fonts.set_default_font_manager(mgr.clone(), None);
        let installed: Vec<String> = mgr.family_names().collect();
        if installed.is_empty() {
            return Err("No fonts are installed.".into());
        }
        Ok(Self { link: None, size: (1, 1), layers: vec![], mgr, fonts, installed })
    }

    /// Shares the device of a window, which has to use Metal or Vulkan.
    pub fn linked(state: &RenderState) -> Result<Self> {
        let ctx = share::context(state).ok_or("The graphics device can't be shared")?;
        Ok(Self { link: Some(Link { ctx, _state: state.clone() }), ..Self::new()? })
    }
    /// Wraps a texture of the window, which is left in the state for being read.
    pub fn target(&mut self, texture: &wgpu::Texture, size: (u32, u32)) -> Result<Target> {
        let ctx = &mut self.link.as_mut().ok_or("No device is shared")?.ctx;
        let t = share::texture(texture, size).ok_or("The texture can't be shared")?;
        let surface = gpu::surfaces::wrap_backend_texture(ctx, &t, gpu::SurfaceOrigin::TopLeft, None, ColorType::RGBA8888, None, None);
        Ok(Target { surface: surface.ok_or("The texture can't be drawn into")?, ctx: ctx.clone() })
    }
    pub fn begin_on(&mut self, _: &mut Target) -> Result<()> {
        self.begin(1, 1)
    }
    /// Hands the drawing to the graphics chip, ahead of the window's own.
    pub fn finish_on(&mut self, t: &mut Target) -> Result<()> {
        self.layers.truncate(1);
        let picture = self.recorded()?;
        t.surface.canvas().clear(sk::Color::TRANSPARENT).draw_picture(&picture, None, None);
        if share::submit(&mut t.ctx, &mut t.surface) { Ok(()) } else { Err("The slide could not be drawn".into()) }
    }

    fn canvas(&mut self) -> Result<&Canvas> {
        self.layers.last_mut().and_then(|l| l.recording_canvas()).ok_or_else(|| "Nothing is being drawn".into())
    }
    fn record(&mut self) {
        let mut r = PictureRecorder::new();
        r.begin_recording(HUGE, false);
        self.layers.push(r);
    }
    fn recorded(&mut self) -> Result<sk::Picture> {
        self.layers.pop().and_then(|mut l| l.finish_recording_as_picture(None)).ok_or_else(|| "The drawing was lost".into())
    }

    pub fn begin(&mut self, w: u32, h: u32) -> Result<()> {
        self.size = (w, h);
        self.layers.clear();
        self.record();
        Ok(())
    }
    /// Ends drawing and returns the premultiplied RGBA pixels.
    pub fn finish(&mut self) -> Result<Vec<u8>> {
        self.layers.truncate(1);
        let picture = self.recorded()?;
        let (w, h) = self.size;
        let info = ImageInfo::new((w as i32, h as i32), ColorType::RGBA8888, AlphaType::Premul, None);
        let mut out = vec![0u8; (w * h * 4) as usize];
        let mut s = sk::surfaces::wrap_pixels(&info, &mut out, None, None).ok_or("Not enough memory for the picture")?;
        s.canvas().draw_picture(&picture, None, None);
        drop(s);
        Ok(out)
    }

    pub fn transform(&mut self, m: &Mat) {
        if let Ok(c) = self.canvas() {
            c.set_matrix(&M44::from(mat(m)));
        }
    }

    /// Everything until `end_group` is recorded, to be placed as a whole.
    pub fn begin_group(&mut self, _: &Mat) -> Result<()> {
        self.record();
        Ok(())
    }
    /// Draws the group under the transform `m`. `clip` is a box (left, top, right, bottom).
    pub fn end_group(&mut self, m: &Mat, alpha: f32, clip: Option<[f32; 4]>, shade: Option<Shade>) -> Result<()> {
        let picture = self.recorded()?;
        self.transform(m);
        let c = self.canvas()?;
        let all = c.save();
        if let Some(b) = clip {
            c.clip_rect(Rect::new(b[0], b[1], b[2], b[3]), None, true);
        }
        if alpha < 1.0 {
            c.save_layer_alpha_f(None, alpha);
        }
        if let Some(sh) = shade {
            let mut p = sk::Paint::default();
            p.set_image_filter(image_filters::drop_shadow_only(sh.offset, (sh.sigma, sh.sigma), color(sh.color), None, None, None));
            c.save_layer(&sk::canvas::SaveLayerRec::default().paint(&p));
            c.draw_picture(&picture, None, None);
            c.restore();
        }
        c.draw_picture(&picture, None, None);
        c.restore_to_count(all);
        Ok(())
    }

    // ---------- shapes ----------

    /// With `hollow_open`, figures that are not closed have no inside to fill.
    pub fn path(&self, path: &[PathCmd], hollow_open: bool) -> Result<Path> {
        let mut area = PathBuilder::new_with_fill_type(PathFillType::EvenOdd);
        let mut line = PathBuilder::new();
        let (mut open, mut filled) = (false, false);
        for (i, c) in path.iter().enumerate() {
            let mut both = |f: &dyn Fn(&mut PathBuilder)| {
                f(&mut line);
                if filled {
                    f(&mut area);
                }
            };
            match *c {
                PathCmd::M(x, y) => {
                    open = true;
                    filled = !hollow_open || super::closes(&path[i + 1..]);
                    line.move_to((x, y));
                    if filled {
                        area.move_to((x, y));
                    }
                }
                PathCmd::L(x, y) if open => both(&|p| { _ = p.line_to((x, y)) }),
                PathCmd::C(a, b, c, d, x, y) if open => both(&|p| { _ = p.cubic_to((a, b), (c, d), (x, y)) }),
                PathCmd::Z if open => {
                    both(&|p| { _ = p.close() });
                    open = false;
                }
                _ => {}
            }
        }
        Ok(Path { area: area.detach(), line: line.detach() })
    }

    pub fn fill(&mut self, g: &Path, paint: &Paint) -> Result<()> {
        let shader = |stops: &[(f32, [f32; 4])], make: &dyn Fn(&gradient::Gradient) -> Option<sk::Shader>| {
            let mut stops = stops.to_vec();
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (pos, colors): (Vec<f32>, Vec<Color4f>) = stops.iter().map(|s| (s.0, color(s.1))).unzip();
            let mut p = solid([0.0, 0.0, 0.0, 1.0]);
            p.set_dither(true);
            p.set_shader(make(&gradient::Gradient::new(gradient::Colors::new(&colors, Some(&pos), TileMode::Clamp, None), gradient::Interpolation::default())));
            p
        };
        let p = match paint {
            Paint::Solid(c) => solid(*c),
            Paint::Linear { from, to, stops } => shader(stops, &|g| gradient::shaders::linear_gradient((*from, *to), g, None)),
            Paint::Radial { center, radii, stops } => {
                // A circle, stretched to an ellipse.
                let mut m = Matrix::translate(*center);
                m.pre_scale((radii.0.max(0.01), radii.1.max(0.01)), None);
                shader(stops, &|g| gradient::shaders::radial_gradient(((0.0, 0.0), 1.0), g, &m))
            }
        };
        self.canvas()?.draw_path(&g.area, &p);
        Ok(())
    }
    pub fn fill_rect(&mut self, r: [f32; 4], c: [f32; 4]) -> Result<()> {
        self.canvas()?.draw_rect(Rect::from_xywh(r[0], r[1], r[2], r[3]), &solid(c));
        Ok(())
    }
    pub fn stroke(&mut self, g: &Path, c: [f32; 4], width: f32, dash: Dash) -> Result<()> {
        self.canvas()?.draw_path(&g.line, &pen(c, width, dash));
        Ok(())
    }
    pub fn inside(&self, g: &Path, p: (f32, f32)) -> bool {
        g.area.contains(p)
    }
    pub fn on_line(&self, g: &Path, p: (f32, f32), width: f32) -> bool {
        let mut outline = PathBuilder::new();
        path_utils::fill_path_with_paint(&g.line, &pen([0.0, 0.0, 0.0, 1.0], width, Dash::Solid), &mut outline, None, None);
        outline.contains(p)
    }

    // ---------- pictures ----------

    pub fn image(&self, img: image::RgbaImage) -> Option<Image> {
        let (w, h) = img.dimensions();
        let info = ImageInfo::new((w as i32, h as i32), ColorType::RGBA8888, AlphaType::Unpremul, None);
        sk::images::raster_from_data(&info, Data::new_copy(&img), w as usize * 4).map(Image)
    }
    /// Draws the part `src` of a picture (left, top, right, bottom) into a box of size w x h,
    /// cut to the shape `g`.
    pub fn picture(&mut self, g: &Path, img: &Image, src: [f32; 4], w: f32, h: f32) -> Result<()> {
        let src = Rect::new(src[0], src[1], src[2], src[3]);
        let c = self.canvas()?;
        let small = c.local_to_device_as_3x3().map_radius(1.0).unwrap_or(1.0) * w < src.width();
        // Averaging avoids jagged edges when shrinking, a curve avoids visible pixels when enlarging.
        let how = if small { SamplingOptions::new(sk::FilterMode::Linear, sk::MipmapMode::Linear) } else { sk::CubicResampler::mitchell().into() };
        c.save();
        c.clip_path(&g.area, None, true);
        c.draw_image_rect_with_sampling_options(&img.0, Some((&src, SrcRectConstraint::Strict)), Rect::from_wh(w, h), how, &sk::Paint::default());
        c.restore();
        Ok(())
    }

    // ---------- text ----------

    /// The family itself, if it is installed, and what to fall back to.
    fn families<'a>(&self, name: &'a str) -> Vec<&'a str> {
        let like = SIMILAR.iter().find(|s| s.0 == name).map_or(&[][..], |s| s.1);
        let has = |n: &&str| self.installed.iter().any(|i| i.eq_ignore_ascii_case(n));
        std::iter::once(name).chain(like.iter().copied()).chain(ANY).filter(has).collect()
    }

    pub fn layout(&self, text: &str, runs: &[Span], b: &Block) -> Result<Layout> {
        // Both kinds of break are one unit long, so offsets stay the same.
        let text = text.replace('\u{2028}', "\n");
        let units: Vec<u16> = text.encode_utf16().collect();
        let styles: Vec<TextStyle> = runs.iter().map(|s| self.style(s, b.line)).collect();
        let mut ps = ParagraphStyle::new();
        ps.set_text_style(&styles[0]);
        ps.set_text_align(match b.align {
            Align::Left => TextAlign::Left,
            Align::Center => TextAlign::Center,
            Align::Right => TextAlign::Right,
            Align::Justify => TextAlign::Justify,
        });
        ps.set_apply_rounding_hack(false).set_replace_tab_characters(true).set_fake_missing_font_styles(true);
        ps.set_text_height_behavior(TextHeightBehavior::All);
        ps.turn_hinting_off();
        let width = if b.wrap { b.width.max(1.0) } else { 1e5 };
        let empty = match b.align {
            Align::Center => width / 2.0,
            Align::Right => width,
            _ => 0.0,
        };
        // `gaps`: extra space after each tab, so that the text after it starts at a tab stop.
        let build = |gaps: &[f32]| {
            let mut pb = ParagraphBuilder::new(&ps, &self.fonts);
            let (mut at, mut tab) = (0, 0);
            for (s, style) in runs.iter().zip(&styles) {
                pb.push_style(style);
                let part = String::from_utf16_lossy(&units[at..(at + s.len as usize).min(units.len())]);
                for (i, bit) in part.split('\t').enumerate() {
                    if i > 0 {
                        let mut wide = style.clone();
                        wide.set_letter_spacing(gaps.get(tab).copied().unwrap_or(0.0));
                        pb.push_style(&wide);
                        pb.add_text("\t");
                        pb.pop();
                        tab += 1;
                    }
                    pb.add_text(bit);
                }
                pb.pop();
                at += s.len as usize;
            }
            let mut p = pb.build();
            p.layout(width);
            Layout::new(p, &units, empty)
        };
        let mut l = build(&[]);
        let mut gaps = vec![];
        for (i, _) in units.iter().enumerate().filter(|u| *u.1 == b'\t' as u16) {
            let r = l.rects(i as u32, 1);
            let line = l.lines.iter().rev().find(|l| l.start <= i as u32).map_or(0.0, |l| l.left);
            let gap = r.first().map_or(0.0, |r| {
                let (from, to) = (r[0] - line, r[0] - line + r[2]);
                (((from / b.tab).floor() + 1.0) * b.tab - to).max(0.0)
            });
            gaps.push(gap);
            l = build(&gaps);
        }
        Ok(l)
    }

    fn style(&self, s: &Span, line: f32) -> TextStyle {
        let mut t = TextStyle::new();
        let slant = if s.italic { font_style::Slant::Italic } else { font_style::Slant::Upright };
        t.set_font_families(&self.families(s.family));
        t.set_font_style(FontStyle::new(s.weight.into(), font_style::Width::NORMAL, slant));
        t.set_font_size(s.size()).set_color(color(s.color).to_color());
        t.set_foreground_paint(&solid(s.color));
        t.set_height(line * super::LINE_HEIGHT).set_height_override(true);
        t.set_baseline_shift(super::shift(s.script, s.full));
        t.set_subpixel(true).set_font_edging(sk::font::Edging::AntiAlias);
        let mut d = TextDecoration::NO_DECORATION;
        d.set(TextDecoration::UNDERLINE, s.underline);
        d.set(TextDecoration::LINE_THROUGH, s.strike);
        t.set_decoration_type(d);
        t.set_decoration_color(color(s.color).to_color());
        t
    }

    pub fn text(&mut self, l: &Layout, x: f32, y: f32) -> Result<()> {
        l.p.paint(self.canvas()?, (x, y));
        Ok(())
    }

    /// Installed font families with the weights each has.
    pub fn faces(&self) -> FaceList {
        // macOS lists its own interface fonts with a dot; they can't be chosen by name.
        let names = self.installed.iter().filter(|n| !n.starts_with('.') && !n.is_empty());
        names
            .map(|n| {
                let mut set = self.mgr.match_family(n);
                (n.clone(), (0..set.count()).map(|i| *set.style(i).0.weight()).collect())
            })
            .collect()
    }
}

/// Writes slides as vectors.
pub fn pdf(r: &mut super::Renderer, doc: &Document, pages: &[usize], path: &File) -> Result<()> {
    let info = sk::pdf::Metadata { creator: "HexaSlides".into(), raster_dpi: Some(200.0), ..Default::default() };
    let mut out = vec![];
    let mut pdf = sk::pdf::new_document(&mut out, Some(&info));
    for i in pages {
        r.g.begin(1, 1)?;
        r.draw_slide(doc, *i, super::View { scale: 1.0, x: 0.0, y: 0.0 }, &super::Opts::default())?;
        r.g.layers.truncate(1);
        let picture = r.g.recorded()?;
        let mut page = pdf.begin_page((doc.width, doc.height), None);
        page.canvas().draw_picture(&picture, None, None);
        pdf = page.end_page();
    }
    pdf.close();
    std::fs::write(path, out).map_err(|e| format!("Could not save {}: {e}", path.display()))
}
