//! Application state and commands. Each frame shows the panels, then `commit` compares the
//! document with its last known state and records an undo step if anything changed.
mod anim;
mod canvas;
mod files;
mod inspector;
mod panels;
mod show;
mod widgets;

use crate::layouts;
use crate::model::*;
use crate::render::{Renderer, Shown};
use crate::storage::{self, Recovery, Settings};
use crate::textedit::{self, Pos};
use eframe::egui::{self, Key, Modifiers};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use canvas::{Drag, Tool};
pub use show::Show;

/// Text being edited, and where.
#[derive(Clone, Debug, Default)]
pub struct TextEdit {
    pub id: Id,
    pub cell: Option<(usize, usize)>,
    pub caret: Pos,
    pub anchor: Pos,
    /// Column that vertical movement tries to keep.
    pub goal: Option<f32>,
    /// Style for the next typed text, when it differs from its surroundings.
    pub style: Option<TextStyle>,
    pub preedit: String,
}
impl TextEdit {
    pub fn range(&self) -> (Pos, Pos) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Format,
    Slide,
    Motion,
}

#[derive(Clone, PartialEq, Debug)]
pub enum After {
    Close,
    New,
    Open(Option<PathBuf>),
}
#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    Unsaved(After),
    Shortcuts,
    About,
    Error(String),
    /// Asks for a name and a kind of file.
    #[cfg(target_arch = "wasm32")]
    SaveAs(String),
    Recover(Vec<PathBuf>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cmd {
    New, Open, Save, SaveAs, ExportPdf, ExportPng, InsertSlides, Quit,
    Undo, Redo, Cut, Copy, Paste, Duplicate, Delete, SelectAll, Find,
    NewSlide, DuplicateSlide, DeleteSlide, HideSlide, SlideUp, SlideDown,
    Group, Ungroup, Front, Forward, Backward, Back, Lock,
    AlignLeft, AlignCenter, AlignRight, AlignTop, AlignMiddle, AlignBottom, SpreadH, SpreadV,
    Bold, Italic, Underline, Strike, Bigger, Smaller, Super, Sub,
    TextLeft, TextCenter, TextRight, TextJustify, Bullets, Numbers, Indent, Outdent, ClearFormat,
    CopyStyle, PasteStyle,
    ZoomIn, ZoomOut, ZoomFit, Zoom100,
    PlayStart, PlayHere, Rehearse, Sorter, Shortcuts, About,
    InsertImage, InsertTable, InsertChart, Footnote,
}

struct Thumb {
    slide: Arc<Slide>,
    look: Look,
    width: u32,
    number: usize,
    tex: Shown,
}
/// Everything outside a slide that changes how it is drawn.
#[derive(Clone, PartialEq)]
struct Look {
    theme: Arc<Theme>,
    footer: Footer,
    size: (f32, f32),
}

#[derive(Default)]
pub struct Find {
    pub open: bool,
    pub needle: String,
    pub with: String,
    pub case: bool,
    focus: bool,
    pub note: String,
}

#[derive(Clone)]
struct Snapshot {
    doc: Document,
    cur: usize,
}

/// What a phone shows.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Page {
    #[default]
    Slide,
    List,
    Format,
    Notes,
}

pub struct App {
    pub page: Page,
    /// Fingers need larger handles.
    fingers: bool,
    pub doc: Document,
    pub cur: usize,
    pub sel: Vec<Id>,
    pub edit: Option<TextEdit>,
    pub tool: Tool,
    pub tab: Tab,
    pub dialog: Option<Dialog>,
    pub find: Find,
    pub show: Option<Show>,
    pub path: Option<PathBuf>,
    pub sorter: bool,
    /// The slide list, not the canvas, receives Delete, Ctrl+C...
    pub slides_focused: bool,
    pub settings: Settings,

    r: Renderer,
    committed: Snapshot,
    saved: Document,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// Steps with the same key in quick succession become one.
    merge: Option<(u64, f64)>,
    merge_now: Option<u64>,
    dirty: bool,

    drag: Option<Drag>,
    zoom: Option<f32>,
    pan: egui::Vec2,
    flight: Option<canvas::Flight>,
    /// Where the slides are drawn in the list, and since when they exist.
    cards: HashMap<Id, (anim::Glide, f64)>,
    cards_width: f32,
    tab_mark: Option<anim::Glide>,
    canvas: canvas::Cache,
    preview: Option<canvas::Preview>,
    thumbs: HashMap<Id, Thumb>,
    scroll_to_cur: bool,
    pen: Stroke,

    clip: Vec<Element>,
    clip_slide: Option<Slide>,
    clip_media: BTreeMap<String, Arc<Vec<u8>>>,
    clip_paras: Vec<Para>,
    clip_text: String,
    style_clip: Option<(Option<TextStyle>, Option<(Fill, Stroke)>)>,

    toast: Option<(String, f64)>,
    persist: bool,
    recovery: Option<Recovery>,
    last_autosave: f64,
    title: String,
    monitors: Vec<usize>,
    closing: bool,
    font_filter: String,
    /// What draws the window, for the About box.
    pub graphics: String,
    /// Start the show as soon as the window is open.
    pub show_at_start: bool,
}

