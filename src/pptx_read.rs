//! PowerPoint import. Inheritance from layouts and masters is resolved into plain elements.
use crate::geom;
use crate::model::*;
use crate::pptx_write::{PRESETS, SCHEME, SUBTYPES};
use crate::storage::{Res, read_entry, sanitize};
use roxmltree::{Document as Xml, Node};
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

type N<'a> = Node<'a, 'a>;
type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn kid<'a>(n: N<'a>, name: &str) -> Option<N<'a>> {
    n.children().find(|c| c.is_element() && c.tag_name().name() == name)
}
fn path<'a>(n: N<'a>, names: &[&str]) -> Option<N<'a>> {
    names.iter().try_fold(n, |n, name| kid(n, name))
}
fn kids<'a>(n: N<'a>) -> impl Iterator<Item = N<'a>> {
    n.children().filter(|c| c.is_element())
}
fn deep<'a>(n: N<'a>, name: &'a str) -> impl Iterator<Item = N<'a>> {
    n.descendants().filter(move |c| c.is_element() && c.tag_name().name() == name)
}
/// Attribute by local name, whatever its namespace.
fn attr<'a>(n: N<'a>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}
fn rid<'a>(n: N<'a>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name && a.namespace().is_some_and(|s| s.ends_with("/relationships"))).map(|a| a.value())
}
fn numb(n: N, name: &str) -> Option<f32> {
    attr(n, name)?.trim_end_matches('%').parse().ok()
}
fn frac(n: N, name: &str) -> Option<f32> {
    let v = attr(n, name)?;
    if let Some(p) = v.strip_suffix('%') { p.parse::<f32>().ok().map(|v| v / 100.0) } else { v.parse::<f32>().ok().map(|v| v / 1e5) }
}
fn pts(n: N, name: &str) -> Option<f32> {
    numb(n, name).map(|v| v / 12700.0)
}
fn flag(v: Option<&str>) -> bool {
    matches!(v, Some("1" | "true" | "on"))
}

struct Rel {
    kind: String,
    target: String,
}
struct Part {
    xml: String,
    rels: HashMap<String, Rel>,
}
impl Part {
    fn by_kind(&self, kind: &str) -> Option<&str> {
        self.rels.values().find(|r| r.kind.ends_with(kind)).map(|r| r.target.as_str())
    }
}

fn resolve(base: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.into();
    }
    let mut dir: Vec<&str> = base.split('/').collect();
    dir.pop();
    for p in target.split('/') {
        match p {
            ".." => drop(dir.pop()),
            "." => {}
            p => dir.push(p),
        }
    }
    dir.join("/")
}

fn text_of(bytes: Vec<u8>) -> String {
    let s = String::from_utf8_lossy(&bytes).into_owned();
    s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s)
}

fn load(z: &mut Zip, name: &str) -> Option<Part> {
    let xml = text_of(read_entry(z, name)?);
    let (dir, file) = name.rsplit_once('/').unwrap_or(("", name));
    let mut rels = HashMap::new();
    if let Some(r) = read_entry(z, &format!("{dir}/_rels/{file}.rels").trim_start_matches('/').to_string()) {
        let r = text_of(r);
        if let Ok(x) = Xml::parse(&r) {
            for n in deep(x.root(), "Relationship") {
                let (Some(id), Some(t)) = (attr(n, "Id"), attr(n, "Target")) else { continue };
                let external = attr(n, "TargetMode") == Some("External");
                let target = if external { t.to_string() } else { resolve(name, t) };
                rels.insert(id.to_string(), Rel { kind: attr(n, "Type").unwrap_or("").into(), target });
            }
        }
    }
    Some(Part { xml, rels })
}

/// Everything needed to interpret the shapes of one part.
struct Ctx<'a> {
    theme: Theme,
    /// Set when the slide uses another master than the first: its theme colours become fixed.
    fixed: bool,
    /// Index into `Theme::colors` for dk1, lt1, dk2, lt2.
    raw: [u8; 4],
    line_widths: Vec<f32>,
    layout: Option<N<'a>>,
    master: Option<N<'a>>,
    defaults: Option<N<'a>>,
}

