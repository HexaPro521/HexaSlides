//! PDF and picture export.
use crate::model::*;
use crate::render::{Opts, Renderer};
use crate::storage::{Res, write_atomic};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::Storage::Xps::Printing::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
use windows::core::{HSTRING, w};

/// Pixels of a slide without alpha.
fn rgb(r: &mut Renderer, doc: &Document, i: usize, width: u32) -> Res<image::RgbImage> {
    let (w, h, px) = r.render_slide(doc, i, width, &Opts::default()).map_err(|e| format!("Could not draw slide {}: {e}", i + 1))?;
    let px = px.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    image::RgbImage::from_raw(w, h, px).ok_or_else(|| "Bad picture size".into())
}

pub fn png(r: &mut Renderer, doc: &Document, i: usize, width: u32, path: &Path) -> Res<()> {
    let mut out = std::io::Cursor::new(vec![]);
    rgb(r, doc, i, width)?.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    write_atomic(path, out.get_ref())
}

/// Writes every visible slide as `slide-01.png`... into a folder.
pub fn all_png(r: &mut Renderer, doc: &Document, width: u32, dir: &Path) -> Res<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    visible(doc)
        .into_iter()
        .map(|i| {
            let p = dir.join(format!("slide-{:02}.png", i + 1));
            png(r, doc, i, width, &p).map(|_| p)
        })
        .collect()
}

fn visible(doc: &Document) -> Vec<usize> {
    (0..doc.slides.len()).filter(|i| !doc.slides[*i].hidden).collect()
}

/// Vector PDF through Windows' own PDF printer, or a PDF made of pictures if that is missing.
/// Returns false when it had to fall back.
pub fn pdf(r: &mut Renderer, doc: &Document, path: &Path) -> Res<bool> {
    let pages = visible(doc);
    if pages.is_empty() {
        return Err("Every slide is hidden, so there is nothing to export.".into());
    }
    let tmp = path.with_extension("pdf.tmp");
    let vector = vector_pdf(r, doc, &pages, &tmp).map_err(|e| e.to_string()).and_then(|_| wait_for_pdf(&tmp));
    let result = match vector {
        Ok(()) => std::fs::rename(&tmp, path).map(|_| true).map_err(|e| format!("Could not save {}: {e}", path.display())),
        Err(_) => raster_pdf(r, doc, &pages).and_then(|b| write_atomic(path, &b)).map(|_| false),
    };
    let _ = std::fs::remove_file(&tmp);
    result
}

fn vector_pdf(r: &mut Renderer, doc: &Document, pages: &[usize], path: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mode = STGM_CREATE.0 | STGM_WRITE.0 | STGM_SHARE_DENY_WRITE.0;
        let stream = SHCreateStreamOnFileEx(&HSTRING::from(path), mode, 0x80, true, None)?;
        let factory: IPrintDocumentPackageTargetFactory = CoCreateInstance(&PrintDocumentPackageTargetFactory, None, CLSCTX_INPROC_SERVER)?;
        let target = factory.CreateDocumentPackageTargetForPrintJob(w!("Microsoft Print to PDF"), w!("HexaSlides"), &stream, None)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let props = D2D1_PRINT_CONTROL_PROPERTIES { fontSubset: D2D1_PRINT_FONT_SUBSET_MODE_DEFAULT, rasterDPI: 200.0, colorSpace: D2D1_COLOR_SPACE_SRGB };
        let control = r.device.CreatePrintControl(&wic, &target, Some(&props))?;
        // Print pages are measured in 1/96 inch, slides in points.
        let k = 96.0 / 72.0;
        let size = D2D_SIZE_F { width: doc.width * k, height: doc.height * k };
        for i in pages {
            let list = r.record(doc, *i, k)?;
            control.AddPage(&list, size, None, None, None)?;
        }
        control.Close()
    }
}

/// The printer finishes in the background; wait until the file is complete.
fn wait_for_pdf(path: &Path) -> Res<()> {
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

pub fn raster_pdf(r: &mut Renderer, doc: &Document, pages: &[usize]) -> Res<Vec<u8>> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = vec![];
    let mut obj = |out: &mut Vec<u8>, head: String, data: Option<&[u8]>| {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n{head}\n", offs.len()).bytes());
        if let Some(d) = data {
            out.extend(b"stream\n");
            out.extend(d);
            out.extend(b"\nendstream\n");
        }
        out.extend(b"endobj\n");
    };
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 3 + i * 3)).collect();
    obj(&mut out, "<</Type/Catalog/Pages 2 0 R>>".into(), None);
    obj(&mut out, format!("<</Type/Pages/Count {}/Kids[{}]>>", pages.len(), kids.join(" ")), None);
    for (n, i) in pages.iter().enumerate() {
        let img = rgb(r, doc, *i, 2400)?;
        let mut jpg = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 92).encode_image(&img).map_err(|e| e.to_string())?;
        let id = 3 + n * 3;
        let (w, h) = (doc.width, doc.height);
        obj(&mut out, format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]/Resources<</XObject<</I {} 0 R>>>>/Contents {} 0 R>>", id + 1, id + 2), None);
        let head = format!(
            "<</Type/XObject/Subtype/Image/Width {}/Height {}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/DCTDecode/Length {}>>",
            img.width(),
            img.height(),
            jpg.len()
        );
        obj(&mut out, head, Some(&jpg));
        let draw = format!("{w} 0 0 {h} 0 0 cm /I Do");
        obj(&mut out, format!("<</Length {}>>", draw.len()), Some(draw.as_bytes()));
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offs.len() + 1).bytes());
    for o in &offs {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", offs.len() + 1).bytes());
    Ok(out)
}
