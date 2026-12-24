#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#[cfg(not(target_arch = "wasm32"))]
use eframe::egui;
#[cfg(not(target_arch = "wasm32"))]
use hexaslides::{app::App, export, render::Renderer, storage};
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

/// `hexaslides --convert input output` where the output is .pdf, .pptx, .hexa, or a folder
/// that receives one PNG per slide.
#[cfg(not(target_arch = "wasm32"))]
fn convert(from: PathBuf, to: PathBuf) -> Result<(), String> {
    let doc = storage::load(&from)?;
    let start = || Renderer::new().map_err(|e| e.to_string());
    match storage::ext_of(&to).as_str() {
        "pdf" => export::pdf(&mut start()?, &doc, &to).map(|_| ()),
        "pptx" | storage::EXT => storage::save(&to, &doc),
        "" => export::all_png(&mut start()?, &doc, 1920, &to).map(|_| ()),
        x => Err(format!("Can't convert to .{x}")),
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    hexaslides::web::run();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.first().is_some_and(|a| a.as_os_str() == "--convert") {
        let r = match args.as_slice() {
            [_, from, to] => convert(from.clone(), to.clone()),
            _ => Err("Usage: hexaslides --convert INPUT OUTPUT".into()),
        };
        if let Err(e) = r {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let show = args.first().is_some_and(|a| a.as_os_str() == "--show");
    let mut viewport = egui::ViewportBuilder::default().with_title("HexaSlides").with_app_id("hexaslides").with_inner_size([1360.0, 820.0]).with_min_inner_size([900.0, 560.0]).with_drag_and_drop(true);
    if let Ok(i) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(i);
    }
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(s) = &mut options.wgpu_options.wgpu_setup {
        s.native_adapter_selector = Some(std::sync::Arc::new(hexaslides::render::best_adapter));
    }
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        // The standard menu would take Command+Q and quit without asking to save.
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_default_menu(false);
        }));
    }
    let open = args.into_iter().nth(show as usize);
    let run = eframe::run_native("HexaSlides", options, Box::new(move |cc| {
        let mut app = App::new(&cc.egui_ctx, true, open)?;
        app.show_at_start = show;
        if let Some(s) = &cc.wgpu_render_state {
            app.share(s, false);
        }
        Ok(Box::new(app))
    }));
    if let Err(e) = run {
        // On Linux the box below needs a helper program that may be missing.
        eprintln!("HexaSlides could not start: {e}");
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("HexaSlides").set_description(format!("HexaSlides could not start.\n\n{e}")).show();
        std::process::exit(1);
    }
}