impl App {
    /// Lets slides be drawn on the graphics chip that shows the window. Where a chip is only
    /// emulated, Skia is faster without it, so that is skipped unless `always`.
    pub fn share(&mut self, state: &eframe::egui_wgpu::RenderState, always: bool) {
        let i = state.adapter.get_info();
        let direct = (always || cfg!(not(portable)) || i.device_type != eframe::wgpu::DeviceType::Cpu) && self.r.share(state).is_ok();
        let api = match i.backend {
            eframe::wgpu::Backend::Dx12 => "DirectX 12",
            eframe::wgpu::Backend::Vulkan => "Vulkan",
            eframe::wgpu::Backend::Metal => "Metal",
            eframe::wgpu::Backend::BrowserWebGpu => "WebGPU",
            _ if cfg!(target_arch = "wasm32") => "WebGL",
            _ => "OpenGL",
        };
        self.graphics = format!("{api}{}{}{}", if i.name.is_empty() { "" } else { " on " }, i.name, if direct { "" } else { ", slides copied" });
    }
    /// Whether slides are drawn in place.
    pub fn is_shared(&self) -> bool {
        self.r.is_shared()
    }
    /// `persist` turns on settings, recovery files and everything else outside the document.
    pub fn new(ctx: &egui::Context, persist: bool, open: Option<PathBuf>) -> Result<Self, String> {
        let r = Renderer::new().map_err(|e| format!("The drawing engine could not be started: {e}"))?;
        let settings = if persist { Settings::load() } else { Settings { motion: Some(true), ..Default::default() } };
        widgets::setup(ctx, settings.dark);
        anim::set(ctx, settings.motion.unwrap_or_else(|| !anim::unwanted()));
        let doc = Document::starter();
        let mut app = Self {
            page: Page::Slide,
            fingers: false,
            cur: 0,
            sel: vec![],
            edit: None,
            tool: Tool::Select,
            tab: Tab::Slide,
            dialog: None,
            find: Find::default(),
            show: None,
            path: None,
            sorter: false,
            slides_focused: false,
            settings,
            r,
            committed: Snapshot { doc: doc.clone(), cur: 0 },
            saved: doc.clone(),
            doc,
            undo: vec![],
            redo: vec![],
            merge: None,
            merge_now: None,
            dirty: false,
            drag: None,
            zoom: None,
            pan: egui::Vec2::ZERO,
            flight: None,
            cards: HashMap::new(),
            cards_width: 0.0,
            tab_mark: None,
            canvas: canvas::Cache::default(),
            preview: None,
            thumbs: HashMap::new(),
            scroll_to_cur: false,
            pen: Stroke { color: Some(Color::theme(ACCENT + 3)), width: 3.0, ..Default::default() },
            clip: vec![],
            clip_slide: None,
            clip_media: BTreeMap::new(),
            clip_paras: vec![],
            clip_text: String::new(),
            style_clip: None,
            toast: None,
            persist,
            recovery: None,
            last_autosave: 0.0,
            title: String::new(),
            monitors: vec![],
            closing: false,
            font_filter: String::new(),
            graphics: String::new(),
            show_at_start: false,
        };
        if persist {
            let left = Recovery::orphans();
            app.recovery = Recovery::start();
            if !left.is_empty() {
                app.dialog = Some(Dialog::Recover(left));
            }
        }
        if let Some(p) = open {
            app.open_path(&p);
        }
        Ok(app)
    }

    // ---------- document access ----------

