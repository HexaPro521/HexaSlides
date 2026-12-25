//! Native files: a zip with `document.json` and the pictures it uses. Also settings and recovery.
use crate::model::*;
use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zip::write::SimpleFileOptions;

pub type Res<T> = Result<T, String>;
/// The app's own file type. Older versions called it `.hexa`.
pub const EXT: &str = hexa_ui::SLIDES.ext;

pub fn err(what: &str) -> impl Fn(&dyn std::fmt::Display) -> String + '_ {
    move |e| format!("{what}: {e}")
}

#[derive(Serialize, Deserialize)]
struct FileFormat<D> {
    format: String,
    version: u32,
    document: D,
}

pub fn to_bytes(doc: &Document) -> Res<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    let fail = |e: &dyn std::fmt::Display| format!("Could not write the file: {e}");
    let json = serde_json::to_vec(&FileFormat { format: "hexaslides".into(), version: 1, document: doc }).map_err(|e| fail(&e))?;
    z.start_file("document.json", SimpleFileOptions::default()).map_err(|e| fail(&e))?;
    z.write_all(&json).map_err(|e| fail(&e))?;
    let stored = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for m in doc.used_media() {
        if let Some(b) = doc.media.get(&m) {
            z.start_file(format!("media/{m}"), stored).map_err(|e| fail(&e))?;
            z.write_all(b).map_err(|e| fail(&e))?;
        }
    }
    Ok(z.finish().map_err(|e| fail(&e))?.into_inner())
}

pub fn from_bytes(bytes: &[u8]) -> Res<Document> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "This is not a HexaSlides file.".to_string())?;
    let json = read_entry(&mut z, "document.json").ok_or("This is not a HexaSlides file.")?;
    let f: FileFormat<Document> = serde_json::from_slice(&json).map_err(|e| format!("The file is damaged: {e}"))?;
    if f.version > 1 {
        return Err("This file was made by a newer version of HexaSlides.".into());
    }
    let mut doc = f.document;
    let names: Vec<String> = z.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
    for n in names {
        if let Some(key) = n.strip_prefix("media/").filter(|k| !k.is_empty()) {
            if let Some(b) = read_entry(&mut z, &n) {
                doc.media.insert(key.into(), Arc::new(b));
            }
        }
    }
    sanitize(&mut doc);
    Ok(doc)
}

pub fn read_entry<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut f = z.by_name(name).ok()?;
    let mut v = vec![];
    f.read_to_end(&mut v).ok()?;
    Some(v)
}

/// Repairs whatever would break the editor's assumptions, and keeps new ids unique.
pub fn sanitize(doc: &mut Document) {
    if !(doc.width.is_finite() && doc.height.is_finite()) || doc.width < 10.0 || doc.height < 10.0 {
        (doc.width, doc.height) = (960.0, 540.0);
    }
    if doc.slides.is_empty() {
        doc.slides.push(Arc::new(Slide::default()));
    }
    for i in 0..doc.slides.len() {
        let s = doc.slide_mut(i);
        reserve_id(s.id);
        for e in &mut s.elements {
            reserve_id(e.id);
            e.group.iter().for_each(|g| reserve_id(*g));
            for v in [&mut e.x, &mut e.y, &mut e.w, &mut e.h, &mut e.rot, &mut e.opacity] {
                if !v.is_finite() {
                    *v = 1.0;
                }
            }
            (e.w, e.h) = (e.w.max(0.0), e.h.max(0.0));
            for t in e.texts_mut() {
                if t.paras.is_empty() {
                    t.paras.push(Para::default());
                }
                for p in &mut t.paras {
                    if p.runs.is_empty() {
                        p.runs.push(Run::default());
                    }
                }
            }
            if let Kind::Table(t) = &mut e.kind {
                if t.rows.is_empty() || t.cols.is_empty() {
                    *t = Table::default();
                }
                let n = t.cols.len();
                t.cells.resize(t.rows.len(), vec![]);
                t.cells.iter_mut().for_each(|r| r.resize(n, Cell::default()));
            }
        }
        s.prune();
    }
}

#[cfg(target_arch = "wasm32")]
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    crate::web::save_file(path, bytes);
    Ok(())
}
/// Writes next to the target first, so that a crash never leaves half a file behind.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let r = fs::write(&tmp, bytes).and_then(|_| fs::rename(&tmp, path));
    r.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("Could not save {}: {e}", path.display())
    })
}