impl Ctx<'_> {
    fn color(&self, parent: N) -> Option<Color> {
        kids(parent).find_map(|n| self.one_color(n))
    }
    fn one_color(&self, n: N) -> Option<Color> {
        let hex = |s: &str| u32::from_str_radix(s, 16).ok().map(|v| Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
        let mut c = match n.tag_name().name() {
            "srgbClr" => hex(attr(n, "val")?)?,
            "sysClr" => hex(attr(n, "lastClr").unwrap_or(if attr(n, "val") == Some("window") { "FFFFFF" } else { "000000" }))?,
            "schemeClr" => {
                let v = attr(n, "val")?;
                let i = match v {
                    "dk1" => self.raw[0],
                    "lt1" => self.raw[1],
                    "dk2" => self.raw[2],
                    "lt2" => self.raw[3],
                    "hlink" | "folHlink" => ACCENT,
                    _ => SCHEME.iter().position(|s| *s == v)? as u8,
                };
                if self.fixed {
                    let [r, g, b] = self.theme.colors[i as usize];
                    Color::rgb(r, g, b)
                } else {
                    Color::theme(i)
                }
            }
            "scrgbClr" => {
                let f = |a| ((frac(n, a).unwrap_or(0.0).clamp(0.0, 1.0)).powf(1.0 / 2.2) * 255.0) as u8;
                Color::rgb(f("r"), f("g"), f("b"))
            }
            "prstClr" => match attr(n, "val")? {
                "white" => Color::rgb(255, 255, 255),
                "red" => Color::rgb(255, 0, 0),
                "green" => Color::rgb(0, 128, 0),
                "blue" => Color::rgb(0, 0, 255),
                "yellow" => Color::rgb(255, 255, 0),
                "gray" | "grey" => Color::rgb(128, 128, 128),
                "orange" => Color::rgb(255, 165, 0),
                _ => Color::rgb(0, 0, 0),
            },
            _ => return None,
        };
        let (mut m, mut o) = (1.0, 0.0);
        for k in kids(n) {
            let v = frac(k, "val").unwrap_or(1.0);
            match k.tag_name().name() {
                "alpha" => c.alpha = v,
                "lumMod" => m = v,
                "lumOff" => o = v,
                "tint" => c.shade = 1.0 - v,
                "shade" => c.shade = v - 1.0,
                _ => {}
            }
        }
        if o > 0.0 {
            c.shade = o;
        } else if m != 1.0 {
            c.shade = (m - 1.0).clamp(-1.0, 1.0);
        }
        Some(c)
    }

    /// Fill described by a child of `n`, if there is one.
    fn fill(&self, n: N, part: &Part, media: &mut Media) -> Option<Fill> {
        kids(n).find_map(|k| match k.tag_name().name() {
            "noFill" | "grpFill" => Some(Fill::None),
            "solidFill" => Some(self.color(k).map_or(Fill::None, Fill::Solid)),
            "pattFill" => Some(kid(k, "fgClr").and_then(|c| self.color(c)).map_or(Fill::None, Fill::Solid)),
            "gradFill" => {
                let mut stops: Vec<(f32, Color)> = kid(k, "gsLst").into_iter().flat_map(kids).filter_map(|g| Some((frac(g, "pos")?, self.color(g)?))).collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                if stops.is_empty() {
                    return Some(Fill::None);
                }
                let angle = kid(k, "lin").and_then(|l| numb(l, "ang")).unwrap_or(0.0) / 60000.0;
                Some(Fill::Gradient { stops, angle, radial: kid(k, "path").is_some() })
            }
            "blipFill" => Some(media.blip(k, part).map_or(Fill::None, Fill::Picture)),
            _ => None,
        })
    }

    fn stroke(&self, sp_pr: Option<N>, style: Option<N>) -> Stroke {
        let mut s = Stroke::default();
        if let Some(r) = style.and_then(|s| kid(s, "lnRef")) {
            let i = numb(r, "idx").unwrap_or(0.0) as usize;
            if i > 0 {
                s.color = self.color(r);
                s.width = self.line_widths.get(i - 1).copied().unwrap_or(1.0);
            }
        }
        if let Some(l) = sp_pr.and_then(|n| kid(n, "ln")) {
            self.stroke_from(l, &mut s);
        }
        s
    }
    fn stroke_from(&self, l: N, s: &mut Stroke) {
        if let Some(w) = pts(l, "w") {
            s.width = w;
        }
        for k in kids(l) {
            let head = |k: N| match attr(k, "type") {
                Some("triangle" | "stealth") => Head::Triangle,
                Some("arrow") => Head::Open,
                Some("oval") => Head::Circle,
                Some("diamond") => Head::Diamond,
                _ => Head::None,
            };
            match k.tag_name().name() {
                "noFill" => s.color = None,
                "solidFill" => s.color = self.color(k),
                "gradFill" => s.color = kid(k, "gsLst").and_then(|g| kids(g).next()).and_then(|g| self.color(g)),
                "prstDash" => {
                    s.dash = match attr(k, "val") {
                        Some("dash" | "sysDash") => Dash::Dash,
                        Some("dot" | "sysDot") => Dash::Dot,
                        Some("dashDot" | "sysDashDot" | "sysDashDotDot" | "lgDashDot" | "lgDashDotDot") => Dash::DashDot,
                        Some("lgDash") => Dash::LongDash,
                        _ => Dash::Solid,
                    }
                }
                "headEnd" => s.start = head(k),
                "tailEnd" => s.end = head(k),
                _ => {}
            }
        }
    }

    // ---------- text ----------

    /// Reads a text body. `chain` holds list styles from most to least specific.
    fn text(&self, tx: N, chain: &[N], base: Option<Color>, bodies: &[N]) -> TextBody {
        let bodies: Vec<N> = kid(tx, "bodyPr").into_iter().chain(bodies.iter().copied()).collect();
        let pick = |a: &str| bodies.iter().find_map(|b| attr(*b, a));
        let inset = |a: &str, d: f32| pick(a).and_then(|v| v.parse::<f32>().ok()).map_or(d, |v| v / 12700.0);
        let fit = bodies.iter().find_map(|b| kids(*b).find(|k| k.tag_name().name().ends_with("utofit") || k.tag_name().name() == "spAutoFit"));
        let mut t = TextBody {
            paras: vec![],
            anchor: match pick("anchor") {
                Some("ctr") => Anchor::Middle,
                Some("b") => Anchor::Bottom,
                _ => Anchor::Top,
            },
            inset: [inset("lIns", 7.2), inset("tIns", 3.6), inset("rIns", 7.2), inset("bIns", 3.6)],
            shrink: fit.is_some_and(|f| f.tag_name().name() == "normAutofit"),
        };
        let own = kid(tx, "lstStyle");
        for p in kids(tx).filter(|n| n.tag_name().name() == "p") {
            t.paras.push(self.para(p, own, chain, base));
        }
        if t.paras.is_empty() {
            t.paras.push(Para::default());
        }
        t
    }

    fn para(&self, p: N, own: Option<N>, chain: &[N], base: Option<Color>) -> Para {
        let ppr = kid(p, "pPr");
        let lvl = ppr.and_then(|n| numb(n, "lvl")).unwrap_or(0.0).clamp(0.0, 8.0) as u8;
        let tag = format!("lvl{}pPr", lvl + 1);
        let level = |n: N<'_>| -> bool { n.tag_name().name() == tag };
        let own: Vec<N> = own.into_iter().flat_map(kids).filter(|n| level(*n)).collect();
        let rest: Vec<N> = chain.iter().flat_map(|c| kids(*c)).filter(|n| level(*n)).collect();
        let props: Vec<N> = ppr.into_iter().chain(own.iter().copied()).chain(rest.iter().copied()).collect();
        let find = |name: &str| props.iter().find_map(|n| kid(*n, name));

        let style = |r: Option<N>| -> TextStyle {
            let first: Vec<N> = r.into_iter().chain(own.iter().filter_map(|n| kid(*n, "defRPr"))).collect();
            let last: Vec<N> = rest.iter().filter_map(|n| kid(*n, "defRPr")).collect();
            let all = || first.iter().chain(&last).copied();
            let a = |name: &str| all().find_map(|n| attr(n, name));
            let color = |v: &[N]| v.iter().find_map(|n| kid(*n, "solidFill").and_then(|f| self.color(f)).or_else(|| kid(*n, "gradFill").and_then(|g| deep(g, "gs").next().and_then(|g| self.color(g)))));
            let base_line = a("baseline").and_then(|v| v.trim_end_matches('%').parse::<f32>().ok()).unwrap_or(0.0);
            let mut fill = color(&first).or(base).or_else(|| color(&last)).unwrap_or(Color::theme(TX));
            // Text can't have an outline here. Where only the outline makes it visible, as in
            // hollow WordArt, its colour becomes the colour of the text.
            let hollow = r.is_some_and(|n| kid(n, "noFill").is_some()) || [BG, 2].iter().any(|b| {
                let (f, b) = (fill.resolve_u8(&self.theme), Color::theme(*b).resolve_u8(&self.theme));
                (0..3).all(|i| f[i].abs_diff(b[i]) < 32)
            });
            if let (true, Some(c)) = (hollow, r.and_then(|n| kid(n, "ln")).and_then(|l| kid(l, "solidFill")).and_then(|f| self.color(f))) {
                fill = c;
            }
            TextStyle {
                font: match all().find_map(|n| kid(n, "latin")).and_then(|l| attr(l, "typeface")) {
                    Some(f) if f.starts_with("+mj") => Font::Heading,
                    Some(f) if !f.is_empty() && !f.starts_with("+mn") => {
                        if self.fixed || (f != self.theme.body && f != self.theme.heading) { Font::Named(f.into()) } else if f == self.theme.body { Font::Body } else { Font::Heading }
                    }
                    _ if self.fixed => Font::Named(self.theme.body.clone()),
                    _ => Font::Body,
                },
                size: a("sz").and_then(|v| v.parse::<f32>().ok()).map_or(18.0, |v| v / 100.0),
                bold: flag(a("b")),
                italic: flag(a("i")),
                underline: a("u").is_some_and(|v| v != "none") || r.is_some_and(|n| kid(n, "hlinkClick").is_some()),
                strike: a("strike").is_some_and(|v| v != "noStrike"),
                color: fill,
                highlight: r.and_then(|n| kid(n, "highlight")).and_then(|h| self.color(h)),
                script: if base_line > 0.0 { 1 } else if base_line < 0.0 { -1 } else { 0 },
            }
        };
        let mut runs: Vec<Run> = vec![];
        for r in kids(p) {
            let st = || style(kid(r, "rPr"));
            let text = || kid(r, "t").and_then(|t| t.text()).unwrap_or("").replace('\u{b}', "\u{2028}");
            match r.tag_name().name() {
                "r" => runs.push(Run { text: text(), style: st() }),
                "fld" if attr(r, "type") == Some("slidenum") => runs.push(Run { text: SLIDE_NUMBER.into(), style: st() }),
                "fld" => runs.push(Run { text: text(), style: st() }),
                "br" => runs.push(Run { text: "\u{2028}".into(), style: st() }),
                _ => {}
            }
        }
        if runs.is_empty() {
            runs.push(Run { text: String::new(), style: style(kid(p, "endParaRPr")) });
        }
        let size = runs[0].style.size;
        let bullet = props.iter().find_map(|n| kids(*n).find(|k| matches!(k.tag_name().name(), "buNone" | "buChar" | "buAutoNum" | "buBlip")));
        let font = find("buFont").and_then(|f| attr(f, "typeface")).unwrap_or("");
        let gap = |name: &str| {
            let n = find(name)?;
            kid(n, "spcPts").and_then(|v| numb(v, "val")).map(|v| v / 100.0).or_else(|| kid(n, "spcPct").and_then(|v| frac(v, "val")).map(|v| v * size))
        };
        let mut q = Para {
            runs,
            level: lvl,
            align: match props.iter().find_map(|n| attr(*n, "algn")) {
                Some("ctr") => Align::Center,
                Some("r") => Align::Right,
                Some("just" | "dist") => Align::Justify,
                _ => Align::Left,
            },
            list: match bullet.map(|b| (b.tag_name().name(), b)) {
                Some(("buChar", b)) => List::Bullet(symbol(attr(b, "char").unwrap_or("•"), font)),
                Some(("buAutoNum", _)) => List::Number,
                Some(("buBlip", _)) => List::Bullet("•".into()),
                _ => List::None,
            },
            line: find("lnSpc").and_then(|n| kid(n, "spcPct")).and_then(|v| frac(v, "val")).unwrap_or(1.0).clamp(0.5, 4.0),
            before: gap("spcBef").unwrap_or(0.0),
            after: gap("spcAft").unwrap_or(0.0),
        };
        crate::textedit::tidy(&mut q);
        q
    }
}

