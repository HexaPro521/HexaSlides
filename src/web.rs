//! What the web version needs from the browser: files, a place for unsaved work, full screen.
use crate::storage::Settings;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/packaging/web/glue.js")]
extern "C" {
    fn download(name: &str, bytes: &[u8]);
    #[wasm_bindgen(catch)]
    async fn pick(accept: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn clipboard() -> Result<JsValue, JsValue>;
    fn keep(key: &str, bytes: &[u8]);
    fn forget(key: &str);
    fn hold(key: &str);
    #[wasm_bindgen(catch)]
    async fn left() -> Result<JsValue, JsValue>;
    pub fn unsaved(yes: bool);
    pub fn fullscreen(on: bool);
    pub fn is_fullscreen() -> bool;
    fn load_text(key: &str) -> Option<String>;
    fn save_text(key: &str, text: &str);
    pub fn is_mac() -> bool;
    pub fn less_motion() -> bool;
    fn title(text: &str);
}

pub fn set_title(t: &str) {
    title(t);
}
pub fn save_file(path: &Path, bytes: &[u8]) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or("download".into());
    download(&name, bytes);
}

thread_local! {
    /// Files the page was given, until they are opened.
    static FILES: RefCell<HashMap<PathBuf, Vec<u8>>> = RefCell::default();
    static LEFT: RefCell<Vec<PathBuf>> = RefCell::default();
    static INBOX: RefCell<Vec<(Want, Got)>> = RefCell::default();
}
pub fn give(path: &Path, bytes: Vec<u8>) {
    FILES.with_borrow_mut(|f| f.insert(path.into(), bytes));
}
pub fn take(path: &Path) -> Option<Vec<u8>> {
    FILES.with_borrow_mut(|f| f.remove(path))
}

/// What something that was asked for is meant for.
#[derive(Clone, PartialEq, Debug)]
pub enum Want {
    Open,
    Slides,
    Picture,
    /// A picture for one place in the inspector.
    PictureFor(eframe::egui::Id),
    Dropped,
    Paste,
    Table,
}
pub enum Got {
    File(PathBuf, Vec<u8>),
    Text(String),
    Error(String),
}
pub fn arrived(want: Want, got: Got, ctx: &eframe::egui::Context) {
    INBOX.with_borrow_mut(|i| i.push((want, got)));
    ctx.request_repaint();
}
/// Takes what has arrived and `which` accepts.
pub fn collect(which: impl Fn(&Want) -> bool) -> Vec<(Want, Got)> {
    INBOX.with_borrow_mut(|i| i.extract_if(.., |x| which(&x.0)).collect())
}

pub const PRESENTATIONS: &str = ".hexaslides,.hexa,.pptx,.ppsx,.potx,.pptm";
pub const PICTURES: &str = ".png,.jpg,.jpeg,.gif,.bmp,.webp";

pub fn ask_file(want: Want, accept: &'static str, ctx: &eframe::egui::Context) {
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        match pick(accept).await {
            Ok(v) if v.is_null() => {}
            Ok(v) => {
                let v: js_sys::Array = v.unchecked_into();
                let name = v.get(0).as_string().unwrap_or_default();
                arrived(want, Got::File(name.into(), js_sys::Uint8Array::new(&v.get(1)).to_vec()), &ctx);
            }
            Err(_) => arrived(want, Got::Error("The file could not be read.".into()), &ctx),
        }
    });
}
pub fn ask_clipboard(want: Want, ctx: &eframe::egui::Context) {
    let ctx = ctx.clone();
    wasm_bindgen_futures::spawn_local(async move {
        let got = match clipboard().await {
            Ok(v) => Got::Text(v.as_string().unwrap_or_default()),
            Err(_) => Got::Error(format!("The browser did not let HexaSlides read the clipboard. Press {} instead.", if is_mac() { "⌘V" } else { "Ctrl+V" })),
        };
        arrived(want, got, &ctx);
    });
}