    pub fn slide(&self) -> &Slide {
        &self.doc.slides[self.cur]
    }
    pub fn slide_mut(&mut self) -> &mut Slide {
        self.doc.slide_mut(self.cur)
    }
    pub fn el(&self, id: Id) -> Option<&Element> {
        self.slide().el(id)
    }
    pub fn selected(&self) -> impl Iterator<Item = &Element> {
        self.slide().elements.iter().filter(|e| self.sel.contains(&e.id))
    }
    fn each_selected(&mut self, mut f: impl FnMut(&mut Element)) {
        let sel = self.sel.clone();
        self.slide_mut().elements.iter_mut().filter(|e| sel.contains(&e.id)).for_each(&mut f);
    }
    fn look(&self) -> Look {
        Look { theme: self.doc.theme.clone(), footer: self.doc.footer.clone(), size: (self.doc.width, self.doc.height) }
    }
    /// The bounds of several elements together: x0, y0, x1, y1.
    fn bounds<'a>(els: impl Iterator<Item = &'a Element>) -> Option<[f32; 4]> {
        els.map(|e| e.bounds()).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
    }
    pub fn toast(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.toast = Some((text.into(), ctx.input(|i| i.time)));
    }
    /// Turns the motion of the interface on or off.
    pub fn animate(&mut self, ctx: &egui::Context, on: bool) {
        self.settings.motion = Some(on);
        anim::set(ctx, on);
    }
    fn fail(&mut self, e: String) {
        self.dialog = Some(Dialog::Error(e));
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn go(&mut self, i: usize) {
        self.stop_edit();
        self.sel.clear();
        self.cur = i.min(self.doc.slides.len() - 1);
        self.scroll_to_cur = true;
        self.drag = None;
    }

    // ---------- undo ----------

    /// Call when finishing a frame. Nothing is recorded while the mouse is held, so that a
    /// drag is undone as a whole.
    pub fn commit(&mut self, time: f64, pointer_down: bool) {
        self.fix_state();
        if pointer_down {
            return;
        }
        let key = self.merge_now.take();
        if self.doc == self.committed.doc {
            self.committed.cur = self.cur;
            // Pictures may have been added without being used yet.
            self.committed.doc.media.clone_from(&self.doc.media);
            return;
        }
        for i in 0..self.doc.slides.len() {
            let s = &self.doc.slides[i];
            if s.anims.iter().any(|a| !s.has_target(a)) {
                self.doc.slide_mut(i).prune();
            }
        }
        let joined = matches!((key, self.merge), (Some(k), Some((m, t))) if k == m && time - t < 1.2);
        let old = std::mem::replace(&mut self.committed, Snapshot { doc: self.doc.clone(), cur: self.cur });
        if !joined || self.undo.is_empty() {
            self.undo.push(old);
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.merge = key.map(|k| (k, time));
        self.dirty = self.doc != self.saved;
    }

    fn step(&mut self, back: bool) {
        let from = if back { &mut self.undo } else { &mut self.redo };
        let Some(s) = from.pop() else { return };
        // Show the slide where the change happened.
        let cur = if back { self.committed.cur } else { s.cur };
        let old = std::mem::replace(&mut self.committed, s.clone());
        if back { self.redo.push(old) } else { self.undo.push(old) }
        self.doc = s.doc;
        self.cur = cur;
        self.committed.cur = cur;
        self.scroll_to_cur = true;
        self.merge = None;
        self.dirty = self.doc != self.saved;
        self.fix_state();
        if let Some(mut e) = self.edit.take() {
            if let Some(b) = self.el(e.id).and_then(|q| q.text(e.cell)) {
                (e.caret, e.anchor) = (textedit::clamp(b, e.caret), textedit::clamp(b, e.anchor));
                self.edit = Some(e);
            }
        }
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Drops references to slides and elements that no longer exist.
    fn fix_state(&mut self) {
        if self.doc.slides.is_empty() {
            let s = layouts::new_slide(&self.doc, Layout::Title);
            self.doc.slides.push(Arc::new(s));
        }
        self.cur = self.cur.min(self.doc.slides.len() - 1);
        let slide = self.doc.slides[self.cur].clone();
        self.sel.retain(|id| slide.el(*id).is_some());
        if let Some(e) = &mut self.edit {
            match slide.el(e.id).and_then(|q| q.text(e.cell)) {
                Some(b) => (e.caret, e.anchor) = (textedit::clamp(b, e.caret), textedit::clamp(b, e.anchor)),
                None => self.edit = None,
            }
        }
    }

    // ---------- files ----------

    fn replace_doc(&mut self, doc: Document, path: Option<PathBuf>) {
        self.stop_edit();
        self.committed = Snapshot { doc: doc.clone(), cur: 0 };
        self.saved = doc.clone();
        self.doc = doc;
        self.path = path;
        self.sel.clear();
        self.cur = 0;
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.zoom = None;
        self.pan = egui::Vec2::ZERO;
        self.flight = None;
        self.cards.clear();
        self.thumbs.clear();
        self.canvas = Default::default();
        self.sorter = false;
        // Pictures are cached by content, but start over so that memory is given back.
        self.r.restart();
        if let Some(r) = &self.recovery {
            r.clear();
        }
    }
    fn remember(&mut self, p: &Path) {
        self.settings.remember(p);
        self.save_settings();
    }
    fn save_settings(&self) {
        if self.persist {
            self.settings.save();
        }
    }
    pub fn open_path(&mut self, p: &Path) {
        match storage::load(p) {
            Ok(d) => {
                self.replace_doc(d, Some(p.into()));
                self.remember(p);
            }
            Err(e) => {
                self.settings.recent.retain(|r| r != p);
                self.fail(e);
            }
        }
    }
    pub fn save_to(&mut self, p: &Path) -> bool {
        match storage::save(p, &self.doc) {
            Ok(()) => {
                self.saved = self.doc.clone();
                self.dirty = false;
                self.path = Some(p.into());
                self.remember(p);
                if let Some(r) = &self.recovery {
                    r.clear();
                }
                true
            }
            Err(e) => {
                self.fail(e);
                false
            }
        }
    }
    fn file_stem(&self) -> String {
        match &self.path {
            Some(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
            None => {
                let t: String = self.doc.slides[0].title().chars().filter(|c| !"\\/:*?\"<>|\u{2028}".contains(*c)).take(60).collect();
                if t.trim().is_empty() { "Presentation".into() } else { t.trim().into() }
            }
        }
    }
    /// Runs `what`, first asking about unsaved changes.
    fn guarded(&mut self, ctx: &egui::Context, what: After) {
        self.stop_edit();
        self.commit(ctx.input(|i| i.time), false);
        if self.dirty { self.dialog = Some(Dialog::Unsaved(what)) } else { self.perform(ctx, what) }
    }
    fn perform(&mut self, ctx: &egui::Context, what: After) {
        match what {
            After::Close => {
                self.closing = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            After::New => self.replace_doc(Document::starter(), None),
            After::Open(Some(p)) => self.open_path(&p),
            After::Open(None) => self.pick_presentation(ctx),
        }
    }

    pub fn insert_slides_from(&mut self, other: &Document) {
        self.doc.media.extend(other.media.clone());
        let map: HashMap<Id, Id> = HashMap::new();
        let mut map = map;
        let mut added: Vec<Slide> = other
            .slides
            .iter()
            .map(|s| {
                let d = s.duplicate();
                map.insert(s.id, d.id);
                d
            })
            .collect();
        for e in added.iter_mut().flat_map(|s| &mut s.elements) {
            if let Some(Link::Slide(id)) = &mut e.link {
                *id = map.get(id).copied().unwrap_or(*id);
            }
        }
        let at = self.cur + 1;
        self.doc.slides.splice(at..at, added.into_iter().map(Arc::new));
        self.go(at);
    }

    // ---------- pictures ----------

    /// Stores a picture, converting formats PowerPoint can't show, and returns its key and size.
    pub fn import_image(&mut self, bytes: Vec<u8>) -> Option<(String, u32, u32)> {
        let img = crate::render::decode(&bytes)?;
        let ext = match image::guess_format(&bytes) {
            Ok(image::ImageFormat::Png) => "png",
            Ok(image::ImageFormat::Jpeg) => "jpg",
            Ok(image::ImageFormat::Gif) => "gif",
            _ => "",
        };
        let key = if ext.is_empty() {
            let mut out = std::io::Cursor::new(vec![]);
            img.write_to(&mut out, image::ImageFormat::Png).ok()?;
            self.doc.add_media(out.into_inner(), "png")
        } else {
            self.doc.add_media(bytes, ext)
        };
        Some((key, img.width(), img.height()))
    }
    pub fn insert_image(&mut self, bytes: Vec<u8>) -> bool {
        let Some((media, w, h)) = self.import_image(bytes) else { return false };
        let (dw, dh) = (self.doc.width, self.doc.height);
        // An empty content placeholder is the natural home for a picture.
        let slot = self.slide().elements.iter().find(|e| e.placeholder == Some(Placeholder::Body) && e.is_prompt()).map(|e| (e.id, [e.x, e.y, e.w, e.h]));
        let (bx, by, bw, bh) = slot.map_or((dw * 0.15, dh * 0.15, dw * 0.7, dh * 0.7), |s| (s.1[0], s.1[1], s.1[2], s.1[3]));
        let limit = if slot.is_some() { f32::MAX } else { 0.75 };
        let k = (bw / w as f32).min(bh / h as f32).min(limit);
        let (w, h) = (w as f32 * k, h as f32 * k);
        let e = Element::new(Kind::Picture(Picture { media, ..Default::default() }), bx + (bw - w) / 2.0, by + (bh - h) / 2.0, w, h);
        if let Some((id, _)) = slot {
            self.slide_mut().elements.retain(|e| e.id != id);
        }
        self.add(e);
        true
    }
    // ---------- elements ----------

    pub fn add(&mut self, e: Element) {
        self.stop_edit();
        self.sel = vec![e.id];
        self.tab = Tab::Format;
        self.slides_focused = false;
        self.slide_mut().elements.push(e);
    }
    /// Adds an element, using up an empty content placeholder if there is one.
    fn add_content(&mut self, kind: Kind, w: f32, h: f32) {
        let slot = self.slide().elements.iter().find(|e| e.placeholder == Some(Placeholder::Body) && e.is_prompt()).cloned();
        let mut e = Element::new(kind, (self.doc.width - w) / 2.0, (self.doc.height - h) / 2.0, w, h);
        if let Some(s) = slot {
            (e.x, e.y) = (s.x, s.y);
            let h = if matches!(e.kind, Kind::Table(_)) { h } else { s.h };
            e.set_size(s.w, h);
            self.slide_mut().elements.retain(|q| q.id != s.id);
        }
        self.add(e);
    }
    /// Extends a selection to whole groups.
    fn with_groups(&self, ids: &[Id]) -> Vec<Id> {
        let groups: Vec<Id> = self.slide().elements.iter().filter(|e| ids.contains(&e.id)).filter_map(|e| e.group).collect();
        self.slide().elements.iter().filter(|e| ids.contains(&e.id) || e.group.is_some_and(|g| groups.contains(&g))).map(|e| e.id).collect()
    }

    fn reorder(&mut self, cmd: Cmd) {
        let sel = self.sel.clone();
        let els = &mut self.slide_mut().elements;
        let on = |e: &Element| sel.contains(&e.id);
        match cmd {
            Cmd::Front | Cmd::Back => {
                let (a, b): (Vec<_>, Vec<_>) = els.drain(..).partition(|e| on(e) != (cmd == Cmd::Front));
                els.extend(a);
                els.extend(b);
            }
            Cmd::Forward => (0..els.len().saturating_sub(1)).rev().for_each(|i| {
                if on(&els[i]) && !on(&els[i + 1]) {
                    els.swap(i, i + 1);
                }
            }),
            _ => (1..els.len()).for_each(|i| {
                if on(&els[i]) && !on(&els[i - 1]) {
                    els.swap(i, i - 1);
                }
            }),
        }
    }

    /// Selected elements as units that move together: a group, or a single element.
    fn units(&self) -> Vec<(Vec<Id>, [f32; 4])> {
        let mut out: Vec<(Option<Id>, Vec<Id>)> = vec![];
        for e in self.selected().filter(|e| !e.locked) {
            match out.iter_mut().find(|u| e.group.is_some() && u.0 == e.group) {
                Some(u) => u.1.push(e.id),
                None => out.push((e.group, vec![e.id])),
            }
        }
        out.into_iter().filter_map(|(_, ids)| Some((ids.clone(), Self::bounds(self.selected().filter(|e| ids.contains(&e.id)))?))).collect()
    }
    fn shift(&mut self, ids: &[Id], dx: f32, dy: f32) {
        for e in self.slide_mut().elements.iter_mut().filter(|e| ids.contains(&e.id)) {
            e.x += dx;
            e.y += dy;
        }
    }
    fn align(&mut self, cmd: Cmd) {
        let units = self.units();
        // One object aligns to the slide, several align to each other.
        let area = if units.len() == 1 {
            [0.0, 0.0, self.doc.width, self.doc.height]
        } else {
            let Some(b) = Self::bounds(self.selected().filter(|e| !e.locked)) else { return };
            b
        };
        for (ids, b) in units {
            let (dx, dy) = match cmd {
                Cmd::AlignLeft => (area[0] - b[0], 0.0),
                Cmd::AlignRight => (area[2] - b[2], 0.0),
                Cmd::AlignCenter => ((area[0] + area[2] - b[0] - b[2]) / 2.0, 0.0),
                Cmd::AlignTop => (0.0, area[1] - b[1]),
                Cmd::AlignBottom => (0.0, area[3] - b[3]),
                _ => (0.0, (area[1] + area[3] - b[1] - b[3]) / 2.0),
            };
            self.shift(&ids, dx, dy);
        }
    }
    fn spread(&mut self, horizontal: bool) {
        let (a, b) = if horizontal { (0, 2) } else { (1, 3) };
        let mut units = self.units();
        if units.len() < 3 {
            return;
        }
        units.sort_by(|p, q| (p.1[a] + p.1[b]).total_cmp(&(q.1[a] + q.1[b])));
        let used: f32 = units.iter().map(|u| u.1[b] - u.1[a]).sum();
        let (lo, hi) = (units[0].1[a], units.iter().map(|u| u.1[b]).fold(f32::MIN, f32::max));
        let gap = (hi - lo - used) / (units.len() - 1) as f32;
        let mut at = lo;
        for (ids, q) in units {
            let d = at - q[a];
            self.shift(&ids, if horizontal { d } else { 0.0 }, if horizontal { 0.0 } else { d });
            at += q[b] - q[a] + gap;
        }
    }
    fn group(&mut self) {
        if self.sel.len() < 2 {
            return;
        }
        let (id, sel) = (new_id(), self.sel.clone());
        let els = &mut self.slide_mut().elements;
        // Members become neighbours, at the height of the topmost one.
        let top = els.iter().rposition(|e| sel.contains(&e.id)).unwrap();
        let above = els.len() - 1 - top;
        let (mut members, mut rest): (Vec<_>, Vec<_>) = els.drain(..).partition(|e| sel.contains(&e.id));
        members.iter_mut().for_each(|e| e.group = Some(id));
        let at = rest.len() - above;
        rest.splice(at..at, members);
        *els = rest;
    }

    // ---------- text formatting ----------

    /// Text bodies that formatting commands apply to when no text is being edited.
    fn format_targets(&mut self) -> Vec<&mut TextBody> {
        let sel = self.sel.clone();
        self.slide_mut().elements.iter_mut().filter(|e| sel.contains(&e.id)).flat_map(|e| e.texts_mut()).collect()
    }
    pub fn restyle(&mut self, f: impl Fn(&mut TextStyle)) {
        if let Some(mut e) = self.edit.take() {
            let (a, z) = e.range();
            let pending = e.style.clone();
            if let Some(b) = self.slide_mut().el_mut(e.id).and_then(|q| q.text_mut(e.cell)) {
                if a == z {
                    let mut s = pending.unwrap_or_else(|| textedit::style_at(b, a));
                    f(&mut s);
                    if b.paras[a.para].is_empty() {
                        b.paras[a.para].runs[0].style = s.clone();
                    }
                    e.style = Some(s);
                } else {
                    textedit::restyle(b, a, z, &f);
                }
            }
            self.edit = Some(e);
        } else {
            for b in self.format_targets() {
                b.each_style(&f);
            }
        }
    }
    pub fn repara(&mut self, f: impl Fn(&mut Para)) {
        if let Some(e) = self.edit.clone() {
            let (a, z) = e.range();
            if let Some(b) = self.slide_mut().el_mut(e.id).and_then(|q| q.text_mut(e.cell)) {
                b.paras[a.para..=z.para].iter_mut().for_each(f);
            }
        } else {
            for b in self.format_targets() {
                b.paras.iter_mut().for_each(&f);
            }
        }
    }
    /// Style and paragraph the format controls should show.
    pub fn current_text(&self) -> Option<(TextStyle, Para)> {
        if let Some(e) = &self.edit {
            let b = self.el(e.id)?.text(e.cell)?;
            let (a, z) = e.range();
            // In a selection, the first selected character counts.
            let at = if a == z { a } else { textedit::right(b, a) };
            let s = e.style.clone().unwrap_or_else(|| textedit::style_at(b, at));
            return Some((s, b.paras[a.para].clone()));
        }
        let b = self.selected().find_map(|e| e.texts().into_iter().next())?;
        Some((b.paras[0].runs[0].style.clone(), b.paras[0].clone()))
    }
    pub fn stop_edit(&mut self) {
        self.edit = None;
    }

    // ---------- clipboard ----------

    fn copy(&mut self, ctx: &egui::Context, cut: bool) {
        if let Some(e) = self.edit.clone() {
            let (a, z) = e.range();
            let Some(b) = self.el(e.id).and_then(|q| q.text(e.cell)).cloned() else { return };
            if a == z {
                return;
            }
            self.clip_paras = textedit::slice(&b, a, z);
            self.clip_text = textedit::slice_text(&b, a, z).replace('\u{2028}', "\n");
            (self.clip, self.clip_slide) = (vec![], None);
            if cut {
                self.type_text("");
            }
        } else if self.slides_focused || self.sel.is_empty() {
            if !self.slides_focused {
                return;
            }
            self.clip_slide = Some(self.slide().clone());
            self.clip_text = format!("Slide: {}", self.slide().title());
            (self.clip, self.clip_paras) = (vec![], vec![]);
            if cut {
                self.delete_slide();
            }
        } else {
            self.clip = self.selected().cloned().collect();
            let text = self.clip.iter().map(|e| e.plain()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
            self.clip_text = if text.is_empty() { format!("{} object(s) from HexaSlides", self.clip.len()) } else { text };
            (self.clip_slide, self.clip_paras) = (None, vec![]);
            if cut {
                self.delete();
            }
        }
        self.clip_media = self.doc.media.clone();
        ctx.copy_text(self.clip_text.clone());
    }

    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n");
        let ours = text == self.clip_text;
        if self.edit.is_some() {
            if ours && !self.clip_paras.is_empty() {
                self.type_text("");
                let paras = self.clip_paras.clone();
                let mut e = self.edit.take().unwrap();
                if let Some(b) = self.slide_mut().el_mut(e.id).and_then(|q| q.text_mut(e.cell)) {
                    e.caret = textedit::insert_paras(b, e.caret, &paras);
                    e.anchor = e.caret;
                }
                self.edit = Some(e);
                self.fit_text();
            } else {
                self.type_text(&text);
            }
            self.merge_now = None;
            return;
        }
        if ours {
            self.doc.media.extend(self.clip_media.clone());
        }
        if ours && !self.clip.is_empty() {
            let mut els = self.clip.clone();
            refresh_ids(&mut els);
            // Pasting beside the original would hide the copy, so move it a little.
            let taken = |e: &Element, s: &Slide| s.elements.iter().any(|q| (q.x - e.x).abs() < 1.0 && (q.y - e.y).abs() < 1.0);
            while els.iter().any(|e| taken(e, self.slide())) && els[0].x < self.doc.width {
                els.iter_mut().for_each(|e| (e.x, e.y) = (e.x + 14.0, e.y + 14.0));
            }
            self.sel = els.iter().map(|e| e.id).collect();
            self.slide_mut().elements.extend(els);
        } else if let Some(s) = self.clip_slide.clone().filter(|_| ours) {
            self.doc.slides.insert(self.cur + 1, Arc::new(s.duplicate()));
            self.go(self.cur + 1);
        } else if !text.trim().is_empty() {
            let mut e = Element::text_box("", TextStyle::default(), self.doc.width * 0.2, self.doc.height * 0.3, self.doc.width * 0.6, 40.0);
            let b = e.text_mut(None).unwrap();
            textedit::insert(b, Pos::default(), text.trim_end(), &TextStyle::default());
            self.add(e);
            self.fit_text();
        }
    }
    pub fn paste_image(&mut self, img: &egui::ColorImage) {
        let [w, h] = img.resolution();
        let px: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
        let mut out = std::io::Cursor::new(vec![]);
        if let Some(i) = image::RgbaImage::from_raw(w as u32, h as u32, px) {
            if i.write_to(&mut out, image::ImageFormat::Png).is_ok() {
                self.insert_image(out.into_inner());
            }
        }
    }

    pub fn delete(&mut self) {
        let sel = std::mem::take(&mut self.sel);
        let (doc, cur) = (&mut self.doc, self.cur);
        let blank = layouts::placeholders(doc, doc.slides[cur].layout);
        doc.slide_mut(cur).elements.retain_mut(|e| {
            if !sel.contains(&e.id) || e.locked {
                return true;
            }
            // A filled placeholder is emptied first; deleting it again removes it.
            if e.is_prompt() || e.placeholder.is_none() {
                return false;
            }
            match blank.iter().find(|b| b.placeholder == e.placeholder) {
                Some(b) => {
                    e.kind = b.kind.clone();
                    true
                }
                None => false,
            }
        });
    }
    fn delete_slide(&mut self) {
        self.doc.slides.remove(self.cur);
        let cur = self.cur;
        self.fix_state();
        self.go(cur);
    }
    pub fn new_slide(&mut self, layout: Layout) {
        let s = layouts::new_slide(&self.doc, layout);
        let at = self.cur + 1;
        self.doc.slides.insert(at, Arc::new(s));
        self.go(at);
        self.slides_focused = false;
    }
    fn move_slide(&mut self, from: usize, to: usize) {
        let s = self.doc.slides.remove(from);
        let to = to.min(self.doc.slides.len());
        self.doc.slides.insert(to, s);
        self.cur = to;
        self.scroll_to_cur = true;
    }

    // ---------- find ----------

    /// All matches in reading order: slide, element, cell, start, end.
    #[allow(clippy::type_complexity)]
    fn matches(&self) -> Vec<(usize, Id, Option<(usize, usize)>, Pos, Pos)> {
        let mut out = vec![];
        for (i, s) in self.doc.slides.iter().enumerate() {
            for e in &s.elements {
                let cells: Vec<Option<(usize, usize)>> = match &e.kind {
                    Kind::Table(t) => (0..t.rows.len()).flat_map(|r| (0..t.cols.len()).map(move |c| Some((r, c)))).collect(),
                    _ => vec![None],
                };
                for c in cells {
                    if let Some(b) = e.text(c) {
                        out.extend(textedit::find(b, &self.find.needle, self.find.case).into_iter().map(|(a, z)| (i, e.id, c, a, z)));
                    }
                }
            }
        }
        out
    }
    pub fn find_next(&mut self, back: bool) -> bool {
        let all = self.matches();
        self.find.note = match all.len() {
            0 => "Not found".into(),
            1 => "1 match".into(),
            n => format!("{n} matches"),
        };
        if all.is_empty() {
            return false;
        }
        let order = |i: usize, id: Id| self.doc.slides[i].elements.iter().position(|e| e.id == id).unwrap_or(0);
        let here = match &self.edit {
            Some(e) => (self.cur, order(self.cur, e.id), e.cell, e.range().0),
            None if back => (self.cur, usize::MAX, None, Pos::default()),
            None => (self.cur, 0, None, Pos::default()),
        };
        let key = |m: &(usize, Id, Option<(usize, usize)>, Pos, Pos)| (m.0, order(m.0, m.1), m.2, m.3);
        let editing = self.edit.as_ref().is_some_and(|e| e.caret != e.anchor);
        let hit = if back {
            all.iter().rev().find(|m| key(m) < here).or(all.last())
        } else {
            all.iter().find(|m| if editing { key(m) > here } else { key(m) >= here }).or(all.first())
        };
        let m = *hit.unwrap();
        if m.0 != self.cur {
            self.go(m.0);
        }
        self.sorter = false;
        self.sel = vec![m.1];
        self.edit = Some(TextEdit { id: m.1, cell: m.2, caret: m.4, anchor: m.3, ..Default::default() });
        true
    }
    pub fn replace(&mut self, all: bool) -> usize {
        if all {
            let mut hits = self.matches();
            // From the back, so that earlier positions stay valid.
            hits.reverse();
            for (i, id, cell, a, z) in &hits {
                let with = self.find.with.clone();
                if let Some(b) = self.doc.slide_mut(*i).el_mut(*id).and_then(|e| e.text_mut(*cell)) {
                    let s = textedit::style_at(b, textedit::right(b, *a));
                    textedit::delete(b, *a, *z);
                    textedit::insert(b, *a, &with, &s);
                }
            }
            self.find.note = format!("{} replaced", hits.len());
            return hits.len();
        }
        let current = self.edit.as_ref().is_some_and(|e| {
            let (a, z) = e.range();
            self.matches().iter().any(|m| m.0 == self.cur && m.1 == e.id && m.2 == e.cell && m.3 == a && m.4 == z)
        });
        if current {
            let with = self.find.with.clone();
            self.type_text(&with);
            self.merge_now = None;
        }
        self.find_next(false);
        current as usize
    }

    // ---------- commands ----------

    pub fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        use Cmd::*;
        if matches!(cmd, ZoomIn | ZoomOut | ZoomFit | Zoom100) {
            self.fly(ctx);
        }
        match cmd {
            New => self.guarded(ctx, After::New),
            Open => self.guarded(ctx, After::Open(None)),
            Quit => self.guarded(ctx, After::Close),
            Save | SaveAs => {
                if self.save(cmd == SaveAs) {
                    self.toast(ctx, "Saved");
                }
            }
            ExportPdf => self.export_pdf(ctx),
            ExportPng => self.export_png(ctx),
            InsertSlides => self.pick_slides(ctx),
            Undo => self.step(true),
            Redo => self.step(false),
            Cut | Copy => self.copy(ctx, cmd == Cut),
            Paste => self.request_paste(ctx),
            Duplicate if self.slides_focused || (self.sel.is_empty() && self.edit.is_none()) => self.run(DuplicateSlide, ctx),
            Duplicate => {
                let mut els: Vec<Element> = self.selected().cloned().collect();
                refresh_ids(&mut els);
                els.iter_mut().for_each(|e| (e.x, e.y) = (e.x + 14.0, e.y + 14.0));
                self.stop_edit();
                self.sel = els.iter().map(|e| e.id).collect();
                self.slide_mut().elements.extend(els);
            }
            Delete => {
                if self.edit.is_some() {
                    self.type_text("");
                } else if self.slides_focused {
                    self.delete_slide();
                    self.slides_focused = true;
                } else {
                    self.delete();
                }
            }
            SelectAll => {
                if let Some(e) = &mut self.edit {
                    let id = (e.id, e.cell);
                    if let Some(b) = self.doc.slides[self.cur].el(id.0).and_then(|q| q.text(id.1)) {
                        (e.anchor, e.caret) = (Pos::default(), textedit::end(b));
                    }
                } else {
                    self.sel = self.slide().elements.iter().filter(|e| !e.locked).map(|e| e.id).collect();
                }
            }
            Find => {
                self.find.open = true;
                self.find.focus = true;
            }
            NewSlide => {
                let l = if self.slide().layout == Layout::Title { Layout::Content } else { self.slide().layout };
                self.new_slide(l);
            }
            DuplicateSlide => {
                let s = self.slide().duplicate();
                self.doc.slides.insert(self.cur + 1, Arc::new(s));
                let f = self.slides_focused;
                self.go(self.cur + 1);
                self.slides_focused = f;
            }
            DeleteSlide => self.delete_slide(),
            HideSlide => self.slide_mut().hidden ^= true,
            SlideUp if self.cur > 0 => self.move_slide(self.cur, self.cur - 1),
            SlideDown if self.cur + 1 < self.doc.slides.len() => self.move_slide(self.cur, self.cur + 1),
            SlideUp | SlideDown => {}
            Group => self.group(),
            Ungroup => self.each_selected(|e| e.group = None),
            Front | Forward | Backward | Back => self.reorder(cmd),
            Lock => {
                let on = self.selected().any(|e| !e.locked);
                self.each_selected(|e| e.locked = on);
            }
            AlignLeft | AlignCenter | AlignRight | AlignTop | AlignMiddle | AlignBottom => self.align(cmd),
            SpreadH | SpreadV => self.spread(cmd == SpreadH),
            Bold | Italic | Underline | Strike | Super | Sub => {
                let Some((s, _)) = self.current_text() else { return };
                self.restyle(|t| match cmd {
                    Bold => t.bold = !s.bold,
                    Italic => t.italic = !s.italic,
                    Underline => t.underline = !s.underline,
                    Strike => t.strike = !s.strike,
                    Super => t.script = if s.script == 1 { 0 } else { 1 },
                    _ => t.script = if s.script == -1 { 0 } else { -1 },
                });
                self.fit_text();
            }
            Bigger | Smaller => {
                self.restyle(|t| t.size = next_size(t.size, cmd == Bigger));
                self.fit_text();
            }
            ClearFormat => {
                self.restyle(|t| {
                    *t = TextStyle { font: if t.font == Font::Heading { Font::Heading } else { Font::Body }, size: t.size, color: t.color, ..Default::default() }
                });
                self.fit_text();
            }
            TextLeft | TextCenter | TextRight | TextJustify => {
                let a = match cmd {
                    TextLeft => Align::Left,
                    TextCenter => Align::Center,
                    TextRight => Align::Right,
                    _ => Align::Justify,
                };
                self.repara(|p| p.align = a);
            }
            Bullets | Numbers => {
                let Some((_, p)) = self.current_text() else { return };
                let on = match p.list {
                    List::Bullet(_) => cmd != Bullets,
                    List::Number => cmd != Numbers,
                    List::None => true,
                };
                let l = if !on { List::None } else if cmd == Bullets { List::Bullet("•".into()) } else { List::Number };
                self.repara(|p| p.list = l.clone());
                self.fit_text();
            }
            Indent => self.repara(|p| p.level = (p.level + 1).min(8)),
            Outdent => self.repara(|p| p.level = p.level.saturating_sub(1)),
            CopyStyle => {
                let shape = self.selected().find_map(|e| e.as_shape()).map(|s| (s.fill.clone(), s.stroke.clone()));
                self.style_clip = Some((self.current_text().map(|t| t.0), shape));
                self.toast(ctx, "Formatting copied");
            }
            PasteStyle => {
                if let Some((text, shape)) = self.style_clip.clone() {
                    if let Some(t) = text {
                        self.restyle(|s| *s = t.clone());
                    }
                    if let Some((f, l)) = shape.filter(|_| self.edit.is_none()) {
                        self.each_selected(|e| {
                            if let Kind::Shape(s) = &mut e.kind {
                                (s.fill, s.stroke) = (f.clone(), l.clone());
                            }
                        });
                    }
                }
            }
            ZoomIn => self.zoom_by(1.2),
            ZoomOut => self.zoom_by(1.0 / 1.2),
            ZoomFit => (self.zoom, self.pan) = (None, egui::Vec2::ZERO),
            Zoom100 => self.zoom = Some(96.0 / 72.0),
            PlayStart => self.start_show(ctx, 0, false),
            PlayHere => self.start_show(ctx, self.cur, false),
            Rehearse => self.start_show(ctx, self.cur, true),
            Sorter => {
                self.stop_edit();
                self.sorter ^= true;
                self.slides_focused = self.sorter;
            }
            Shortcuts => self.dialog = Some(Dialog::Shortcuts),
            About => self.dialog = Some(Dialog::About),
            InsertImage => {
                if let Some(b) = self.pick_image(ctx, None, true) {
                    self.insert_or_fail(b);
                }
            }
            InsertTable => self.insert_table(3, 3),
            Footnote => self.footnote(),
            InsertChart => self.insert_chart(ChartKind::Column),
        }
    }
    pub fn insert_table(&mut self, rows: usize, cols: usize) {
        let (w, h) = (self.doc.width * 0.7, rows as f32 * 34.0);
        self.add_content(Kind::Table(Table::new(rows, cols, w, h)), w, h);
    }
    /// The text that a footnote would belong to, and the place in it.
    pub fn footnote_place(&self) -> Option<(Id, Option<(usize, usize)>, Pos)> {
        if let Some(e) = &self.edit {
            return (self.el(e.id)?.name != FOOTNOTES).then_some((e.id, e.cell, e.range().1));
        }
        let mut sel = self.selected();
        let e = sel.next().filter(|e| e.name != FOOTNOTES && !e.locked)?;
        let b = e.text(None).filter(|b| !b.is_empty() && sel.next().is_none())?;
        Some((e.id, None, textedit::end(b)))
    }
    /// Puts a small number behind the text and starts the note with that number at the foot of the slide.
    fn footnote(&mut self) {
        let Some((id, cell, at)) = self.footnote_place() else { return };
        let (w, h, tall) = (self.doc.width, self.doc.height, self.doc.height / 540.0);
        let small = TextStyle { size: (12.0 * tall * 2.0).round() / 2.0, ..Default::default() };
        let raised = TextStyle { script: 1, ..small.clone() };
        let slide = self.slide_mut();
        let list = slide.elements.iter().find(|e| e.name == FOOTNOTES).map(|e| e.id).unwrap_or_else(|| {
            let mut e = Element::text_box("", small.clone(), w * 0.05, h - 58.0 * tall, w * 0.75, 20.0 * tall);
            // It stands on its lower edge and grows upwards.
            if let Some(b) = e.text_mut(None) { b.anchor = Anchor::Bottom }
            e.name = FOOTNOTES.into();
            slide.elements.push(e);
            slide.elements.last().unwrap().id
        });
        let Some(b) = slide.el_mut(list).and_then(|e| e.text_mut(None)) else { return };
        let number = |p: &Para| p.text().chars().take_while(char::is_ascii_digit).collect::<String>().parse::<usize>().unwrap_or(0);
        let n = b.paras.iter().map(number).max().unwrap_or(0) + 1;
        let mut end = textedit::end(b);
        if !b.is_empty() {
            end = textedit::insert(b, end, "\n", &small);
        }
        end = textedit::insert(b, end, &n.to_string(), &raised);
        textedit::insert(b, end, " ", &small);
        if let Some(b) = slide.el_mut(id).and_then(|e| e.text_mut(cell)) {
            let style = TextStyle { script: 1, ..textedit::style_at(b, at) };
            textedit::insert(b, at, &n.to_string(), &style);
        }
        self.sel = vec![id];
        self.fit_text();
        self.begin_edit(list, None, None);
        self.fit_text();
    }
    pub fn insert_chart(&mut self, kind: ChartKind) {
        let (w, h) = (self.doc.width * 0.55, self.doc.height * 0.6);
        self.add_content(Kind::Chart(Chart { kind, ..Default::default() }), w, h);
    }

    /// Keyboard shortcuts that work everywhere, then those that depend on the focus.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        use Cmd::*;
        const C: Modifiers = Modifiers::COMMAND;
        const CS: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        const CA: Modifiers = Modifiers::COMMAND.plus(Modifiers::ALT);
        const N: Modifiers = Modifiers::NONE;
        let typing = self.typing_elsewhere(ctx);
        if widgets::mac() {
            // Function keys are awkward to reach on a Mac.
            if ctx.input_mut(|i| i.consume_key(CS, Key::Enter)) {
                self.run(PlayStart, ctx);
            } else if ctx.input_mut(|i| i.consume_key(C, Key::Enter)) {
                self.run(PlayHere, ctx);
            }
        }
        // Shift variants come first because plain ones also match with Shift held.
        let global = [
            (CA, Key::F, Footnote), (CS, Key::S, SaveAs), (C, Key::S, Save), (C, Key::N, New), (C, Key::O, Open), (CS, Key::E, ExportPdf),
            (C, Key::F, Find), (C, Key::H, Find), (C, Key::M, NewSlide), (C, Key::Q, Quit),
            (Modifiers::SHIFT, Key::F5, PlayHere), (N, Key::F5, PlayStart), (N, Key::F1, Shortcuts),
            (C, Key::Plus, ZoomIn), (C, Key::Equals, ZoomIn), (C, Key::Minus, ZoomOut), (C, Key::Num0, ZoomFit), (C, Key::Num1, Zoom100),
        ];
        let local = [
            (CS, Key::Z, Redo), (C, Key::Z, Undo), (C, Key::Y, Redo), (C, Key::D, Duplicate), (C, Key::A, SelectAll),
            (CS, Key::G, Ungroup), (C, Key::G, Group),
            (CS, Key::CloseBracket, Front), (C, Key::CloseBracket, Forward), (CS, Key::OpenBracket, Back), (C, Key::OpenBracket, Backward),
            (C, Key::B, Bold), (C, Key::I, Italic), (C, Key::U, Underline), (C, Key::L, TextLeft), (C, Key::E, TextCenter), (C, Key::R, TextRight), (C, Key::J, TextJustify),
            (CS, Key::Period, Bigger), (CS, Key::Comma, Smaller), (C, Key::Period, Super), (C, Key::Comma, Sub),
            (C, Key::Space, ClearFormat), (CA, Key::C, CopyStyle), (CA, Key::V, PasteStyle), (CS, Key::L, Bullets),
        ];
        let mut cmds: Vec<Cmd> = vec![];
        ctx.input_mut(|i| {
            let mut take = |m: Modifiers, k: Key, c: Cmd| {
                if i.consume_key(m, k) {
                    cmds.push(c);
                }
            };
            global.iter().for_each(|(m, k, c)| take(*m, *k, *c));
            if !typing {
                local.iter().for_each(|(m, k, c)| take(*m, *k, *c));
            }
        });
        for c in cmds {
            self.run(c, ctx);
        }
        if typing {
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            match e {
                egui::Event::Copy => self.run(Copy, ctx),
                egui::Event::Cut => self.run(Cut, ctx),
                egui::Event::Paste(t) => self.paste(&t),
                egui::Event::PasteImage(i) => self.paste_image(&i),
                _ => {}
            }
        }
    }
    /// Whether a text field of the interface, rather than the slide, has the keyboard.
    fn typing_elsewhere(&self, ctx: &egui::Context) -> bool {
        self.dialog.is_some() || ctx.memory(|m| m.focused().is_some_and(|f| f != canvas::id()))
    }

    fn autosave(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if self.dirty && now - self.last_autosave > 30.0 {
            self.last_autosave = now;
            if let Some(r) = &self.recovery {
                r.write(&self.doc);
            }
        }
        if self.dirty && self.recovery.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_secs(31));
        }
    }

    fn window_title(&mut self, ctx: &egui::Context) {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map_or("Untitled".into(), |n| n.to_string_lossy().into_owned());
        let t = format!("{}{name} - HexaSlides", if self.dirty { "• " } else { "" });
        #[cfg(target_arch = "wasm32")]
        crate::web::unsaved(self.dirty);
        if t != self.title {
            #[cfg(target_arch = "wasm32")]
            crate::web::set_title(&t);
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }
}

/// The next step in the usual list of font sizes.
fn next_size(s: f32, up: bool) -> f32 {
    const S: [f32; 21] = [6., 7., 8., 9., 10., 11., 12., 14., 16., 18., 20., 24., 28., 32., 36., 40., 44., 54., 66., 80., 96.];
    if up {
        S.into_iter().find(|v| *v > s + 0.01).unwrap_or(s + 12.0)
    } else if s > 96.0 {
        (s - 12.0).max(96.0)
    } else {
        S.into_iter().rev().find(|v| *v < s - 0.01).unwrap_or((s - 1.0).max(1.0))
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.r.tidy();
        let ctx = ui.ctx().clone();
        #[cfg(target_arch = "wasm32")]
        let _ = frame;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(w) = frame.winit_window() {
            // Monitors other than the one this window is on.
            let here = w.current_monitor();
            self.monitors = w.available_monitors().enumerate().filter(|(_, m)| Some(m) != here.as_ref()).map(|(i, _)| i).collect();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            self.stop_edit();
            self.commit(ctx.input(|i| i.time), false);
            if self.dirty {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.show = None;
                self.dialog = Some(Dialog::Unsaved(After::Close));
            }
        }
        if std::mem::take(&mut self.show_at_start) && self.dialog.is_none() {
            self.start_show(&ctx, 0, false);
        }
        if self.show.is_some() {
            self.show_frame(ui);
            return;
        }
        hexa_ui::follow_touch(&ctx);
        self.fingers = hexa_ui::touched(&ctx);
        // On a phone, Escape and the back button close what covers the slide.
        if hexa_ui::narrow(&ctx) && self.page != Page::Slide && self.edit.is_none() && self.dialog.is_none() && !egui::Popup::is_any_open(&ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            self.page = Page::Slide;
        }
        #[cfg(target_arch = "wasm32")]
        crate::web::can_go_back(self.dialog.is_some() || self.edit.is_some() || !self.sel.is_empty() || (hexa_ui::narrow(&ctx) && self.page != Page::Slide) || egui::Popup::is_any_open(&ctx));
        self.incoming_files(&ctx);
        self.shortcuts(&ctx);
        self.panels(ui);
        self.dialogs(&ctx);
        self.commit(ctx.input(|i| i.time), ctx.input(|i| i.pointer.any_down()));
        self.window_title(&ctx);
        self.autosave(&ctx);
    }
    fn on_exit(&mut self, #[cfg(target_arch = "wasm32")] _: Option<&eframe::glow::Context>) {
        self.save_settings();
        // The system can end the program without asking, for example when it shuts down.
        match self.recovery.take() {
            Some(r) if self.dirty && !self.closing => r.leave(&self.doc),
            // Dropping it marks a clean exit.
            r => drop(r),
        }
    }
}
