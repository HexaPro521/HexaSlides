//! Pictures of slides for the window. When the window's graphics device can be shared, slides
//! are drawn straight into textures that the window shows, and never leave graphics memory:
//! with DirectX 12 on Windows, Metal on macOS and Vulkan on Linux. In a browser the chip copies
//! them from a canvas. Otherwise they are drawn
//! apart and copied over.
use super::{Opts, Renderer, Result, View, gfx};
use crate::model::Document;
use eframe::egui::{self, TextureId};
use eframe::egui_wgpu::RenderState;
use eframe::wgpu;
use std::sync::{Arc, Mutex};

/// Things no longer needed, freed when no frame is being put together.
#[derive(Default)]
struct Old {
    ids: Vec<TextureId>,
    #[cfg(not(target_arch = "wasm32"))]
    textures: Vec<wgpu::Texture>,
}
type Trash = Arc<Mutex<Old>>;

pub(super) struct Shared {
    state: RenderState,
    trash: Trash,
}

pub struct Shown(Kind);
enum Kind {
    Shared { on: Canvas, size: (u32, u32), engine: u64, id: Lease },
    Copied(egui::TextureHandle),
}
/// A texture and the engine's hold on it.
struct Canvas {
    target: Option<gfx::Target>,
    #[cfg(not(target_arch = "wasm32"))]
    texture: wgpu::Texture,
    #[cfg(not(target_arch = "wasm32"))]
    queue: wgpu::Queue,
    #[cfg(not(target_arch = "wasm32"))]
    trash: Trash,
}
// A browser looks after this itself.
#[cfg(not(target_arch = "wasm32"))]
impl Drop for Canvas {
    fn drop(&mut self) {
        // The chip may still be drawing into the texture. wgpu only knows about its own work, so
        // give it some, which comes after the engine's, and keep the texture until that is done.
        self.target = None;
        self.queue.submit([]);
        let (texture, trash) = (self.texture.clone(), self.trash.clone());
        self.queue.on_submitted_work_done(move || trash.lock().unwrap().textures.push(texture));
    }
}
struct Lease(TextureId, Trash);
impl Drop for Lease {
    fn drop(&mut self) {
        self.1.lock().unwrap().ids.push(self.0);
    }
}
impl Shown {
    pub fn id(&self) -> TextureId {
        match &self.0 {
            Kind::Shared { id, .. } => id.0,
            Kind::Copied(t) => t.id(),
        }
    }
}

impl Renderer {
    /// Draws with the graphics device of a window from now on.
    pub fn share(&mut self, state: &RenderState) -> Result<()> {
        let trash = self.shared.take().map_or_else(Trash::default, |s| s.trash);
        *self = Self::with(gfx::Gfx::linked(state)?);
        self.shared = Some(Shared { state: state.clone(), trash });
        Ok(())
    }
    pub fn is_shared(&self) -> bool {
        self.shared.is_some()
    }
    /// Starts over, giving back the memory of cached pictures.
    pub fn restart(&mut self) {
        let state = self.shared.as_ref().map(|s| s.state.clone());
        if state.is_none_or(|s| self.share(&s).is_err()) {
            self.recover();
        }
    }
    /// Starts over after an error, without sharing in case that was the reason.
    pub fn recover(&mut self) {
        if let Ok(r) = Self::new() {
            *self = r;
        }
    }
    /// Call between frames.
    pub fn tidy(&mut self) {
        if let Some(s) = &self.shared {
            let old = std::mem::take(&mut *s.trash.lock().unwrap());
            if !old.ids.is_empty() {
                let mut r = s.state.renderer.write();
                old.ids.iter().for_each(|id| r.free_texture(id));
            }
        }
    }

