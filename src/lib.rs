//! HexaSlides: a presentation editor.
//!
//! `model` is the document, `render` draws it (used by the canvas,
//! thumbnails, slide show and exports alike), and `app` and its submodules are the interface.
pub mod app;
pub mod export;
pub mod geom;
pub mod layouts;
pub mod model;
pub mod motion;
pub mod pptx_read;
pub mod pptx_write;
pub mod render;
pub mod storage;
pub mod textedit;
#[cfg(target_arch = "wasm32")]
pub mod web;