/// Bullets in symbol fonts, as the ordinary characters they look like.
fn symbol(c: &str, font: &str) -> String {
    if !font.starts_with("Wingdings") && font != "Symbol" {
        return c.into();
    }
    let Some(ch) = c.chars().next() else { return "•".into() };
    let ch = char::from_u32(if (0xF000..0xF100).contains(&(ch as u32)) { ch as u32 - 0xF000 } else { ch as u32 }).unwrap_or(ch);
    match ch {
        '§' => "▪",
        'ü' => "✓",
        'q' => "□",
        'Ø' => "➢",
        'v' => "❖",
        'n' => "■",
        'l' => "●",
        'à' => "→",
        '-' => "–",
        _ => "•",
    }
    .into()
}

struct Media {
    files: HashMap<String, Vec<u8>>,
    keys: HashMap<String, String>,
    doc: Document,
}
impl Media {
    fn blip(&mut self, n: N, part: &Part) -> Option<String> {
        let id = deep(n, "blip").next().and_then(|b| rid(b, "embed"))?.to_string();
        let target = &part.rels.get(&id)?.target;
        if let Some(k) = self.keys.get(target) {
            return Some(k.clone());
        }
        let bytes = self.files.get(target)?.clone();
        let ext = target.rsplit('.').next().unwrap_or("png");
        let k = self.doc.add_media(bytes, ext);
        self.keys.insert(target.clone(), k.clone());
        Some(k)
    }
}

/// Box and orientation from an `xfrm` node.
fn place(e: &mut Element, x: N) {
    if let (Some(o), Some(s)) = (kid(x, "off"), kid(x, "ext")) {
        e.x = pts(o, "x").unwrap_or(0.0);
        e.y = pts(o, "y").unwrap_or(0.0);
        e.w = pts(s, "cx").unwrap_or(0.0);
        e.h = pts(s, "cy").unwrap_or(0.0);
    }
    e.rot = numb(x, "rot").unwrap_or(0.0) / 60000.0;
    e.flip_h = flag(attr(x, "flipH"));
    e.flip_v = flag(attr(x, "flipV"));
}

struct Reader<'a, 'm> {
    cx: &'a Ctx<'a>,
    part: &'a Part,
    media: &'m mut Media,
    parts: &'m HashMap<String, Part>,
    slide_ids: &'m HashMap<String, Id>,
    /// PowerPoint shape id to the elements made from it.
    ids: HashMap<String, Vec<Id>>,
    diagrams: usize,
    background: bool,
}

/// Whether a layout or master shape is the parent of a slide placeholder.
fn find_ph<'a>(tree: Option<N<'a>>, kind: &str, idx: Option<&str>, by_kind: bool) -> Option<N<'a>> {
    let norm = |k: &str| match k {
        "ctrTitle" => "title".to_string(),
        "obj" | "subTitle" | "body" | "tbl" | "chart" | "pic" | "dgm" | "media" => "body".into(),
        k => k.into(),
    };
    let all: Vec<_> = deep(tree?, "ph").collect();
    let kind_of = |p: &N| norm(attr(*p, "type").unwrap_or("obj"));
    let hit = all
        .iter()
        .find(|p| !by_kind && idx.is_some() && attr(**p, "idx") == idx)
        .or_else(|| all.iter().find(|p| kind_of(p) == norm(kind) && (by_kind || idx.is_none() || norm(kind) != "body")))?;
    hit.ancestors().find(|n| matches!(n.tag_name().name(), "sp" | "pic"))
}

