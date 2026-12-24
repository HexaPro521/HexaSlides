//! Times drawing a slide for the window, copied over and drawn in place:
//! `cargo run --release --example speed [FILE]`. WGPU_BACKEND=vulkan and so on picks an interface.
use eframe::{egui, egui_wgpu, wgpu};
use egui_kittest::wgpu::create_render_state;
use hexaslides::render::{Opts, Renderer, View, best_adapter};
use std::time::Instant;

fn main() {
    let file = std::env::args().nth(1).unwrap_or("tests/sample.pptx".into());
    let doc = hexaslides::storage::load(file.as_ref()).unwrap();
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.native_adapter_selector = Some(std::sync::Arc::new(best_adapter));
    let state = create_render_state(setup.into(), Default::default());
    let i = state.adapter.get_info();
    println!("{:?} on {}", i.backend, i.name);
    let ctx = egui::Context::default();
    for (w, h) in [(1920, 1080), (3840, 2160)] {
        let mut line = format!("{w}x{h}");
        for direct in [false, true] {
            let mut r = Renderer::new().unwrap();
            if direct {
                if let Err(e) = r.share(&state) {
                    println!("can't share: {e}");
                    continue;
                }
            }
            let copy = state.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let mut to = None;
            let mut run = |n: usize| {
                for k in 0..n {
                    // Moving a little each time, as while dragging.
                    let view = View { scale: w as f32 / doc.width, x: k as f32 % 7.0, y: 0.0 };
                    let at = k % doc.slides.len();
                    if direct {
                        r.show(&ctx, &mut to, &doc, at, (w, h), view, &Opts::default(), true).unwrap();
                    } else {
                        // The same steps the interface takes to put a picture in a texture.
                        let px = r.render(&doc, at, w, h, view, &Opts::default()).unwrap();
                        std::hint::black_box(egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px));
                        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(4 * w), rows_per_image: None };
                        state.queue.write_texture(copy.as_image_copy(), &px, layout, copy.size());
                    }
                    state.queue.submit([]);
                    // A window keeps at most a frame or two waiting.
                    if k % 2 == 1 {
                        state.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                    }
                }
            };
            run(6);
            let t = Instant::now();
            run(48);
            line += &format!("   {} {:.2} ms", if direct { "in place" } else { "copied" }, t.elapsed().as_secs_f64() * 1000.0 / 48.0);
        }
        println!("{line}");
    }
    // Which slides are slow, drawn in place.
    let mut r = Renderer::new().unwrap();
    if r.share(&state).is_ok() {
        let mut to = None;
        for at in 0..doc.slides.len() {
            let mut draw = |n: usize| {
                let mut all: Vec<f64> = (0..n)
                    .map(|k| {
                        let t = Instant::now();
                        let view = View { scale: 1920.0 / doc.width, x: k as f32, y: 0.0 };
                        r.show(&ctx, &mut to, &doc, at, (1920, 1080), view, &Opts::default(), true).unwrap();
                        let ms = t.elapsed().as_secs_f64() * 1000.0;
                        state.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
                        ms
                    })
                    .collect();
                all.sort_by(f64::total_cmp);
                (all[0], all[n / 2])
            };
            draw(3);
            let (best, usual) = draw(60);
            println!("slide {}: usually {usual:.2} ms, at best {best:.2} ms until it is handed over", at + 1);
        }
    }
}
