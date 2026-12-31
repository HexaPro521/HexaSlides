//! The document model. Every length is in points; a 16:9 slide is 960 x 540.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub type Id = u64;
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
pub fn new_id() -> Id {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}
/// Make sure ids handed out from now on are larger than `id`.
pub fn reserve_id(id: Id) {
    NEXT_ID.fetch_max(id + 1, Ordering::Relaxed);
}

// ---------- colour ----------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ColorBase {
    /// Index into `Theme::colors`.
    Theme(u8),
    Rgb(u8, u8, u8),
}

pub const BG: u8 = 0;
pub const TX: u8 = 1;
pub const BG2: u8 = 2;
pub const TX2: u8 = 3;
pub const ACCENT: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub base: ColorBase,
    pub alpha: f32,
    /// -1 (black) ..= 1 (white), applied on top of the base colour.
    #[serde(default)]
    pub shade: f32,
}

impl Color {
    pub const fn theme(i: u8) -> Self {
        Self { base: ColorBase::Theme(i), alpha: 1.0, shade: 0.0 }
    }
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { base: ColorBase::Rgb(r, g, b), alpha: 1.0, shade: 0.0 }
    }
    pub const fn shade(mut self, s: f32) -> Self {
        self.shade = s;
        self
    }
    pub const fn alpha(mut self, a: f32) -> Self {
        self.alpha = a;
        self
    }
    /// Resolved straight-alpha RGBA in 0..=1.
    pub fn resolve(&self, theme: &Theme) -> [f32; 4] {
        let c = match self.base {
            ColorBase::Theme(i) => theme.colors[(i as usize).min(9)],
            ColorBase::Rgb(r, g, b) => [r, g, b],
        };
        let [r, g, b] = c.map(|v| v as f32 / 255.0);
        let [r, g, b] = if self.shade == 0.0 { [r, g, b] } else { relight([r, g, b], self.shade) };
        [r, g, b, self.alpha.clamp(0.0, 1.0)]
    }
    pub fn resolve_u8(&self, theme: &Theme) -> [u8; 4] {
        self.resolve(theme).map(|v| (v * 255.0).round() as u8)
    }
}