impl<'a> Reader<'a, '_> {
    fn tree(&mut self, n: N<'a>, out: &mut Vec<Element>) {
        for c in kids(n) {
            let start = out.len();
            match c.tag_name().name() {
                "sp" => out.extend(self.shape(c)),
                "cxnSp" => out.extend(self.shape(c)),
                "pic" => out.extend(self.picture(c)),
                "graphicFrame" => self.frame(c, out),
                "grpSp" => self.group(c, out),
                "AlternateContent" => {
                    for part in ["Fallback", "Choice"] {
                        if let Some(k) = kid(c, part) {
                            self.tree(k, out);
                        }
                        if out.len() > start {
                            break;
                        }
                    }
                    continue;
                }
                _ => continue,
            }
            let nv = kids(c).find(|k| k.tag_name().name().starts_with("nv")).and_then(|k| kid(k, "cNvPr"));
            if let Some(nv) = nv {
                if flag(attr(nv, "hidden")) {
                    out.truncate(start);
                    continue;
                }
                if let Some(id) = attr(nv, "id") {
                    self.ids.insert(id.into(), out[start..].iter().map(|e| e.id).collect());
                }
                if out.len() == start + 1 {
                    let e = &mut out[start];
                    e.alt = attr(nv, "descr").unwrap_or("").into();
                    let link = kid(nv, "hlinkClick").or_else(|| kid(c, "txBody").and_then(|t| deep(t, "hlinkClick").next()));
                    e.link = link.and_then(|h| self.link(h));
                }
            }
        }
    }

    fn link(&self, h: N) -> Option<Link> {
        let action = attr(h, "action").unwrap_or("");
        if action.contains("jump=nextslide") {
            return Some(Link::Next);
        }
        if action.contains("jump=previousslide") {
            return Some(Link::Prev);
        }
        let r = self.part.rels.get(rid(h, "id")?)?;
        match self.slide_ids.get(&r.target) {
            Some(id) => Some(Link::Slide(*id)),
            None => r.kind.ends_with("/hyperlink").then(|| Link::Url(r.target.clone())),
        }
    }

    fn geometry(&self, sp: Option<N>, e: &Element) -> (Geom, Option<f32>) {
        let Some(sp) = sp else { return (Geom::Rect, None) };
        if let Some(c) = kid(sp, "custGeom") {
            return (custom(c, e.w, e.h).map_or(Geom::Rect, Geom::Custom), None);
        }
        let Some(p) = kid(sp, "prstGeom") else { return (Geom::Rect, None) };
        let gd = |name: &str| {
            deep(p, "gd").find(|g| attr(*g, "name") == Some(name)).and_then(|g| attr(g, "fmla")?.strip_prefix("val ")?.trim().parse::<f32>().ok()).map(|v| v / 1e5)
        };
        let name = attr(p, "prst").unwrap_or("rect");
        let poly = |v: &[(f32, f32)]| Geom::Custom(v.iter().enumerate().map(|(i, p)| if i == 0 { PathCmd::M(p.0, p.1) } else { PathCmd::L(p.0, p.1) }).collect());
        let g = match name {
            "line" | "straightConnector1" => Geom::Line,
            "bentConnector2" => poly(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]),
            n if n.starts_with("bentConnector") => {
                let a = gd("adj1").unwrap_or(0.5);
                poly(&[(0.0, 0.0), (a, 0.0), (a, 1.0), (1.0, 1.0)])
            }
            n if n.starts_with("curvedConnector") => Geom::Custom(vec![PathCmd::M(0.0, 0.0), PathCmd::C(0.5, 0.0, 0.5, 1.0, 1.0, 1.0)]),
            "flowChartDecision" => Geom::Diamond,
            "flowChartTerminator" => return (Geom::Round, Some(0.5)),
            "flowChartAlternateProcess" => Geom::Round,
            "flowChartConnector" => Geom::Ellipse,
            "flowChartMagneticDisk" => Geom::Cylinder,
            "flowChartInputOutput" => Geom::Parallelogram,
            "flowChartPreparation" => Geom::Hexagon,
            "wedgeRectCallout" | "wedgeEllipseCallout" | "cloudCallout" => Geom::Callout,
            "mathPlus" => Geom::Plus,
            "star4" | "star6" | "star7" | "star10" | "star12" | "star16" => Geom::Star8,
            _ => geom::SHAPES.iter().find(|s| s.2 == name).map_or(Geom::Rect, |s| s.0.clone()),
        };
        let key = match g {
            Geom::ArrowRight | Geom::ArrowLeft | Geom::ArrowUp | Geom::ArrowDown | Geom::ArrowLeftRight => "adj2",
            Geom::Frame => "adj1",
            _ => "adj",
        };
        let adj = geom::adj_range(&g).and_then(|r| gd(key).map(|v| v.clamp(0.0, r.1)));
        (g, adj)
    }

    fn shadow(&self, sp: Option<N>) -> Option<Shadow> {
        let s = path(sp?, &["effectLst", "outerShdw"])?;
        Some(Shadow {
            color: self.cx.color(s)?,
            blur: pts(s, "blurRad").unwrap_or(0.0),
            dist: pts(s, "dist").unwrap_or(0.0),
            angle: numb(s, "dir").unwrap_or(0.0) / 60000.0,
        })
    }

    fn shape(&mut self, n: N<'a>) -> Option<Element> {
        let ph = kids(n).find(|k| k.tag_name().name() == "nvSpPr").and_then(|k| path(k, &["nvPr", "ph"]));
        if self.background && ph.is_some() {
            return None;
        }
        let kind = ph.map(|p| attr(p, "type").unwrap_or("obj"));
        let idx = ph.and_then(|p| attr(p, "idx"));
        let lay = kind.and_then(|k| find_ph(self.cx.layout, k, idx, false));
        // The layout knows the real type of a placeholder that only gives its index.
        let lay_kind = lay.and_then(|l| deep(l, "ph").next()).and_then(|p| attr(p, "type"));
        let mkind = lay_kind.or(kind);
        let mas = mkind.and_then(|k| find_ph(self.cx.master, k, None, true));
        let sp = kid(n, "spPr");
        let mut e = Element::new(Kind::Shape(Shape::default()), 0.0, 0.0, 100.0, 50.0);
        let xf = [Some(n), lay, mas].into_iter().flatten().find_map(|s| path(s, &["spPr", "xfrm"]));
        if let Some(x) = xf {
            place(&mut e, x);
        } else if ph.is_none() {
            return None;
        }
        let style = kid(n, "style");
        let pr = [sp, lay.and_then(|l| kid(l, "spPr")), mas.and_then(|l| kid(l, "spPr"))];
        let with_geom = pr.iter().flatten().find(|p| kid(**p, "prstGeom").is_some() || kid(**p, "custGeom").is_some());
        let (g, adj) = self.geometry(with_geom.copied(), &e);
        let mut fill = pr.iter().flatten().find_map(|p| self.cx.fill(*p, self.part, self.media));
        if fill.is_none() {
            let r = style.and_then(|s| kid(s, "fillRef")).filter(|r| numb(*r, "idx").unwrap_or(0.0) > 0.0);
            fill = r.and_then(|r| self.cx.color(r)).map(Fill::Solid);
        }
        let with_line = pr.iter().flatten().find(|p| kid(**p, "ln").is_some());
        let stroke = self.cx.stroke(with_line.copied().or(sp), style);
        let mut shape = Shape { geom: g, adj, fill: fill.unwrap_or_default(), stroke, text: TextBody::default() };
        if let Some(tx) = kid(n, "txBody") {
            let title = matches!(mkind, Some("title" | "ctrTitle"));
            let body = kind.is_some() && !title && !matches!(kind, Some("dt" | "ftr" | "sldNum"));
            let style_name = if title { "titleStyle" } else if body { "bodyStyle" } else { "otherStyle" };
            let mut chain = vec![];
            chain.extend(lay.and_then(|l| path(l, &["txBody", "lstStyle"])));
            chain.extend(mas.and_then(|l| path(l, &["txBody", "lstStyle"])));
            chain.extend(self.cx.master.and_then(|m| path(m, &["txStyles", style_name])));
            chain.extend(self.cx.defaults);
            let bodies: Vec<N> = [lay, mas].into_iter().flatten().filter_map(|s| path(s, &["txBody", "bodyPr"])).collect();
            let base = style.and_then(|s| kid(s, "fontRef")).and_then(|f| self.cx.color(f)).filter(|_| ph.is_none());
            shape.text = self.cx.text(tx, &chain, base, &bodies);
        }
        e.placeholder = match mkind {
            Some("title" | "ctrTitle") => Some(Placeholder::Title),
            Some("subTitle") => Some(Placeholder::Subtitle),
            Some("body" | "obj") => Some(Placeholder::Body),
            _ => None,
        };
        // Empty picture, table, date... slots have nothing to show.
        if ph.is_some() && e.placeholder.is_none() && shape.text.is_empty() && shape.fill == Fill::None && shape.stroke.color.is_none() {
            return None;
        }
        e.shadow = self.shadow(sp);
        e.kind = Kind::Shape(shape);
        self.finish(e, n)
    }

    fn finish(&self, mut e: Element, n: N) -> Option<Element> {
        if self.background {
            e.locked = true;
            e.name = format!("Background: {}", e.describe());
        } else if let Some(nv) = kids(n).find(|k| k.tag_name().name().starts_with("nv")) {
            if deep(nv, "spLocks").any(|l| flag(attr(l, "noMove"))) {
                e.locked = true;
            }
        }
        Some(e)
    }

    fn picture(&mut self, n: N<'a>) -> Option<Element> {
        let sp = kid(n, "spPr");
        let mut e = Element::new(Kind::Shape(Shape::default()), 0.0, 0.0, 100.0, 100.0);
        let ph = deep(n, "ph").next();
        let lay = ph.and_then(|p| find_ph(self.cx.layout, attr(p, "type").unwrap_or("obj"), attr(p, "idx"), false));
        place(&mut e, sp.and_then(|s| kid(s, "xfrm")).or_else(|| lay.and_then(|l| path(l, &["spPr", "xfrm"])))?);
        let bf = kid(n, "blipFill")?;
        let media = self.media.blip(bf, self.part)?;
        let crop = kid(bf, "srcRect").map_or([0.0; 4], |r| ["l", "t", "r", "b"].map(|a| frac(r, a).unwrap_or(0.0).clamp(0.0, 0.99)));
        let (g, adj) = self.geometry(sp, &e);
        if let Some(a) = deep(bf, "alphaModFix").next() {
            e.opacity = frac(a, "amt").unwrap_or(1.0);
        }
        e.shadow = self.shadow(sp);
        e.kind = Kind::Picture(Picture { media, crop, geom: g, adj, stroke: self.cx.stroke(sp, kid(n, "style")) });
        self.finish(e, n)
    }

    fn group(&mut self, n: N<'a>, out: &mut Vec<Element>) {
        let start = out.len();
        self.tree(n, out);
        let Some(x) = path(n, &["grpSpPr", "xfrm"]) else { return };
        let mut g = Element::new(Kind::Shape(Shape::default()), 0.0, 0.0, 0.0, 0.0);
        place(&mut g, x);
        let (Some(co), Some(ce)) = (kid(x, "chOff"), kid(x, "chExt")) else { return };
        let (cx, cy) = (pts(co, "x").unwrap_or(0.0), pts(co, "y").unwrap_or(0.0));
        let k = |a: f32, b: Option<f32>| b.filter(|b| *b > 0.0).map_or(1.0, |b| a / b);
        let (kx, ky) = (k(g.w, pts(ce, "cx")), k(g.h, pts(ce, "cy")));
        into_group(&mut out[start..], &g, (cx, cy), (kx, ky));
        // Only the outermost group survives, because it overwrites the ones inside.
        if out.len() - start > 1 {
            let id = new_id();
            out[start..].iter_mut().for_each(|e| e.group = Some(id));
        }
    }

    fn frame(&mut self, n: N<'a>, out: &mut Vec<Element>) {
        let mut e = Element::new(Kind::Table(Table::default()), 0.0, 0.0, 100.0, 100.0);
        if let Some(x) = kid(n, "xfrm") {
            place(&mut e, x);
        }
        if let Some(t) = deep(n, "tbl").next() {
            if let Some(t) = self.table(t) {
                (e.w, e.h) = (t.cols.iter().sum(), t.rows.iter().sum());
                e.kind = Kind::Table(t);
                out.extend(self.finish(e, n));
            }
        } else if let Some(c) = deep(n, "chart").find_map(|c| rid(c, "id")) {
            let part = self.part.rels.get(c).and_then(|r| self.parts.get(&r.target));
            if let Some(ch) = part.and_then(|p| Xml::parse(&p.xml).ok().and_then(|x| self.chart(x.root_element()))) {
                e.kind = Kind::Chart(ch);
                out.extend(self.finish(e, n));
            }
        } else if deep(n, "relIds").next().is_some() {
            // SmartArt: PowerPoint stores a ready-made drawing next to it.
            let mut all: Vec<&str> = self.part.rels.values().filter(|r| r.kind.ends_with("/diagramDrawing")).map(|r| r.target.as_str()).collect();
            all.sort_by_key(|t| (t.len(), t.to_string()));
            let part = all.get(self.diagrams).and_then(|t| self.parts.get(*t));
            self.diagrams += 1;
            let Some(part) = part else { return };
            let Ok(x) = Xml::parse(&part.xml) else { return };
            let mut els = vec![];
            let mut r = Reader { cx: &Ctx { theme: self.cx.theme.clone(), line_widths: self.cx.line_widths.clone(), layout: None, master: None, defaults: None, ..*self.cx }, part, media: self.media, parts: self.parts, slide_ids: self.slide_ids, ids: HashMap::new(), diagrams: 0, background: false };
            if let Some(t) = deep(x.root(), "spTree").next() {
                r.tree(t, &mut els);
            }
            let id = new_id();
            for q in &mut els {
                (q.x, q.y, q.group) = (q.x + e.x, q.y + e.y, Some(id));
            }
            out.extend(els);
        }
    }

    fn table(&mut self, n: N) -> Option<Table> {
        let cols: Vec<f32> = kid(n, "tblGrid").into_iter().flat_map(kids).filter_map(|c| pts(c, "w")).collect();
        let trs: Vec<N> = kids(n).filter(|r| r.tag_name().name() == "tr").collect();
        if cols.is_empty() || trs.is_empty() {
            return None;
        }
        let pr = kid(n, "tblPr");
        let id = pr.and_then(|p| kid(p, "tableStyleId")).and_then(|i| i.text()).unwrap_or("");
        let plain = id.is_empty() || id.starts_with("{2D5ABB26") || id.starts_with("{5940675A");
        let on = |a: &str| pr.is_some_and(|p| flag(attr(p, a)));
        let mut t = Table::new(trs.len(), cols.len(), 100.0, 100.0);
        t.rows = trs.iter().map(|r| pts(*r, "h").unwrap_or(24.0).max(4.0)).collect();
        (t.header, t.banded, t.cols) = (on("firstRow"), on("bandRow"), cols);
        if plain {
            t.border.color = id.starts_with("{5940675A").then_some(Color::theme(TX));
        }
        let mut border = None;
        for (r, tr) in trs.iter().enumerate() {
            for (c, tc) in kids(*tr).filter(|k| k.tag_name().name() == "tc").enumerate().take(t.cols.len()) {
                let cell = &mut t.cells[r][c];
                let pr = kid(tc, "tcPr");
                if let Some(tx) = kid(tc, "txBody") {
                    let head = on("firstRow") && r == 0 && !plain;
                    let chain: Vec<N> = self.cx.defaults.into_iter().collect();
                    cell.text = self.cx.text(tx, &chain, head.then_some(Color::theme(BG)), &[]);
                    if head {
                        cell.text.each_style(|s| s.bold = true);
                    }
                }
                let m = |a: &str, d: f32| pr.and_then(|p| pts(p, a)).unwrap_or(d);
                cell.text.inset = [m("marL", 7.2), m("marT", 3.6), m("marR", 7.2), m("marB", 3.6)];
                cell.text.anchor = match pr.and_then(|p| attr(p, "anchor")) {
                    Some("ctr") => Anchor::Middle,
                    Some("b") => Anchor::Bottom,
                    _ => Anchor::Top,
                };
                cell.fill = pr.and_then(|p| self.cx.fill(p, self.part, self.media));
                if plain && cell.fill.is_none() {
                    cell.fill = Some(Fill::None);
                }
                let covered = flag(attr(tc, "hMerge")) || flag(attr(tc, "vMerge"));
                let span = |a: &str| numb(tc, a).map_or(1, |v| v.max(1.0) as usize);
                cell.span = if covered { (0, 0) } else { (span("gridSpan"), span("rowSpan")) };
                if border.is_none() {
                    if let Some(l) = pr.and_then(|p| kid(p, "lnB").or_else(|| kid(p, "lnT")).or_else(|| kid(p, "lnR"))) {
                        let mut s = Stroke::default();
                        self.cx.stroke_from(l, &mut s);
                        border = Some(s);
                    }
                }
            }
        }
        if let Some(b) = border {
            t.border = b;
        }
        Some(t)
    }

    fn chart(&self, x: N) -> Option<Chart> {
        let area = deep(x, "plotArea").next()?;
        let (kind, plot) = kids(area).find_map(|k| {
            Some((
                match k.tag_name().name() {
                    "barChart" | "bar3DChart" => if kid(k, "barDir").and_then(|d| attr(d, "val")) == Some("bar") { ChartKind::Bar } else { ChartKind::Column },
                    "lineChart" | "line3DChart" | "scatterChart" | "radarChart" | "stockChart" => ChartKind::Line,
                    "areaChart" | "area3DChart" => ChartKind::Area,
                    "pieChart" | "pie3DChart" | "ofPieChart" => ChartKind::Pie,
                    "doughnutChart" => ChartKind::Doughnut,
                    _ => return None,
                },
                k,
            ))
        })?;
        let points = |n: N| -> Vec<(usize, String)> {
            deep(n, "pt").filter_map(|p| Some((attr(p, "idx")?.parse().ok()?, kid(p, "v")?.text()?.to_string()))).filter(|p| p.0 < 10_000).collect()
        };
        let mut c = Chart {
            kind,
            cats: vec![],
            series: vec![],
            stacked: kid(plot, "grouping").and_then(|g| attr(g, "val")).is_some_and(|v| v.ends_with("tacked")),
            legend: deep(x, "legend").next().is_some(),
            labels: deep(plot, "dLbls").any(|d| ["showVal", "showPercent"].iter().any(|k| kid(d, k).is_some_and(|v| flag(attr(v, "val"))))),
            grid: deep(area, "majorGridlines").next().is_some(),
            title: deep(x, "chart").next().and_then(|c| kid(c, "title")).map(|t| deep(t, "t").filter_map(|t| t.text()).collect()).unwrap_or_default(),
            ..Default::default()
        };
        if let Some(sz) = deep(x, "legend").chain(deep(x, "catAx")).flat_map(|n| n.descendants().filter(|d| d.tag_name().name() == "defRPr")).find_map(|d| numb(d, "sz")) {
            c.size = (sz / 100.0).clamp(4.0, 72.0);
        }
        // Several plots of one kind (say, columns plus a line) are merged into the first kind.
        for s in deep(area, "ser") {
            let vals = kid(s, "val").or_else(|| kid(s, "yVal")).map(points).unwrap_or_default();
            let cats = kid(s, "cat").or_else(|| kid(s, "xVal")).map(points).unwrap_or_default();
            if c.cats.is_empty() {
                let n = cats.iter().chain(&vals).map(|p| p.0 + 1).max().unwrap_or(0);
                c.cats = (1..=n).map(|i| i.to_string()).collect();
                cats.into_iter().for_each(|(i, t)| c.cats[i] = t);
            }
            let mut values = vec![0.0; c.cats.len()];
            for (i, v) in vals {
                if i < values.len() {
                    values[i] = v.parse().unwrap_or(0.0);
                }
            }
            let sp = kid(s, "spPr");
            let color = sp.and_then(|p| kid(p, "solidFill").or_else(|| path(p, &["ln", "solidFill"]))).and_then(|f| self.cx.color(f));
            let name = kid(s, "tx").and_then(|t| deep(t, "v").next()).and_then(|v| v.text()).unwrap_or("").to_string();
            let name = if name.is_empty() { format!("Series {}", c.series.len() + 1) } else { name };
            let color = color.map(|k| k.alpha(1.0)).filter(|k| *k != palette(c.series.len()));
            c.series.push(Series { name, values, color });
        }
        Some(c)
    }
}

