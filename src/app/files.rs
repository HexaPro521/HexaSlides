//! Opening, saving and the clipboard, with the dialogs of the system or by way of a browser.
use super::*;

impl App {
    pub(super) fn insert_or_fail(&mut self, b: Vec<u8>) {
        if !self.insert_image(b) {
            self.fail("This picture format can't be read. Use PNG, JPEG, GIF, BMP or WebP.".into());
        }
    }
    fn insert_slides_file(&mut self, p: &Path) {
        match storage::load(p) {
            Ok(d) => self.insert_slides_from(&d),
            Err(e) => self.fail(e),
        }
    }
    /// Opens a dropped presentation, or inserts a dropped picture.
    fn dropped(&mut self, ctx: &egui::Context, p: PathBuf, read: impl FnOnce(&Path) -> Option<Vec<u8>>) {
        match storage::ext_of(&p).as_str() {
            storage::EXT | "hexa" | "pptx" | "ppsx" | "potx" | "pptm" => self.guarded(ctx, After::Open(Some(p))),
            _ => match read(&p).is_some_and(|b| self.insert_image(b)) {
                true => {}
                false => self.fail(format!("{} is neither a presentation nor a picture HexaSlides can read.", p.display())),
            },
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl App {
    pub(super) fn save(&mut self, ask: bool) -> bool {
        let target = match &self.path {
            Some(p) if !ask && matches!(storage::ext_of(p).as_str(), storage::EXT | "hexa" | "pptx") => Some(p.clone()),
            _ => rfd::FileDialog::new()
                .add_filter("HexaSlides presentation", &[storage::EXT])
                .add_filter("PowerPoint presentation", &["pptx"])
                .set_file_name(format!("{}.{}", self.file_stem(), storage::EXT))
                .save_file(),
        };
        target.is_some_and(|p| self.save_to(&p))
    }
    pub(super) fn pick_presentation(&mut self, _: &egui::Context) {
        if let Some(p) = rfd::FileDialog::new().add_filter("Presentations", &[storage::EXT, "hexa", "pptx", "ppsx", "potx", "pptm"]).pick_file() {
            self.open_path(&p);
        }
    }
    pub(super) fn pick_slides(&mut self, _: &egui::Context) {
        if let Some(p) = rfd::FileDialog::new().add_filter("Presentations", &[storage::EXT, "hexa", "pptx"]).pick_file() {
            self.insert_slides_file(&p);
        }
    }
    /// Asks for a picture when `clicked`. In a browser the answer comes in a later frame, so ask
    /// for `place` in every frame; without a place the picture is put on the slide.
    pub(super) fn pick_image(&mut self, _: &egui::Context, _place: Option<egui::Id>, clicked: bool) -> Option<Vec<u8>> {
        if !clicked {
            return None;
        }
        let p = rfd::FileDialog::new().add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "bmp", "webp"]).pick_file()?;
        std::fs::read(&p).map_err(|e| self.fail(format!("Could not read {}: {e}", p.display()))).ok()
    }
    pub(super) fn export_pdf(&mut self, ctx: &egui::Context) {
        let name = format!("{}.pdf", self.file_stem());
        if let Some(p) = rfd::FileDialog::new().add_filter("PDF", &["pdf"]).set_file_name(name).save_file() {
            match crate::export::pdf(&mut self.r, &self.doc, &p) {
                Ok(true) => self.toast(ctx, "PDF exported"),
                Ok(false) => self.toast(ctx, "PDF exported as pictures, because \"Microsoft Print to PDF\" is not available"),
                Err(e) => self.fail(e),
            }
        }
    }
    pub(super) fn export_png(&mut self, ctx: &egui::Context) {
        if let Some(d) = rfd::FileDialog::new().set_title("Choose a folder for the pictures").pick_folder() {
            let dir = d.join(format!("{} slides", self.file_stem()));
            match crate::export::all_png(&mut self.r, &self.doc, 1920, &dir) {
                Ok(v) => self.toast(ctx, format!("{} pictures saved in {}", v.len(), dir.display())),
                Err(e) => self.fail(e),
            }
        }
    }
    pub(super) fn request_paste(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
    }
    /// Text on the clipboard, when `clicked`. In a browser it comes in a later frame.
    pub(super) fn clipboard_text(&mut self, _: &egui::Context, clicked: bool) -> Option<String> {
        clicked.then(|| arboard::Clipboard::new().and_then(|mut b| b.get_text()).unwrap_or_default())
    }
    pub(super) fn incoming_files(&mut self, ctx: &egui::Context) {
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            self.dropped(ctx, f.path().to_path_buf(), |p| std::fs::read(p).ok());
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl App {
    pub(super) fn save(&mut self, ask: bool) -> bool {
        if ask {
            self.dialog = Some(Dialog::SaveAs(self.file_stem()));
            return false;
        }
        let same = self.path.clone().filter(|p| matches!(storage::ext_of(p).as_str(), storage::EXT | "hexa" | "pptx"));
        let p = same.unwrap_or_else(|| format!("{}.{}", self.file_stem(), storage::EXT).into());
        self.save_to(&p)
    }
    /// The dialog that stands in for the one of the system.
    pub(super) fn save_as(&mut self, ui: &mut egui::Ui, name: &str) {
        ui.heading("Save to this computer");
        ui.add_space(4.0);
        let mut n = name.to_string();
        ui.add(egui::TextEdit::singleline(&mut n).desired_width(320.0).hint_text("Name"));
        let clean: String = n.chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
        let ok = !clean.trim().is_empty();
        self.dialog = Some(Dialog::SaveAs(n));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            for (label, ext) in [("HexaSlides (.hexaslides)", storage::EXT), ("PowerPoint (.pptx)", "pptx")] {
                if ui.add_enabled(ok, egui::Button::new(label)).clicked() {
                    self.dialog = None;
                    if self.save_to(Path::new(&format!("{}.{ext}", clean.trim()))) {
                        self.toast(ui.ctx(), "Saved to your downloads");
                    }
                }
            }
            if ui.button("Cancel").clicked() {
                self.dialog = None;
            }
        });
    }
    pub(super) fn pick_presentation(&mut self, ctx: &egui::Context) {
        web::ask_file(Want::Open, web::PRESENTATIONS, ctx);
    }
    pub(super) fn pick_slides(&mut self, ctx: &egui::Context) {
        web::ask_file(Want::Slides, web::PRESENTATIONS, ctx);
    }
    pub(super) fn pick_image(&mut self, ctx: &egui::Context, place: Option<egui::Id>, clicked: bool) -> Option<Vec<u8>> {
        let want = place.map_or(Want::Picture, Want::PictureFor);
        if clicked {
            web::ask_file(want, web::PICTURES, ctx);
            return None;
        }
        match web::collect(|w| *w == want).pop()?.1 {
            Got::File(_, b) => return Some(b),
            Got::Error(e) => self.fail(e),
            Got::Text(_) => {}
        }
        None
    }
    pub(super) fn export_pdf(&mut self, ctx: &egui::Context) {
        let name = format!("{}.pdf", self.file_stem());
        match crate::export::pdf(&mut self.r, &self.doc, Path::new(&name)) {
            Ok(_) => self.toast(ctx, "PDF saved to your downloads"),
            Err(e) => self.fail(e),
        }
    }
    pub(super) fn export_png(&mut self, ctx: &egui::Context) {
        let name = format!("{} slides.zip", self.file_stem());
        match crate::export::png_zip(&mut self.r, &self.doc, 1920) {
            Ok(b) => {
                web::save_file(Path::new(&name), &b);
                self.toast(ctx, "Pictures saved to your downloads");
            }
            Err(e) => self.fail(e),
        }
    }
    pub(super) fn request_paste(&mut self, ctx: &egui::Context) {
        web::ask_clipboard(Want::Paste, ctx);
    }
    pub(super) fn clipboard_text(&mut self, ctx: &egui::Context, clicked: bool) -> Option<String> {
        if clicked {
            web::ask_clipboard(Want::Table, ctx);
        }
        match web::collect(|w| *w == Want::Table).pop()?.1 {
            Got::Text(t) => return Some(t),
            Got::Error(e) => self.fail(e),
            Got::File(..) => {}
        }
        None
    }
    pub(super) fn incoming_files(&mut self, ctx: &egui::Context) {
        for f in ctx.input(|i| i.raw.dropped_files.clone()) {
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let got = f.bytes_async().await.map_or_else(Got::Error, |b| Got::File(f.path().to_path_buf(), b));
                web::arrived(Want::Dropped, got, &ctx);
            });
        }
        for (want, got) in web::collect(|w| !matches!(w, Want::PictureFor(_) | Want::Table)) {
            match (want, got) {
                (_, Got::Error(e)) => self.fail(e),
                (Want::Paste, Got::Text(t)) => self.paste(&t),
                (Want::Open, Got::File(p, b)) => {
                    web::give(&p, b);
                    self.open_path(&p);
                }
                (Want::Slides, Got::File(p, b)) => {
                    web::give(&p, b);
                    self.insert_slides_file(&p);
                }
                (Want::Dropped, Got::File(p, b)) => {
                    web::give(&p, b);
                    self.dropped(ctx, p, web::take);
                }
                (Want::Picture, Got::File(_, b)) => self.insert_or_fail(b),
                _ => {}
            }
        }
    }
}
#[cfg(target_arch = "wasm32")]
use crate::web::{self, Got, Want};