pub fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn load(path: &Path) -> Res<Document> {
    #[cfg(target_arch = "wasm32")]
    let read = crate::web::take(path).ok_or("the page no longer has it");
    #[cfg(not(target_arch = "wasm32"))]
    let read = fs::read(path);
    let bytes = read.map_err(|e| format!("Could not open {}: {e}", path.display()))?;
    match ext_of(path).as_str() {
        "pptx" | "ppsx" | "potx" | "pptm" => crate::pptx_read::read(&bytes),
        _ => from_bytes(&bytes),
    }
}
pub fn save(path: &Path, doc: &Document) -> Res<()> {
    let bytes = if ext_of(path) == "pptx" { crate::pptx_write::write(doc)? } else { to_bytes(doc)? };
    write_atomic(path, &bytes)
}

// ---------- settings ----------

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub recent: Vec<PathBuf>,
    pub dark: bool,
    pub snap: bool,
    pub grid: bool,
    pub notes: bool,
    pub presenter: bool,
    /// Whether the interface moves; as the system prefers if not set.
    pub motion: Option<bool>,
}
impl Default for Settings {
    fn default() -> Self {
        Self { recent: vec![], dark: true, snap: true, grid: false, notes: true, presenter: true, motion: None }
    }
}

/// Folders for settings, and for data that belongs to this computer only.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
enum Place {
    Settings,
    Local,
}
#[cfg(not(target_arch = "wasm32"))]
fn app_dir(place: Place) -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let d = if cfg!(windows) {
        var(if let Place::Settings = place { "APPDATA" } else { "LOCALAPPDATA" })?.join("HexaSlides")
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support/HexaSlides")
    } else {
        let (own, usual) = if let Place::Settings = place { ("XDG_CONFIG_HOME", ".config") } else { ("XDG_STATE_HOME", ".local/state") };
        var(own).or_else(|| Some(var("HOME")?.join(usual)))?.join("hexaslides")
    };
    fs::create_dir_all(&d).ok()?;
    Some(d)
}
impl Settings {
    pub fn load() -> Self {
        #[cfg(target_arch = "wasm32")]
        return crate::web::load_settings();
        #[cfg(not(target_arch = "wasm32"))]
        Self::read()
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn read() -> Self {
        let read = || serde_json::from_slice(&fs::read(app_dir(Place::Settings)?.join("settings.json")).ok()?).ok();
        read().unwrap_or_default()
    }
    pub fn save(&self) {
        #[cfg(target_arch = "wasm32")]
        crate::web::save_settings(self);
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(d), Ok(j)) = (app_dir(Place::Settings), serde_json::to_vec_pretty(self)) {
            let _ = write_atomic(&d.join("settings.json"), &j);
        }
    }
    pub fn remember(&mut self, p: &Path) {
        self.recent.retain(|r| r != p);
        self.recent.insert(0, p.into());
        self.recent.truncate(10);
    }
}

#[cfg(target_arch = "wasm32")]
pub use crate::web::Recovery;

/// Autosaved copy of unsaved work. The lock file tells a crashed instance from a running one.
#[cfg(not(target_arch = "wasm32"))]
pub struct Recovery {
    path: PathBuf,
    lock_path: PathBuf,
    _lock: File,
}
#[cfg(not(target_arch = "wasm32"))]
impl Recovery {
    pub fn start() -> Option<Self> {
        let dir = app_dir(Place::Local)?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
        let name = format!("recovery-{}-{stamp}", std::process::id());
        let lock_path = dir.join(format!("{name}.lock"));
        let lock = File::create(&lock_path).ok()?;
        lock.try_lock().ok()?;
        Some(Self { path: dir.join(format!("{name}.{EXT}")), lock_path, _lock: lock })
    }
    pub fn write(&self, doc: &Document) {
        if let Ok(b) = to_bytes(doc) {
            let _ = write_atomic(&self.path, &b);
        }
    }
    /// Leaves a copy behind for the next start.
    pub fn leave(self, doc: &Document) {
        self.write(doc);
        std::mem::forget(self);
    }
    pub fn clear(&self) {
        let _ = fs::remove_file(&self.path);
    }
    pub fn discard(path: &Path) {
        let _ = fs::remove_file(path);
    }
    /// Files left behind by instances that are no longer running.
    pub fn orphans() -> Vec<PathBuf> {
        let Some(dir) = app_dir(Place::Local) else { return vec![] };
        let mut out = vec![];
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with("recovery-") {
                continue;
            }
            let lock = p.with_extension("lock");
            // Without a lock file it was offered before, but neither recovered nor discarded.
            let free = !lock.exists() || File::open(&lock).is_ok_and(|f| f.try_lock().is_ok());
            if free && hexa_ui::SLIDES.is_own(&ext_of(&p)) {
                out.push(p);
            } else if free && ext_of(&p) == "lock" {
                let _ = fs::remove_file(&p);
            }
        }
        out
    }
}
#[cfg(not(target_arch = "wasm32"))]
impl Drop for Recovery {
    fn drop(&mut self) {
        self.clear();
        let _ = self._lock.unlock();
        let _ = fs::remove_file(&self.lock_path);
    }
}