/// Changes the lightness in HSL, like PowerPoint's lighter and darker theme colours.
fn relight([r, g, b]: [f32; 3], shade: f32) -> [f32; 3] {
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((hi + lo) / 2.0, hi - lo);
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let l2 = if shade > 0.0 { l + (1.0 - l) * shade } else { l * (1.0 + shade) };
    let chroma = s * (1.0 - (2.0 * l2 - 1.0).abs());
    // Hue survives as each channel's distance from the middle.
    [r, g, b].map(|v| if d == 0.0 { l2 } else { l2 + (v - l) / d * chroma }.clamp(0.0, 1.0))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    /// background, text, background 2, text 2, accent 1..6
    pub colors: [[u8; 3]; 10],
    pub heading: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Fill {
    #[default]
    None,
    Solid(Color),
    Gradient { stops: Vec<(f32, Color)>, angle: f32, radial: bool },
    Picture(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Dash {
    #[default]
    Solid,
    Dash,
    Dot,
    DashDot,
    LongDash,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Head {
    #[default]
    None,
    Triangle,
    Open,
    Circle,
    Diamond,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stroke {
    pub color: Option<Color>,
    pub width: f32,
    pub dash: Dash,
    pub start: Head,
    pub end: Head,
}
impl Default for Stroke {
    fn default() -> Self {
        Self { color: None, width: 1.0, dash: Dash::Solid, start: Head::None, end: Head::None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shadow {
    pub color: Color,
    pub blur: f32,
    pub dist: f32,
    pub angle: f32,
}
impl Default for Shadow {
    fn default() -> Self {
        Self { color: Color::rgb(0, 0, 0).alpha(0.35), blur: 8.0, dist: 4.0, angle: 90.0 }
    }
}

// ---------- text ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Font {
    Heading,
    #[default]
    Body,
    Named(String),
}
impl Font {
    pub fn resolve<'a>(&'a self, t: &'a Theme) -> &'a str {
        match self {
            Font::Heading => &t.heading,
            Font::Body => &t.body,
            Font::Named(n) => n,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    pub font: Font,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub color: Color,
    pub highlight: Option<Color>,
    /// 0 normal, 1 superscript, -1 subscript
    pub script: i8,
}
impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: Font::Body,
            size: 18.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            color: Color::theme(TX),
            highlight: None,
            script: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Run {
    pub text: String,
    pub style: TextStyle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Anchor {
    #[default]
    Top,
    Middle,
    Bottom,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum List {
    #[default]
    None,
    Bullet(String),
    Number,
}

/// A paragraph. It always holds at least one run; an empty run keeps the style of empty lines.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Para {
    pub runs: Vec<Run>,
    pub align: Align,
    pub list: List,
    pub level: u8,
    pub line: f32,
    pub before: f32,
    pub after: f32,
}
impl Default for Para {
    fn default() -> Self {
        Self {
            runs: vec![Run::default()],
            align: Align::Left,
            list: List::None,
            level: 0,
            line: 1.0,
            before: 0.0,
            after: 0.0,
        }
    }
}
impl Para {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
    pub fn len(&self) -> usize {
        self.runs.iter().map(|r| r.text.chars().count()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.runs.iter().all(|r| r.text.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextBody {
    pub paras: Vec<Para>,
    pub anchor: Anchor,
    /// left, top, right, bottom
    pub inset: [f32; 4],
    /// Shrink the text when it overflows its box.
    pub shrink: bool,
}
impl Default for TextBody {
    fn default() -> Self {
        Self {
            paras: vec![Para::default()],
            anchor: Anchor::Top,
            inset: [7.2, 3.6, 7.2, 3.6],
            shrink: false,
        }
    }
}
impl TextBody {
    pub fn new(text: &str, style: TextStyle, align: Align, anchor: Anchor) -> Self {
        let paras = text
            .split('\n')
            .map(|t| Para {
                runs: vec![Run { text: t.into(), style: style.clone() }],
                align,
                ..Default::default()
            })
            .collect();
        Self { paras, anchor, ..Default::default() }
    }
    pub fn plain(&self) -> String {
        self.paras.iter().map(Para::text).collect::<Vec<_>>().join("\n")
    }
    pub fn is_empty(&self) -> bool {
        self.paras.iter().all(Para::is_empty)
    }
    pub fn each_style(&mut self, mut f: impl FnMut(&mut TextStyle)) {
        for r in self.paras.iter_mut().flat_map(|p| &mut p.runs) {
            f(&mut r.style);
        }
    }
}

// ---------- elements ----------

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum PathCmd {
    M(f32, f32),
    L(f32, f32),
    C(f32, f32, f32, f32, f32, f32),
    Z,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Geom {
    #[default]
    Rect,
    Round,
    Ellipse,
    Triangle,
    RightTriangle,
    Diamond,
    Parallelogram,
    Trapezoid,
    Pentagon,
    Hexagon,
    Octagon,
    Star5,
    Star8,
    Plus,
    ArrowRight,
    ArrowLeft,
    ArrowUp,
    ArrowDown,
    ArrowLeftRight,
    Chevron,
    HomePlate,
    Callout,
    Heart,
    Cloud,
    Donut,
    Arc,
    Cylinder,
    Frame,
    Lightning,
    Line,
    /// Coordinates are fractions of the element's box.
    Custom(Vec<PathCmd>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Shape {
    pub geom: Geom,
    /// Shape-specific proportion (corner radius, arrow neck...); `None` uses the default.
    pub adj: Option<f32>,
    pub fill: Fill,
    pub stroke: Stroke,
    pub text: TextBody,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Picture {
    pub media: String,
    /// Fractions cut from left, top, right, bottom.
    pub crop: [f32; 4],
    pub geom: Geom,
    pub adj: Option<f32>,
    pub stroke: Stroke,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cell {
    pub text: TextBody,
    /// `None` falls back to the table's style.
    pub fill: Option<Fill>,
    /// Column and row span. (0, 0) marks a cell covered by a merged neighbour.
    pub span: (usize, usize),
}
impl Default for Cell {
    fn default() -> Self {
        let mut text = TextBody { anchor: Anchor::Middle, ..Default::default() };
        text.each_style(|s| s.size = 16.0);
        Self { text, fill: None, span: (1, 1) }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Table {
    pub cols: Vec<f32>,
    pub rows: Vec<f32>,
    pub cells: Vec<Vec<Cell>>,
    pub header: bool,
    pub banded: bool,
    pub accent: Color,
    pub border: Stroke,
}
impl Default for Table {
    fn default() -> Self {
        Self::new(3, 3, 480.0, 108.0)
    }
}
impl Table {
    pub fn new(rows: usize, cols: usize, w: f32, h: f32) -> Self {
        let mut cells = vec![vec![Cell::default(); cols]; rows];
        for c in &mut cells[0] {
            c.text.each_style(|s| {
                s.bold = true;
                s.color = Color::theme(BG);
            });
        }
        Self {
            cols: vec![w / cols as f32; cols],
            rows: vec![h / rows as f32; rows],
            cells,
            header: true,
            banded: true,
            accent: Color::theme(ACCENT),
            border: Stroke { color: Some(Color::theme(BG)), width: 1.0, ..Default::default() },
        }
    }
    pub fn cell_fill(&self, r: usize, c: usize) -> Fill {
        if let Some(f) = &self.cells[r][c].fill {
            return f.clone();
        }
        if self.header && r == 0 {
            Fill::Solid(self.accent)
        } else if self.banded {
            let odd = (r + self.header as usize) % 2 == 1;
            Fill::Solid(self.accent.alpha(if odd { 0.10 } else { 0.22 }))
        } else {
            Fill::None
        }
    }
    pub fn insert_row(&mut self, at: usize) {
        let src = at.saturating_sub(1).max(self.header as usize).min(self.rows.len() - 1);
        let row = self.cells[src].iter().map(|c| c.blank()).collect();
        self.unmerge();
        self.cells.insert(at, row);
        self.rows.insert(at, self.rows[src]);
    }
    /// Adds a column, squeezing the others so that the table keeps its width.
    pub fn insert_col(&mut self, at: usize) {
        let total: f32 = self.cols.iter().sum();
        let src = at.saturating_sub(1);
        self.unmerge();
        for row in &mut self.cells {
            let c = row[src].blank();
            row.insert(at, c);
        }
        self.cols.insert(at, self.cols[src]);
        let k = total / self.cols.iter().sum::<f32>();
        self.cols.iter_mut().for_each(|c| *c *= k);
    }
    pub fn remove_row(&mut self, r: usize) {
        if self.rows.len() > 1 {
            self.unmerge();
            self.rows.remove(r);
            self.cells.remove(r);
        }
    }
    pub fn remove_col(&mut self, c: usize) {
        if self.cols.len() > 1 {
            self.unmerge();
            self.cols.remove(c);
            self.cells.iter_mut().for_each(|r| drop(r.remove(c)));
        }
    }
    pub fn unmerge(&mut self) {
        self.cells.iter_mut().flatten().for_each(|c| c.span = (1, 1));
    }
    /// Sets a cell's span, hiding the cells it covers and bringing back those it no longer does.
    pub fn set_span(&mut self, r: usize, c: usize, span: (usize, usize)) -> bool {
        let (cs, rs) = span;
        if cs == 0 || rs == 0 || r + rs > self.rows.len() || c + cs > self.cols.len() {
            return false;
        }
        let old = self.cells[r][c].span;
        for rr in r..r + rs {
            for cc in c..c + cs {
                let inside_old = rr < r + old.1 && cc < c + old.0;
                if !inside_old && self.cells[rr][cc].span != (1, 1) {
                    return false;
                }
            }
        }
        for rr in r..r + old.1 {
            for cc in c..c + old.0 {
                self.cells[rr][cc].span = (1, 1);
            }
        }
        for rr in r..r + rs {
            for cc in c..c + cs {
                self.cells[rr][cc].span = (0, 0);
            }
        }
        self.cells[r][c].span = span;
        true
    }
}
impl Cell {
    fn blank(&self) -> Cell {
        let mut c = self.clone();
        let mut p = c.text.paras[0].clone();
        p.runs.truncate(1);
        p.runs[0].text.clear();
        c.text.paras = vec![p];
        c.span = (1, 1);
        c
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ChartKind {
    #[default]
    Column,
    Bar,
    Line,
    Area,
    Pie,
    Doughnut,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
    pub color: Option<Color>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chart {
    pub kind: ChartKind,
    pub title: String,
    pub cats: Vec<String>,
    pub series: Vec<Series>,
    pub stacked: bool,
    pub legend: bool,
    pub labels: bool,
    pub grid: bool,
    pub size: f32,
    pub color: Color,
}
impl Default for Chart {
    fn default() -> Self {
        let s = |name: &str, v: [f64; 4]| Series { name: name.into(), values: v.to_vec(), color: None };
        Self {
            kind: ChartKind::Column,
            title: String::new(),
            cats: ["Q1", "Q2", "Q3", "Q4"].map(String::from).to_vec(),
            series: vec![s("Series 1", [4.3, 2.5, 3.5, 4.5]), s("Series 2", [2.4, 4.4, 1.8, 2.8])],
            stacked: false,
            legend: true,
            labels: false,
            grid: true,
            size: 14.0,
            color: Color::theme(TX),
        }
    }
}
impl Chart {
    pub fn is_round(&self) -> bool {
        matches!(self.kind, ChartKind::Pie | ChartKind::Doughnut)
    }
    pub fn series_color(&self, i: usize) -> Color {
        self.series.get(i).and_then(|s| s.color).unwrap_or(palette(i))
    }
    pub fn value(&self, s: usize, c: usize) -> f64 {
        self.series[s].values.get(c).copied().filter(|v| v.is_finite()).unwrap_or(0.0)
    }
}
/// Accent colours in order, lightened once the six run out.
pub fn palette(i: usize) -> Color {
    Color::theme(ACCENT + (i % 6) as u8).shade(((i / 6) as f32 * 0.35).min(0.7))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Shape(Shape),
    Picture(Picture),
    Table(Table),
    Chart(Chart),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Placeholder {
    Title,
    Subtitle,
    Body,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Link {
    Url(String),
    /// Id of the target slide.
    Slide(Id),
    Next,
    Prev,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub id: Id,
    #[serde(default)]
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Clockwise, in degrees.
    #[serde(default)]
    pub rot: f32,
    #[serde(default)]
    pub flip_h: bool,
    #[serde(default)]
    pub flip_v: bool,
    pub opacity: f32,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub shadow: Option<Shadow>,
    #[serde(default)]
    pub link: Option<Link>,
    #[serde(default)]
    pub placeholder: Option<Placeholder>,
    /// Elements that share a group id are selected and moved together.
    #[serde(default)]
    pub group: Option<Id>,
    #[serde(default)]
    pub alt: String,
    pub kind: Kind,
}

impl Element {
    pub fn new(kind: Kind, x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            x,
            y,
            w,
            h,
            rot: 0.0,
            flip_h: false,
            flip_v: false,
            opacity: 1.0,
            locked: false,
            shadow: None,
            link: None,
            placeholder: None,
            group: None,
            alt: String::new(),
            kind,
        }
    }
    pub fn text_box(text: &str, style: TextStyle, x: f32, y: f32, w: f32, h: f32) -> Self {
        let text = TextBody::new(text, style, Align::Left, Anchor::Top);
        Self::new(Kind::Shape(Shape { text, ..Default::default() }), x, y, w, h)
    }
    pub fn shape(geom: Geom, x: f32, y: f32, w: f32, h: f32) -> Self {
        let line = geom == Geom::Line;
        let style = TextStyle { color: Color::theme(BG), ..Default::default() };
        let s = Shape {
            fill: if line || geom == Geom::Arc { Fill::None } else { Fill::Solid(Color::theme(ACCENT)) },
            stroke: if line || geom == Geom::Arc {
                Stroke { color: Some(Color::theme(ACCENT)), width: 2.5, ..Default::default() }
            } else {
                Stroke::default()
            },
            geom,
            adj: None,
            text: TextBody::new("", style, Align::Center, Anchor::Middle),
        };
        Self::new(Kind::Shape(s), x, y, w, h)
    }
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
    pub fn is_line(&self) -> bool {
        matches!(&self.kind, Kind::Shape(Shape { geom: Geom::Line, .. }))
    }
    pub fn as_shape(&self) -> Option<&Shape> {
        if let Kind::Shape(s) = &self.kind { Some(s) } else { None }
    }
    /// Text of the shape, or of one table cell.
    pub fn text(&self, cell: Option<(usize, usize)>) -> Option<&TextBody> {
        match (&self.kind, cell) {
            (Kind::Shape(s), _) if s.geom != Geom::Line => Some(&s.text),
            (Kind::Table(t), Some((r, c))) => Some(&t.cells.get(r)?.get(c)?.text),
            _ => None,
        }
    }
    pub fn text_mut(&mut self, cell: Option<(usize, usize)>) -> Option<&mut TextBody> {
        match (&mut self.kind, cell) {
            (Kind::Shape(s), _) if s.geom != Geom::Line => Some(&mut s.text),
            (Kind::Table(t), Some((r, c))) => Some(&mut t.cells.get_mut(r)?.get_mut(c)?.text),
            _ => None,
        }
    }
    pub fn texts_mut(&mut self) -> Vec<&mut TextBody> {
        match &mut self.kind {
            Kind::Shape(s) => vec![&mut s.text],
            Kind::Table(t) => t.cells.iter_mut().flatten().map(|c| &mut c.text).collect(),
            _ => vec![],
        }
    }
    pub fn texts(&self) -> Vec<&TextBody> {
        match &self.kind {
            Kind::Shape(s) => vec![&s.text],
            Kind::Table(t) => t.cells.iter().flatten().map(|c| &c.text).collect(),
            _ => vec![],
        }
    }
    pub fn plain(&self) -> String {
        self.texts().iter().map(|t| t.plain()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")
    }
    /// A placeholder nobody has typed into; shown while editing only.
    pub fn is_prompt(&self) -> bool {
        self.placeholder.is_some() && self.as_shape().is_some_and(|s| s.text.is_empty())
    }
    pub fn describe(&self) -> String {
        if !self.name.is_empty() {
            return self.name.clone();
        }
        let text = self.plain().lines().next().unwrap_or("").chars().take(24).collect::<String>();
        let kind = match &self.kind {
            Kind::Shape(s) => match &s.geom {
                Geom::Rect if s.fill == Fill::None => "Text",
                g => crate::geom::label(g),
            },
            Kind::Picture(_) => "Picture",
            Kind::Table(_) => "Table",
            Kind::Chart(_) => "Chart",
        };
        if text.is_empty() { kind.into() } else { format!("{kind}: {text}") }
    }
    /// Maps a slide point into the element's own unrotated, unflipped box (origin at top left).
    pub fn to_local(&self, p: (f32, f32)) -> (f32, f32) {
        let (cx, cy) = self.center();
        let (x, y) = rotate((p.0 - cx, p.1 - cy), -self.rot);
        (x + self.w / 2.0, y + self.h / 2.0)
    }
    pub fn to_slide(&self, p: (f32, f32)) -> (f32, f32) {
        let (cx, cy) = self.center();
        let (x, y) = rotate((p.0 - self.w / 2.0, p.1 - self.h / 2.0), self.rot);
        (x + cx, y + cy)
    }
    /// Axis-aligned bounds after rotation: x0, y0, x1, y1.
    pub fn bounds(&self) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for c in [(0.0, 0.0), (self.w, 0.0), (self.w, self.h), (0.0, self.h)] {
            let (x, y) = self.to_slide(c);
            b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
        b
    }
    /// Resizes; tables also redistribute their columns and rows.
    pub fn set_size(&mut self, w: f32, h: f32) {
        if let Kind::Table(t) = &mut self.kind {
            let (kw, kh) = (w / t.cols.iter().sum::<f32>(), h / t.rows.iter().sum::<f32>());
            t.cols.iter_mut().for_each(|c| *c *= kw);
            t.rows.iter_mut().for_each(|r| *r *= kh);
        }
        self.w = w;
        self.h = h;
    }
}

pub fn rotate((x, y): (f32, f32), deg: f32) -> (f32, f32) {
    let (s, c) = deg.to_radians().sin_cos();
    (x * c - y * s, x * s + y * c)
}

// ---------- animation ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Dir {
    #[default]
    Left,
    Right,
    Up,
    Down,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Effect {
    Appear,
    #[default]
    Fade,
    Fly,
    Wipe,
    Zoom,
    /// Floats a little way into place while fading.
    Rise,
    Bounce,
    /// Grows while turning.
    Turn,
    Stretch,
    Split,
    // Emphasis: these play on an element that stays.
    Pulse,
    Spin,
    /// Changes size to `amount`, and stays that way.
    Grow,
    Shake,
    Blink,
    /// Fades to an opacity of `amount`, and stays that way.
    Dim,
    // Motion paths.
    /// Along a line to `by`, and stays there.
    Move,
    /// Once around a circle that has `by` on its far side.
    Circle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Brings an element in, or takes it out.
    Show,
    Emphasis,
    Path,
}
impl Effect {
    pub fn class(self) -> Class {
        use Effect::*;
        match self {
            Pulse | Spin | Grow | Shake | Blink | Dim => Class::Emphasis,
            Move | Circle => Class::Path,
            _ => Class::Show,
        }
    }
    /// The edges it can come from.
    pub fn dirs(self) -> &'static [Dir] {
        match self {
            Effect::Fly | Effect::Wipe => &[Dir::Left, Dir::Right, Dir::Up, Dir::Down],
            Effect::Rise => &[Dir::Down, Dir::Up],
            _ => &[],
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Trigger {
    #[default]
    Click,
    With,
    After,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Anim {
    pub target: Id,
    /// Only this paragraph of the element's text.
    pub para: Option<usize>,
    pub effect: Effect,
    pub exit: bool,
    /// The edge the element comes from (or leaves to).
    pub dir: Dir,
    pub trigger: Trigger,
    pub dur: f32,
    pub delay: f32,
    /// How many times it plays.
    pub repeat: u32,
    /// The new size or opacity, for the effects that change them.
    pub amount: f32,
    /// Where a motion path goes, from the element's own place.
    pub by: (f32, f32),
}
impl Default for Anim {
    fn default() -> Self {
        Self { target: 0, para: None, effect: Effect::Fade, exit: false, dir: Dir::Left, trigger: Trigger::Click, dur: 0.5, delay: 0.0, repeat: 1, amount: 1.0, by: (0.0, 0.0) }
    }
}
impl Anim {
    /// An animation with the settings that suit its effect.
    pub fn new(target: Id, effect: Effect) -> Self {
        let mut a = Self { target, ..Default::default() };
        a.set_effect(effect);
        a
    }
    pub fn set_effect(&mut self, effect: Effect) {
        self.effect = effect;
        if !effect.dirs().contains(&self.dir) {
            self.dir = *effect.dirs().first().unwrap_or(&Dir::Left);
        }
        self.dur = match effect {
            Effect::Bounce | Effect::Spin | Effect::Move => 1.0,
            Effect::Circle => 2.0,
            Effect::Rise | Effect::Turn | Effect::Shake => 0.7,
            _ => 0.5,
        };
        self.amount = match effect {
            Effect::Grow => 1.5,
            Effect::Dim => 0.4,
            _ => 1.0,
        };
        if effect.class() == Class::Path && self.by == (0.0, 0.0) {
            self.by = (200.0, 0.0);
        }
        if effect.class() == Class::Show {
            self.repeat = 1;
        } else {
            self.exit = false;
        }
    }
    pub fn length(&self) -> f32 {
        if self.effect == Effect::Appear { 0.0 } else { self.dur * self.repeat.max(1) as f32 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TransKind {
    #[default]
    None,
    Fade,
    Push,
    Wipe,
    Cover,
    Uncover,
    Split,
    Zoom,
    /// Objects on both slides glide from one place to the other.
    Morph,
    Circle,
    Clock,
    Blinds,
    Checker,
    Dissolve,
    Flip,
}
impl TransKind {
    pub fn has_dir(self) -> bool {
        use TransKind::*;
        matches!(self, Push | Wipe | Cover | Uncover | Blinds | Flip)
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransKind,
    pub dir: Dir,
    pub dur: f32,
    /// Seconds after which the show moves on by itself.
    pub auto: Option<f32>,
}
impl Default for Transition {
    fn default() -> Self {
        Self { kind: TransKind::None, dir: Dir::Right, dur: 0.6, auto: None }
    }
}

// ---------- slides ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Layout {
    Title,
    #[default]
    Content,
    TwoContent,
    Section,
    TitleOnly,
    Caption,
    Blank,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slide {
    pub id: Id,
    pub layout: Layout,
    pub elements: Vec<Element>,
    /// `None` uses the theme's background colour.
    pub background: Option<Fill>,
    pub notes: String,
    pub transition: Transition,
    pub anims: Vec<Anim>,
    pub hidden: bool,
}
impl Default for Slide {
    fn default() -> Self {
        Self {
            id: new_id(),
            layout: Layout::Blank,
            elements: vec![],
            background: None,
            notes: String::new(),
            transition: Transition::default(),
            anims: vec![],
            hidden: false,
        }
    }
}
impl Slide {
    pub fn el(&self, id: Id) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }
    pub fn el_mut(&mut self, id: Id) -> Option<&mut Element> {
        self.elements.iter_mut().find(|e| e.id == id)
    }
    pub fn title(&self) -> String {
        let title = self.elements.iter().find(|e| e.placeholder == Some(Placeholder::Title));
        title
            .map(|e| e.plain())
            .filter(|t| !t.is_empty())
            .or_else(|| self.elements.iter().map(|e| e.plain()).find(|t| !t.is_empty()))
            .unwrap_or_default()
            .replace('\n', " ")
    }
    /// Copies the slide with fresh ids, keeping groups and animations attached.
    pub fn duplicate(&self) -> Slide {
        let mut s = self.clone();
        s.id = new_id();
        let map = refresh_ids(&mut s.elements);
        s.anims.iter_mut().for_each(|a| a.target = *map.get(&a.target).unwrap_or(&a.target));
        s
    }
    /// Whether the element, and the paragraph, of an animation are still there.
    pub fn has_target(&self, a: &Anim) -> bool {
        self.el(a.target).is_some_and(|e| a.para.is_none_or(|p| e.text(None).is_some_and(|t| p < t.paras.len())))
    }
    /// Drops animations whose element is gone.
    pub fn prune(&mut self) {
        let mut anims = std::mem::take(&mut self.anims);
        anims.retain(|a| self.has_target(a));
        self.anims = anims;
    }
    /// Animations split into click steps. Step 0 runs by itself when the slide appears.
    /// Each entry is (animation index, start time in seconds within the step).
    pub fn steps(&self) -> Vec<Vec<(usize, f32)>> {
        let mut steps: Vec<Vec<(usize, f32)>> = vec![vec![]];
        let (mut start, mut end) = (0.0f32, 0.0f32);
        for (i, a) in self.anims.iter().enumerate() {
            match a.trigger {
                Trigger::Click => {
                    steps.push(vec![]);
                    (start, end) = (0.0, 0.0);
                }
                Trigger::With => {}
                Trigger::After => start = end,
            }
            let t = start + a.delay;
            end = end.max(t + a.length());
            steps.last_mut().unwrap().push((i, t));
        }
        steps
    }
}

pub fn refresh_ids(els: &mut [Element]) -> BTreeMap<Id, Id> {
    let mut map = BTreeMap::new();
    for e in els {
        let id = new_id();
        map.insert(e.id, id);
        e.id = id;
        if let Some(g) = e.group {
            e.group = Some(*map.entry(g).or_insert_with(new_id));
        }
    }
    map
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Footer {
    pub text: String,
    pub show_text: bool,
    pub show_number: bool,
    pub skip_title: bool,
}

/// The name of the box that holds the footnotes of a slide.
pub const FOOTNOTES: &str = "Footnotes";
/// Shown as the slide's number when rendered.
pub const SLIDE_NUMBER: &str = "‹#›";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Document {
    pub width: f32,
    pub height: f32,
    pub theme: Arc<Theme>,
    pub slides: Vec<Arc<Slide>>,
    pub footer: Footer,
    /// The show starts again after the last slide.
    pub repeat: bool,
    /// Encoded picture files, keyed by `<hash>.<ext>`.
    #[serde(skip)]
    pub media: BTreeMap<String, Arc<Vec<u8>>>,
}
impl Default for Document {
    fn default() -> Self {
        Self {
            width: 960.0,
            height: 540.0,
            theme: Arc::new(crate::layouts::themes().remove(0)),
            slides: vec![],
            footer: Footer::default(),
            repeat: false,
            media: BTreeMap::new(),
        }
    }
}
impl PartialEq for Document {
    /// Cheap when little changed: slides that share an `Arc` are not compared. Media are left
    /// out because pictures only matter through the elements that use them.
    fn eq(&self, o: &Self) -> bool {
        self.width == o.width
            && self.height == o.height
            && self.footer == o.footer
            && self.repeat == o.repeat
            && self.theme == o.theme
            && self.slides.len() == o.slides.len()
            && self.slides.iter().zip(&o.slides).all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}
impl Document {
    /// A new presentation holding one title slide.
    pub fn starter() -> Self {
        let mut d = Self::default();
        d.slides.push(Arc::new(crate::layouts::new_slide(&d, Layout::Title)));
        d
    }
    pub fn slide_mut(&mut self, i: usize) -> &mut Slide {
        Arc::make_mut(&mut self.slides[i])
    }
    pub fn add_media(&mut self, bytes: Vec<u8>, ext: &str) -> String {
        // FNV-1a: stable between runs, so that equal files are stored once.
        let mut h = 0xcbf29ce484222325u64;
        for b in &bytes {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
        let key = format!("{h:016x}-{:x}.{}", bytes.len(), ext.to_ascii_lowercase());
        self.media.entry(key.clone()).or_insert_with(|| Arc::new(bytes));
        key
    }
    pub fn used_media(&self) -> std::collections::BTreeSet<String> {
        let mut set = std::collections::BTreeSet::new();
        let mut fill = |f: &Fill| {
            if let Fill::Picture(m) = f {
                set.insert(m.clone());
            }
        };
        for s in &self.slides {
            s.background.iter().for_each(&mut fill);
            for e in &s.elements {
                match &e.kind {
                    Kind::Shape(s) => fill(&s.fill),
                    Kind::Picture(p) => fill(&Fill::Picture(p.media.clone())),
                    Kind::Table(t) => t.cells.iter().flatten().filter_map(|c| c.fill.as_ref()).for_each(&mut fill),
                    Kind::Chart(_) => {}
                }
            }
        }
        set
    }
    /// Scales every slide to a new page size, keeping proportions and centring the content.
    pub fn resize(&mut self, w: f32, h: f32) {
        let k = (w / self.width).min(h / self.height);
        let (dx, dy) = ((w - self.width * k) / 2.0, (h - self.height * k) / 2.0);
        for i in 0..self.slides.len() {
            for e in &mut self.slide_mut(i).elements {
                e.x = e.x * k + dx;
                e.y = e.y * k + dy;
                e.set_size(e.w * k, e.h * k);
                for t in e.texts_mut() {
                    t.each_style(|s| s.size = (s.size * k * 2.0).round() / 2.0);
                }
            }
        }
        self.width = w;
        self.height = h;
    }
    /// Number printed on a slide.
    pub fn number(&self, i: usize) -> usize {
        i + 1
    }
}