pub fn load_settings() -> Settings {
    load_text("settings").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}
pub fn save_settings(s: &Settings) {
    if let Ok(t) = serde_json::to_string(s) {
        save_text("settings", &t);
    }
}

/// Autosaved copy of unsaved work, kept by the browser. A lock with the same name tells the
/// pages that are still open from those that are gone.
pub struct Recovery(String);
impl Recovery {
    pub fn start() -> Option<Self> {
        let key = format!("recovery-{}-{}", js_sys::Date::now(), (js_sys::Math::random() * 1e9) as u32);
        hold(&key);
        Some(Self(key))
    }
    pub fn write(&self, doc: &crate::model::Document) {
        if let Ok(b) = crate::storage::to_bytes(doc) {
            keep(&self.0, &b);
        }
    }
    pub fn leave(self, doc: &crate::model::Document) {
        self.write(doc);
    }
    pub fn clear(&self) {
        forget(&self.0);
    }
    /// What `find_left` found.
    pub fn orphans() -> Vec<PathBuf> {
        LEFT.take()
    }
    pub fn discard(path: &Path) {
        forget(&path.to_string_lossy());
    }
}
/// Looks for work left behind by pages that are gone.
pub async fn find_left() {
    let Ok(v) = left().await else { return };
    for x in js_sys::Array::from(&v).iter() {
        let x: js_sys::Array = x.unchecked_into();
        let key: PathBuf = x.get(0).as_string().unwrap_or_default().into();
        give(&key, js_sys::Uint8Array::new(&x.get(1)).to_vec());
        LEFT.with_borrow_mut(|l| l.push(key));
    }
}

/// Tells the Android app whether its back button has something to close here.
pub fn can_go_back(on: bool) {
    let _ = js_sys::Reflect::set(&js_sys::global(), &"hexaCanBack".into(), &on.into());
}

/// Whether the browser draws with WebGPU. If not, eframe draws with `glow`: wgpu's own WebGL
/// drawing stays empty in Safari on the iPhone simulator.
async fn webgpu() -> bool {
    let get = |o: &JsValue, k: &str| js_sys::Reflect::get(o, &k.into()).ok().filter(|v| v.is_truthy());
    let Some(gpu) = get(&js_sys::global(), "navigator").and_then(|n| get(&n, "gpu")) else { return false };
    let Some(ask) = get(&gpu, "requestAdapter").and_then(|f| f.dyn_into::<js_sys::Function>().ok()) else { return false };
    let Some(asked) = ask.call0(&gpu).ok().and_then(|p| p.dyn_into::<js_sys::Promise>().ok()) else { return false };
    wasm_bindgen_futures::JsFuture::from(asked).await.is_ok_and(|a| a.is_truthy())
}

/// Starts HexaSlides in the page.
pub fn run() {
    wasm_bindgen_futures::spawn_local(async {
        find_left().await;
        let Some(canvas) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("app")) else { return };
        let runner = eframe::WebRunner::new();
        let options = eframe::WebOptions { renderer: if webgpu().await { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow }, ..Default::default() };
        let start = runner.start(
            canvas.unchecked_into(),
            options,
            Box::new(|cc| {
                let mut app = crate::app::App::new(&cc.egui_ctx, true, None)?;
                if let Some(s) = &cc.wgpu_render_state {
                    app.share(s, true);
                } else {
                    app.graphics = "WebGL, slides copied".into();
                }
                Ok(Box::new(app))
            }),
        );
        match start.await {
            Ok(()) => {
                // It stops when it is dropped.
                std::mem::forget(runner);
                ready("");
            }
            Err(e) => ready(&e.as_string().unwrap_or_else(|| format!("{e:?}"))),
        }
    });
}
#[wasm_bindgen(module = "/packaging/web/glue.js")]
extern "C" {
    /// Takes the loading screen away, or shows why there is nothing to see.
    fn ready(error: &str);
}