fn into_group(els: &mut [Element], g: &Element, from: (f32, f32), k: (f32, f32)) {
    let (gx, gy) = g.center();
    for e in els {
        let (mut cx, mut cy) = e.center();
        cx = g.x + (cx - from.0) * k.0;
        cy = g.y + (cy - from.1) * k.1;
        // A child on its side is scaled along the group's axes, not its own.
        let side = (45.0..135.0).contains(&e.rot.rem_euclid(180.0));
        let (w, h) = if side { (e.w * k.1, e.h * k.0) } else { (e.w * k.0, e.h * k.1) };
        e.set_size(w, h);
        if g.flip_h {
            (cx, e.flip_h, e.rot) = (2.0 * gx - cx, !e.flip_h, -e.rot);
        }
        if g.flip_v {
            (cy, e.flip_v, e.rot) = (2.0 * gy - cy, !e.flip_v, -e.rot);
        }
        let (dx, dy) = rotate((cx - gx, cy - gy), g.rot);
        e.rot = (e.rot + g.rot).rem_euclid(360.0);
        (e.x, e.y) = (gx + dx - e.w / 2.0, gy + dy - e.h / 2.0);
    }
}

fn custom(c: N, w: f32, h: f32) -> Option<Vec<PathCmd>> {
    let mut out = vec![];
    for p in kid(c, "pathLst").into_iter().flat_map(kids) {
        let pw = numb(p, "w").filter(|v| *v > 0.0).unwrap_or(w * 12700.0).max(1.0);
        let ph = numb(p, "h").filter(|v| *v > 0.0).unwrap_or(h * 12700.0).max(1.0);
        let mut at = (0.0f32, 0.0f32);
        for k in kids(p) {
            let pt: Vec<(f32, f32)> = kids(k).filter(|q| q.tag_name().name() == "pt").map(|q| Some((numb(q, "x")? / pw, numb(q, "y")? / ph))).collect::<Option<_>>()?;
            match (k.tag_name().name(), pt.as_slice()) {
                ("moveTo", [a]) => out.push(PathCmd::M(a.0, a.1)),
                ("lnTo", [a]) => out.push(PathCmd::L(a.0, a.1)),
                ("cubicBezTo", [a, b, c]) => out.push(PathCmd::C(a.0, a.1, b.0, b.1, c.0, c.1)),
                ("quadBezTo", [a, b]) => {
                    let m = |p: f32, q: f32| p + (q - p) * 2.0 / 3.0;
                    out.push(PathCmd::C(m(at.0, a.0), m(at.1, a.1), m(b.0, a.0), m(b.1, a.1), b.0, b.1));
                }
                ("arcTo", _) => {
                    let (rx, ry) = (numb(k, "wR")? / pw, numb(k, "hR")? / ph);
                    let (st, sw) = (numb(k, "stAng")? / 60000.0, numb(k, "swAng")? / 60000.0);
                    let (s, c) = st.to_radians().sin_cos();
                    geom::arc(&mut out, at.0 - rx * c, at.1 - ry * s, rx, ry, st, sw, false);
                    if let Some(PathCmd::C(.., x, y)) = out.last() {
                        at = (*x, *y);
                    }
                }
                ("close", _) => out.push(PathCmd::Z),
                _ => {}
            }
            if let Some(p) = pt.last() {
                at = *p;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn read_transition(root: N) -> Transition {
    let mut t = Transition::default();
    // The first one, inside mc:Choice, has the exact duration.
    let Some(n) = deep(root, "transition").next() else { return t };
    t.dur = numb(n, "dur").map_or(match attr(n, "spd") { Some("slow") => 1.0, Some("med") => 0.6, _ => 0.4 }, |v| v / 1000.0).clamp(0.05, 10.0);
    t.auto = numb(n, "advTm").map(|v| v / 1000.0);
    if let Some(k) = kids(n).find(|k| !matches!(k.tag_name().name(), "sndAc" | "extLst")) {
        t.kind = match k.tag_name().name() {
            "push" => TransKind::Push,
            "wipe" => TransKind::Wipe,
            "cover" => TransKind::Cover,
            "pull" => TransKind::Uncover,
            "split" => TransKind::Split,
            "zoom" => TransKind::Zoom,
            "morph" => TransKind::Morph,
            "circle" | "diamond" | "plus" => TransKind::Circle,
            "wheel" | "wedge" | "wheelReverse" => TransKind::Clock,
            "blinds" => TransKind::Blinds,
            "checker" => TransKind::Checker,
            "dissolve" => TransKind::Dissolve,
            "flip" => TransKind::Flip,
            _ => TransKind::Fade,
        };
        t.dir = match attr(k, "dir").unwrap_or("l") {
            "r" => Dir::Left,
            "d" => Dir::Up,
            "u" => Dir::Down,
            "horz" if t.kind == TransKind::Blinds => Dir::Down,
            _ => Dir::Right,
        };
    }
    t
}

fn read_anims(root: N, ids: &HashMap<String, Vec<Id>>, page: (f32, f32)) -> Vec<Anim> {
    let mut out: Vec<Anim> = vec![];
    let Some(t) = deep(root, "timing").next() else { return out };
    for c in deep(t, "cTn").filter(|c| attr(*c, "presetClass").is_some()) {
        let class = attr(c, "presetClass").unwrap_or("");
        let id = numb(c, "presetID").unwrap_or(0.0) as u32;
        let known = |class| PRESETS.iter().find(|p| p.1 == id && p.0.class() == class).map(|p| p.0);
        let mut by = (0.0, 0.0);
        let effect = match (class, id) {
            ("entr" | "exit", 47) => Effect::Rise,
            ("entr" | "exit", 53) => Effect::Zoom,
            ("entr" | "exit", 55) => Effect::Stretch,
            // What we don't have becomes a fade.
            ("entr" | "exit", _) => known(Class::Show).unwrap_or(Effect::Fade),
            ("emph", _) => match known(Class::Emphasis) {
                Some(e) => e,
                None => continue,
            },
            ("path", _) => {
                let Some(p) = deep(c, "animMotion").find_map(|m| attr(m, "path")) else { continue };
                let (closed, to) = read_path(p);
                by = (to.0 * page.0, to.1 * page.1);
                if closed { Effect::Circle } else { Effect::Move }
            }
            _ => continue,
        };
        let amount = match effect {
            Effect::Grow => deep(c, "by").find_map(|b| numb(b, "x")).map_or(1.5, |v| v / 100000.0).clamp(0.1, 4.0),
            Effect::Dim => deep(c, "strVal").find_map(|v| attr(v, "val")?.parse().ok()).unwrap_or(0.5f32).clamp(0.0, 1.0),
            _ => 1.0,
        };
        let repeat = match attr(c, "repeatCount") {
            Some("indefinite") => 100,
            _ => numb(c, "repeatCount").map_or(1, |v| (v / 1000.0).round().clamp(1.0, 100.0) as u32),
        };
        let sub = numb(c, "presetSubtype").unwrap_or(0.0) as u32;
        // The parts of an effect may start one after the other.
        let start = |k| path(k, &["stCondLst", "cond"]).and_then(|d| numb(d, "delay")).unwrap_or(0.0);
        let dur = deep(c, "cTn").filter_map(|k| Some(start(k) + numb(k, "dur")? * if flag(attr(k, "autoRev")) { 2.0 } else { 1.0 })).fold(0.0f32, f32::max) / 1000.0;
        let delay = path(c, &["stCondLst", "cond"]).and_then(|d| numb(d, "delay")).unwrap_or(0.0) / 1000.0;
        let trigger = match attr(c, "nodeType") {
            Some("withEffect") => Trigger::With,
            Some("afterEffect") => Trigger::After,
            _ => Trigger::Click,
        };
        let Some(targets) = deep(c, "spTgt").find_map(|s| ids.get(attr(s, "spid")?)) else { continue };
        // Single lines of a text; what is left of the shape, or parts of a chart, count as the whole.
        let lines = deep(c, "pRg").next().and_then(|r| Some((numb(r, "st")? as usize, numb(r, "end")? as usize)));
        let paras: Vec<Option<usize>> = match lines {
            Some((st, end)) if targets.len() == 1 => (st..=end.min(st + 200)).map(Some).collect(),
            _ => vec![None],
        };
        for (i, (target, para)) in targets.iter().flat_map(|t| paras.iter().map(move |p| (t, *p))).enumerate() {
            // Charts and groups that are built bit by bit become one effect for all of it.
            let same = |a: &Anim| (a.target, a.para, a.effect, a.exit) == (*target, para, effect, class == "exit");
            if effect.class() == Class::Show && out.iter().rev().find(|a| a.target == *target && a.para == para && a.effect.class() == Class::Show).is_some_and(same) {
                continue;
            }
            out.push(Anim {
                target: *target,
                para,
                repeat,
                amount,
                by,
                effect,
                exit: class == "exit",
                dir: if effect == Effect::Rise { if id == 47 { Dir::Up } else { Dir::Down } } else if effect.dirs().is_empty() { Dir::Left } else { SUBTYPES.iter().position(|s| *s == sub).map_or(Dir::Down, |i| [Dir::Left, Dir::Right, Dir::Up, Dir::Down][i]) },
                trigger: if i == 0 { trigger } else { Trigger::With },
                dur: dur.max(0.05),
                delay,
            });
        }
    }
    out
}

/// Where a motion path leads, in parts of the slide: its end or, if it comes back, its farthest point.
fn read_path(p: &str) -> (bool, (f32, f32)) {
    let mut points: Vec<(f32, f32)> = vec![];
    let mut closed = false;
    let mut start = 0;
    let mut nums: Vec<f32> = vec![];
    let (mut relative, mut each) = (false, 2);
    let mut take = |nums: &mut Vec<f32>, relative: bool, each: usize, start: usize| {
        for c in nums.chunks_exact(each).map(|c| &c[each - 2..]) {
            let o = if relative { points.get(start.wrapping_sub(1)).copied().unwrap_or_default() } else { (0.0, 0.0) };
            points.push((c[0] + o.0, c[1] + o.1));
        }
        nums.clear();
        points.len()
    };
    // Numbers may follow a letter without a space.
    let spaced: String = p.chars().flat_map(|c| if c.is_ascii_alphabetic() && !matches!(c, 'e') || c == ',' { vec![' ', if c == ',' { ' ' } else { c }, ' '] } else { vec![c] }).collect();
    for w in spaced.split_whitespace() {
        if let Ok(v) = w.parse::<f32>() {
            nums.push(v);
            continue;
        }
        start = take(&mut nums, relative, each, start);
        relative = w.chars().all(|c| c.is_ascii_lowercase());
        closed |= matches!(w, "Z" | "z");
        // Of a curve only its end lies on the path for sure.
        each = if matches!(w, "C" | "c") { 6 } else { 2 };
    }
    take(&mut nums, relative, each, start);
    let first = points.first().copied().unwrap_or_default();
    let from = |p: &(f32, f32)| (p.0 - first.0, p.1 - first.1);
    let size = |p: &(f32, f32)| p.0.hypot(p.1);
    let end = points.last().map(from).unwrap_or_default();
    let far = points.iter().map(from).max_by(|a, b| size(a).total_cmp(&size(b))).unwrap_or_default();
    closed |= size(&far) > 0.0 && size(&end) < size(&far) * 0.02;
    (closed, if closed { far } else { end })
}

fn read_theme(x: N, map: Option<N>) -> (Theme, [u8; 4], Vec<f32>) {
    let mut t = crate::layouts::themes().remove(1);
    let mut raw: HashMap<&str, [u8; 3]> = HashMap::new();
    for c in deep(x, "clrScheme").next().into_iter().flat_map(kids) {
        let v = kids(c).next().and_then(|k| attr(k, "lastClr").or(attr(k, "val"))).and_then(|v| u32::from_str_radix(v, 16).ok());
        if let Some(v) = v {
            raw.insert(c.tag_name().name(), [(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
    }
    let defaults = ["lt1", "dk1", "lt2", "dk2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
    let mapped: Vec<&str> = SCHEME.iter().zip(defaults).map(|(s, d)| map.and_then(|m| attr(m, s)).unwrap_or(d)).collect();
    for (i, m) in mapped.iter().enumerate() {
        if let Some(c) = raw.get(m) {
            t.colors[i] = *c;
        }
    }
    let at = |n: &str, d: usize| mapped.iter().position(|m| *m == n).unwrap_or(d) as u8;
    let idx = [at("dk1", 1), at("lt1", 0), at("dk2", 3), at("lt2", 2)];
    let font = |n: &'static str| deep(x, n).next().and_then(|f| kid(f, "latin")).and_then(|l| attr(l, "typeface")).filter(|f| !f.is_empty());
    if let Some(f) = font("majorFont") {
        t.heading = f.into();
    }
    if let Some(f) = font("minorFont") {
        t.body = f.into();
    }
    t.name = attr(x, "name").filter(|n| !n.is_empty()).unwrap_or("Imported").into();
    let widths = deep(x, "lnStyleLst").next().into_iter().flat_map(kids).filter_map(|l| pts(l, "w")).collect();
    (t, idx, widths)
}

pub fn read(bytes: &[u8]) -> Res<Document> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "This is not a PowerPoint (.pptx) file. Old .ppt files and files with a password can't be opened.".to_string())?;
    let names: Vec<String> = z.file_names().filter_map(|n| Some(n.ok()?.into_owned())).collect();
    let mut parts: HashMap<String, Part> = HashMap::new();
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    for n in &names {
        if n.starts_with("ppt/media/") {
            files.extend(read_entry(&mut z, n).map(|b| (n.clone(), b)));
        } else if n.ends_with(".xml") {
            parts.extend(load(&mut z, n).map(|p| (n.clone(), p)));
        }
    }
    fn parse(p: &Part) -> Option<Xml<'_>> {
        Xml::parse(&p.xml).ok()
    }
    // Parsed once, because slides share their layouts and masters.
    let xml: HashMap<&str, Xml> = parts.iter().filter_map(|(n, p)| Some((n.as_str(), parse(p)?))).collect();

    let pres_name = "ppt/presentation.xml";
    let (Some(pres), Some(px)) = (parts.get(pres_name), xml.get(pres_name)) else {
        return Err("The file has no presentation in it.".into());
    };
    let root = px.root_element();
    let mut doc = Document::default();
    if let Some(s) = kid(root, "sldSz") {
        (doc.width, doc.height) = (pts(s, "cx").unwrap_or(960.0), pts(s, "cy").unwrap_or(540.0));
    }
    doc.repeat = xml
        .get("ppt/presProps.xml")
        .and_then(|x| kid(x.root_element(), "showPr"))
        .and_then(|s| attr(s, "loop"))
        .is_some_and(|v| v == "1" || v == "true");
    let order: Vec<&str> = kid(root, "sldIdLst").into_iter().flat_map(kids).filter_map(|s| Some(pres.rels.get(rid(s, "id")?)?.target.as_str())).collect();
    let slide_ids: HashMap<String, Id> = order.iter().map(|t| (t.to_string(), new_id())).collect();
    let mut media = Media { files, keys: HashMap::new(), doc };
    let mut first_master: Option<String> = None;
    let mut slides = vec![];
    for name in &order {
        let (Some(part), Some(x)) = (parts.get(*name), xml.get(name)) else { continue };
        let lname = part.by_kind("/slideLayout");
        let lpart = lname.and_then(|n| parts.get(n));
        let mname = lpart.and_then(|p| p.by_kind("/slideMaster"));
        let mpart = mname.and_then(|n| parts.get(n));
        let node = |n: Option<&str>| n.and_then(|n| xml.get(n)).map(|x| x.root_element());
        let (layout, master) = (node(lname), node(mname));
        let tx = node(mpart.and_then(|p| p.by_kind("/theme")));
        let (theme, raw, line_widths) = match tx {
            Some(t) => read_theme(t, master.and_then(|m| kid(m, "clrMap"))),
            None => (crate::layouts::themes().remove(1), [1, 0, 3, 2], vec![]),
        };
        let main = first_master.get_or_insert_with(|| {
            media.doc.theme = Arc::new(theme.clone());
            mname.unwrap_or("").to_string()
        });
        let cx = Ctx { fixed: main != mname.unwrap_or(""), theme, raw, line_widths, layout, master, defaults: kid(root, "defaultTextStyle") };
        let sld = x.root_element();
        let mut slide = Slide { id: slide_ids[*name], ..Default::default() };
        slide.hidden = attr(sld, "show").is_some_and(|v| v == "0" || v == "false");
        slide.layout = match layout.and_then(|l| attr(l, "type")) {
            Some("title" | "ctrTitle") => Layout::Title,
            Some("obj" | "tx") => Layout::Content,
            Some("twoObj" | "twoTxTwoObj") => Layout::TwoContent,
            Some("secHead") => Layout::Section,
            Some("titleOnly") => Layout::TitleOnly,
            Some("objTx" | "picTx") => Layout::Caption,
            _ => Layout::Blank,
        };
        // Decorations of the master and layout sit below the slide's own content.
        let shown = |n: Option<N>| n.is_none_or(|n| attr(n, "showMasterSp") != Some("0"));
        let mut layers: Vec<(&Part, N, bool)> = vec![];
        if shown(Some(sld)) {
            if shown(layout) {
                layers.extend(mpart.zip(master).map(|(p, n)| (p, n, true)));
            }
            layers.extend(lpart.zip(layout).map(|(p, n)| (p, n, true)));
        }
        layers.push((part, sld, false));
        let mut ids = HashMap::new();
        for (p, n, background) in layers {
            let mut r = Reader { cx: &cx, part: p, media: &mut media, parts: &parts, slide_ids: &slide_ids, ids: HashMap::new(), diagrams: 0, background };
            if let Some(tree) = path(n, &["cSld", "spTree"]) {
                r.tree(tree, &mut slide.elements);
            }
            ids = r.ids;
        }
        for (p, n) in [Some((part, sld)), lpart.zip(layout), mpart.zip(master)].into_iter().flatten() {
            let Some(bg) = path(n, &["cSld", "bg"]) else { continue };
            let f = match (kid(bg, "bgPr"), kid(bg, "bgRef")) {
                (Some(b), _) => cx.fill(b, p, &mut media),
                (_, Some(r)) => cx.color(r).map(Fill::Solid),
                _ => None,
            };
            slide.background = f.filter(|f| *f != Fill::Solid(Color::theme(BG)) && *f != Fill::None);
            break;
        }
        slide.transition = read_transition(sld);
        slide.anims = read_anims(sld, &ids, (media.doc.width, media.doc.height));
        if let Some(n) = node(part.by_kind("/notesSlide")) {
            let body = deep(n, "sp").find(|s| deep(*s, "ph").any(|p| attr(p, "type") == Some("body")));
            slide.notes = body
                .and_then(|b| kid(b, "txBody"))
                .map(|t| kids(t).filter(|p| p.tag_name().name() == "p").map(|p| deep(p, "t").filter_map(|t| t.text()).collect::<String>()).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default();
        }
        slides.push(Arc::new(slide));
    }
    drop(xml);
    let mut doc = media.doc;
    doc.slides = slides;
    sanitize(&mut doc);
    Ok(doc)
}
