//! HexaSlides: a presentation editor for Windows.
//!
//! `model` is the document, `render` draws it with Direct2D/DirectWrite (used by the canvas,
//! thumbnails, slide show and exports alike), and `app` and its submodules are the interface.
pub mod app;
pub mod export;
pub mod geom;
pub mod layouts;
pub mod model;
pub mod pptx_read;
pub mod pptx_write;
pub mod render;
pub mod storage;
pub mod textedit;