    /// Brings a picture for the window up to date. `smooth` is for pictures that are scaled.
    #[allow(clippy::too_many_arguments)]
    pub fn show(&mut self, ctx: &egui::Context, to: &mut Option<Shown>, doc: &Document, index: usize, (w, h): (u32, u32), view: View, opts: &Opts, smooth: bool) -> Result<TextureId> {
        let limit = self.shared.as_ref().map_or(0, |s| s.state.device.limits().max_texture_dimension_2d);
        let id = if w.max(h) <= limit {
            let engine = self.engine;
            if !matches!(to, Some(Shown(Kind::Shared { size, engine: e, .. })) if *size == (w, h) && *e == engine) {
                self.make(to, (w, h), smooth)?;
            }
            let Some(Shown(Kind::Shared { on: Canvas { target: Some(target), .. }, id, .. })) = to else { unreachable!() };
            self.g.begin_on(target)?;
            let drawn = self.draw_slide(doc, index, view, opts);
            self.g.finish_on(target)?;
            drawn?;
            id.0
        } else {
            let px = self.render(doc, index, w, h, view, opts)?;
            let img = egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px);
            let how = if smooth { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
            if let Some(Shown(Kind::Copied(t))) = to {
                t.set(img, how);
                t.id()
            } else {
                let t = ctx.load_texture("slide", img, how);
                let id = t.id();
                *to = Some(Shown(Kind::Copied(t)));
                id
            }
        };
        Ok(id)
    }

    /// Puts an empty texture in place of whatever `to` held, under the same id if it had one.
    fn make(&mut self, to: &mut Option<Shown>, size: (u32, u32), smooth: bool) -> Result<()> {
        let Some(Shared { state, trash }) = &self.shared else { unreachable!() };
        use wgpu::TextureUsages as U;
        let texture = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("slide"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC | U::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        // Clearing it tells wgpu that it has content, which it would otherwise wipe before the
        // first use. It then stays in the state for being read, where the engines expect it.
        let mut e = state.device.create_command_encoder(&Default::default());
        e.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        #[cfg(not(target_arch = "wasm32"))]
        e.transition_resources(std::iter::empty(), std::iter::once(wgpu::TextureTransition { texture: &texture, selector: None, state: wgpu::TextureUses::RESOURCE }));
        state.queue.submit([e.finish()]);

        let target = Some(self.g.target(&texture, size)?);
        #[cfg(not(target_arch = "wasm32"))]
        let on = Canvas { target, texture, queue: state.queue.clone(), trash: trash.clone() };
        #[cfg(target_arch = "wasm32")]
        let on = Canvas { target };
        let filter = if smooth { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
        let mut r = state.renderer.write();
        let id = match to.take() {
            Some(Shown(Kind::Shared { id, .. })) => {
                r.update_egui_texture_from_wgpu_texture(&state.device, &view, filter, id.0);
                id
            }
            _ => Lease(r.register_native_texture(&state.device, &view, filter), trash.clone()),
        };
        *to = Some(Shown(Kind::Shared { on, size, engine: self.engine, id }));
        Ok(())
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The system's own graphics interface first, then the fastest chip.
pub fn best_adapter(adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> std::result::Result<wgpu::Adapter, String> {
    use wgpu::{Backend as B, DeviceType as D};
    let own = if cfg!(windows) { B::Dx12 } else if cfg!(target_os = "macos") { B::Metal } else { B::Vulkan };
    let rank = |a: &&wgpu::Adapter| {
        let i = a.get_info();
        let kind = match i.device_type {
            D::DiscreteGpu => 0,
            D::IntegratedGpu => 1,
            D::VirtualGpu | D::Other => 2,
            D::Cpu => 3,
        };
        let api = match i.backend {
            b if b == own => 0,
            B::Vulkan | B::Metal | B::Dx12 => 1,
            _ => 2,
        };
        // Any real chip is better than emulating one.
        (kind == 3, api, kind)
    };
    let fits = adapters.iter().filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)));
    fits.min_by_key(rank).cloned().ok_or_else(|| "No graphics device can show the window.".into())
}
