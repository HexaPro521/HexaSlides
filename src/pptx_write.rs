//! PowerPoint export (Office Open XML).
use crate::geom;
use crate::layouts::{LAYOUTS, placeholders};
use crate::model::*;
use crate::motion;
use crate::render::{Renderer, cover, footer_items, indent};
use crate::storage::Res;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CT: &str = "application/vnd.openxmlformats-officedocument";
const EMPTY_TREE: &str = r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\t' | '\n' => o.push(c),
            c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => o.push(c),
        }
    }
    o
}
fn emu(v: f32) -> i64 {
    (v as f64 * 12700.0).round() as i64
}
fn pct(v: f32) -> i64 {
    (v as f64 * 100000.0).round() as i64
}
fn deg(v: f32) -> i64 {
    (v.rem_euclid(360.0) as f64 * 60000.0).round() as i64
}

pub const SCHEME: [&str; 10] = ["bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];

fn color(c: Color, alpha: f32) -> String {
    let mut m = String::new();
    if c.shade > 0.001 {
        let _ = write!(m, r#"<a:lumMod val="{}"/><a:lumOff val="{}"/>"#, pct(1.0 - c.shade), pct(c.shade));
    } else if c.shade < -0.001 {
        let _ = write!(m, r#"<a:lumMod val="{}"/>"#, pct(1.0 + c.shade));
    }
    let a = c.alpha * alpha;
    if a < 0.999 {
        let _ = write!(m, r#"<a:alpha val="{}"/>"#, pct(a.max(0.0)));
    }
    match c.base {
        ColorBase::Theme(i) => format!(r#"<a:schemeClr val="{}">{m}</a:schemeClr>"#, SCHEME[(i as usize).min(9)]),
        ColorBase::Rgb(r, g, b) => format!(r#"<a:srgbClr val="{r:02X}{g:02X}{b:02X}">{m}</a:srgbClr>"#),
    }
}
fn solid(c: Color, alpha: f32) -> String {
    format!("<a:solidFill>{}</a:solidFill>", color(c, alpha))
}

/// Relationships of one part.
#[derive(Default)]
struct Rels(Vec<(String, String, bool)>);
impl Rels {
    fn add(&mut self, kind: &str, target: &str) -> String {
        self.push(kind, target, false)
    }
    fn push(&mut self, kind: &str, target: &str, external: bool) -> String {
        let kind = format!("{REL}/{kind}");
        let i = self.0.iter().position(|r| r.0 == kind && r.1 == target).unwrap_or_else(|| {
            self.0.push((kind, target.into(), external));
            self.0.len() - 1
        });
        format!("rId{}", i + 1)
    }
    fn xml(&self) -> String {
        let mut s = format!(r#"{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#);
        for (i, (k, t, ext)) in self.0.iter().enumerate() {
            let mode = if *ext { r#" TargetMode="External""# } else { "" };
            let _ = write!(s, r#"<Relationship Id="rId{}" Type="{k}" Target="{}"{mode}/>"#, i + 1, esc(t));
        }
        s + "</Relationships>"
    }
}

struct Pkg<'a> {
    doc: &'a Document,
    r: Renderer,
    files: Vec<(String, Vec<u8>)>,
    types: BTreeMap<String, String>,
    charts: usize,
    media: BTreeMap<String, String>,
    /// Placeholder index of each element, matching the slide's layout.
    ph_idx: HashMap<Id, usize>,
}

impl Pkg<'_> {
    fn part(&mut self, path: &str, content_type: &str, xml: String) {
        self.types.insert(format!("/{path}"), content_type.into());
        self.files.push((path.into(), xml.into_bytes()));
    }
    fn rels(&mut self, path: &str, rels: &Rels) {
        let (dir, name) = path.rsplit_once('/').unwrap();
        self.files.push((format!("{dir}/_rels/{name}.rels"), rels.xml().into_bytes()));
    }

    fn blip(&mut self, key: &str, rels: &mut Rels, alpha: f32) -> Option<String> {
        let bytes = self.doc.media.get(key)?;
        let name = match self.media.get(key) {
            Some(n) => n.clone(),
            None => {
                let ext = key.rsplit('.').next().unwrap_or("png");
                let n = format!("image{}.{ext}", self.media.len() + 1);
                self.files.push((format!("ppt/media/{n}"), bytes.to_vec()));
                self.media.insert(key.into(), n.clone());
                n
            }
        };
        let id = rels.add("image", &format!("../media/{name}"));
        let a = if alpha < 0.999 { format!(r#"<a:alphaModFix amt="{}"/>"#, pct(alpha)) } else { String::new() };
        Some(format!(r#"<a:blip r:embed="{id}">{a}</a:blip>"#))
    }

    fn fill(&mut self, f: &Fill, w: f32, h: f32, alpha: f32, rels: &mut Rels) -> String {
        match f {
            Fill::None => "<a:noFill/>".into(),
            Fill::Solid(c) => solid(*c, alpha),
            Fill::Gradient { stops, angle, radial } => {
                let gs: String = stops.iter().map(|(p, c)| format!(r#"<a:gs pos="{}">{}</a:gs>"#, pct(*p), color(*c, alpha))).collect();
                let dir = if *radial {
                    r#"<a:path path="circle"><a:fillToRect l="50000" t="50000" r="50000" b="50000"/></a:path>"#.into()
                } else {
                    format!(r#"<a:lin ang="{}" scaled="0"/>"#, deg(*angle))
                };
                format!(r#"<a:gradFill rotWithShape="1"><a:gsLst>{gs}</a:gsLst>{dir}</a:gradFill>"#)
            }
            Fill::Picture(k) => {
                let crop = self.doc.media.get(k).and_then(|b| crate::render::decode(b)).map_or([0.0; 4], |i| cover(i.width() as f32, i.height() as f32, w, h));
                match self.blip(k, rels, alpha) {
                    Some(b) => format!(r#"<a:blipFill dpi="0" rotWithShape="1">{b}{}<a:stretch><a:fillRect/></a:stretch></a:blipFill>"#, src_rect(crop)),
                    None => "<a:noFill/>".into(),
                }
            }
        }
    }

    // ---------- text ----------

    fn run(&self, r: &Run, alpha: f32) -> String {
        let s = &r.style;
        let props = |tag: &str| self.run_props(s, alpha, tag);
        let mut out = String::new();
        for (i, line) in r.text.split('\u{2028}').enumerate() {
            if i > 0 {
                let _ = write!(out, "<a:br>{}</a:br>", props("a:rPr"));
            }
            for (j, piece) in line.split(SLIDE_NUMBER).enumerate() {
                if j > 0 {
                    let _ = write!(out, r#"<a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum">{}<a:t>{SLIDE_NUMBER}</a:t></a:fld>"#, props("a:rPr"));
                }
                if !piece.is_empty() {
                    let _ = write!(out, "<a:r>{}<a:t>{}</a:t></a:r>", props("a:rPr"), esc(piece));
                }
            }
        }
        out
    }
    fn run_props(&self, s: &TextStyle, alpha: f32, tag: &str) -> String {
        let mut a = format!(r#" lang="en-US" sz="{}" b="{}" i="{}""#, ((s.size * 100.0).round() as i64).clamp(100, 400000), s.bold as u8, s.italic as u8);
        if s.underline {
            a += r#" u="sng""#;
        }
        if s.strike {
            a += r#" strike="sngStrike""#;
        }
        match s.script {
            1 => a += r#" baseline="30000""#,
            -1 => a += r#" baseline="-25000""#,
            _ => {}
        }
        let hl = s.highlight.map(|c| format!("<a:highlight>{}</a:highlight>", color(c, 1.0))).unwrap_or_default();
        let f = match &s.font {
            Font::Heading => "+mj-lt".into(),
            Font::Body => "+mn-lt".into(),
            Font::Named(n) => esc(n),
        };
        format!(r#"<{tag}{a} dirty="0">{}{hl}<a:latin typeface="{f}"/></{tag}>"#, solid(s.color, alpha))
    }

    fn paras(&self, t: &TextBody, alpha: f32) -> String {
        let mut out = String::new();
        for p in &t.paras {
            let first = &p.runs[0].style;
            let (margin, hang) = indent(p, first.size);
            let algn = ["l", "ctr", "r", "just"][p.align as usize];
            let _ = write!(out, r#"<a:p><a:pPr marL="{}" indent="{}" lvl="{}" algn="{algn}">"#, emu(margin), emu(-hang), p.level.min(8));
            let _ = write!(out, r#"<a:lnSpc><a:spcPct val="{}"/></a:lnSpc>"#, pct(p.line));
            let _ = write!(out, r#"<a:spcBef><a:spcPts val="{}"/></a:spcBef><a:spcAft><a:spcPts val="{}"/></a:spcAft>"#, (p.before * 100.0) as i64, (p.after * 100.0) as i64);
            match &p.list {
                List::None => out += "<a:buNone/>",
                List::Bullet(b) => {
                    let _ = write!(out, r#"<a:buFont typeface="Arial"/><a:buChar char="{}"/>"#, esc(b));
                }
                List::Number => out += r#"<a:buFont typeface="+mj-lt"/><a:buAutoNum type="arabicPeriod"/>"#,
            }
            out += "</a:pPr>";
            p.runs.iter().for_each(|r| out += &self.run(r, alpha));
            out += &self.run_props(&p.runs.last().unwrap().style, alpha, "a:endParaRPr");
            out += "</a:p>";
        }
        out
    }

    fn text(&self, s: &Shape, e: &Element, tag: &str) -> String {
        let t = &s.text;
        let anchor = ["t", "ctr", "b"][t.anchor as usize];
        let fit = if t.shrink {
            let k = self.r.lay_shape(self.doc, t, s, e.w, e.h).map_or(1.0, |l| l.scale);
            if k < 0.999 { format!(r#"<a:normAutofit fontScale="{}"/>"#, pct(k)) } else { "<a:normAutofit/>".into() }
        } else {
            "<a:noAutofit/>".into()
        };
        let [l, tp, r, b] = t.inset.map(emu);
        format!(
            r#"<{tag}><a:bodyPr vert="horz" wrap="square" lIns="{l}" tIns="{tp}" rIns="{r}" bIns="{b}" rtlCol="0" anchor="{anchor}">{fit}</a:bodyPr><a:lstStyle/>{}</{tag}>"#,
            self.paras(t, e.opacity)
        )
    }

    // ---------- elements ----------

    fn nv_props(&self, e: &Element, id: usize, rels: &mut Rels, slides: &HashMap<Id, usize>) -> String {
        let name = if e.name.is_empty() { format!("{} {id}", e.describe().split(':').next().unwrap_or("Shape")) } else { e.name.clone() };
        let link = match &e.link {
            Some(Link::Url(u)) if !u.trim().is_empty() => format!(r#"<a:hlinkClick r:id="{}"/>"#, rels.push("hyperlink", u.trim(), true)),
            Some(Link::Slide(s)) => slides.get(s).map_or(String::new(), |n| {
                format!(r#"<a:hlinkClick r:id="{}" action="ppaction://hlinksldjump"/>"#, rels.add("slide", &format!("slide{}.xml", n + 1)))
            }),
            Some(Link::Next) => r#"<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide"/>"#.into(),
            Some(Link::Prev) => r#"<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=previousslide"/>"#.into(),
            _ => String::new(),
        };
        format!(r#"<p:cNvPr id="{id}" name="{}" descr="{}">{link}</p:cNvPr>"#, esc(&name), esc(&e.alt))
    }

    fn element(&mut self, e: &Element, id: usize, rels: &mut Rels, slides: &HashMap<Id, usize>) -> String {
        let nv = self.nv_props(e, id, rels, slides);
        let xf = xfrm(e, "a:xfrm");
        let fx = shadow(e);
        match &e.kind {
            Kind::Shape(s) => {
                let g = geometry(&s.geom, s.adj, e.w, e.h);
                let ln = line(&s.stroke, e.opacity);
                if s.geom == Geom::Line {
                    return format!(r#"<p:cxnSp><p:nvCxnSpPr>{nv}<p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr>{xf}{g}{ln}{fx}</p:spPr></p:cxnSp>"#);
                }
                // PowerPoint would fill an arc like a slice of pie; here arcs are open lines.
                let fill = self.fill(if s.geom == Geom::Arc { &Fill::None } else { &s.fill }, e.w, e.h, e.opacity, rels);
                let ph = e.placeholder.map(|p| ph(p, self.ph_idx.get(&e.id).copied().unwrap_or(0))).unwrap_or_default();
                let tx = if s.fill == Fill::None && s.geom == Geom::Rect && e.placeholder.is_none() { r#" txBox="1""# } else { "" };
                let lock = if e.locked { r#"<a:spLocks noMove="1" noResize="1"/>"# } else { "" };
                format!(
                    r#"<p:sp><p:nvSpPr>{nv}<p:cNvSpPr{tx}>{lock}</p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr>{xf}{g}{fill}{ln}{fx}</p:spPr>{}</p:sp>"#,
                    self.text(s, e, "p:txBody")
                )
            }
            Kind::Picture(p) => {
                let Some(blip) = self.blip(&p.media, rels, e.opacity) else { return String::new() };
                let g = geometry(&p.geom, p.adj, e.w, e.h);
                let ln = line(&p.stroke, e.opacity);
                format!(
                    r#"<p:pic><p:nvPicPr>{nv}<p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill>{blip}{}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{xf}{g}{ln}{fx}</p:spPr></p:pic>"#,
                    src_rect(p.crop)
                )
            }
            Kind::Table(t) => {
                let body = self.table(t, e, rels);
                frame(&nv, &xfrm(e, "p:xfrm"), "http://schemas.openxmlformats.org/drawingml/2006/table", &body)
            }
            Kind::Chart(c) => {
                self.charts += 1;
                let n = self.charts;
                let mut cr = Rels::default();
                cr.add("package", &format!("../embeddings/chart{n}.xlsx"));
                let path = format!("ppt/charts/chart{n}.xml");
                let xml = chart(c);
                self.part(&path, &format!("{CT}.drawingml.chart+xml"), xml);
                self.rels(&path, &cr);
                self.files.push((format!("ppt/embeddings/chart{n}.xlsx"), workbook(c)));
                let rid = rels.add("chart", &format!("../charts/chart{n}.xml"));
                let body = format!(r#"<c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="{rid}"/>"#);
                frame(&nv, &xfrm(e, "p:xfrm"), "http://schemas.openxmlformats.org/drawingml/2006/chart", &body)
            }
        }
    }

    fn table(&mut self, t: &Table, e: &Element, rels: &mut Rels) -> String {
        let rows = self.r.table_rows(self.doc, t);
        let mut s = format!(r#"<a:tbl><a:tblPr firstRow="{}" bandRow="{}"/><a:tblGrid>"#, t.header as u8, t.banded as u8);
        t.cols.iter().for_each(|c| s += &format!(r#"<a:gridCol w="{}"/>"#, emu(*c)));
        s += "</a:tblGrid>";
        for (r, row) in t.cells.iter().enumerate() {
            let _ = write!(s, r#"<a:tr h="{}">"#, emu(rows[r]));
            for (c, cell) in row.iter().enumerate() {
                let mut at = String::new();
                if cell.span.0 > 1 {
                    let _ = write!(at, r#" gridSpan="{}""#, cell.span.0);
                }
                if cell.span.1 > 1 {
                    let _ = write!(at, r#" rowSpan="{}""#, cell.span.1);
                }
                if cell.span.0 == 0 {
                    // Find the cell that covers this one.
                    for (rr, prow) in t.cells.iter().enumerate().take(r + 1) {
                        for (cc, p) in prow.iter().enumerate().take(c + 1) {
                            if rr + p.span.1 > r && cc + p.span.0 > c && p.span.0 > 0 {
                                if cc < c {
                                    at += r#" hMerge="1""#;
                                }
                                if rr < r {
                                    at += r#" vMerge="1""#;
                                }
                            }
                        }
                    }
                }
                let anchor = ["t", "ctr", "b"][cell.text.anchor as usize];
                let [l, tp, rt, b] = cell.text.inset.map(emu);
                let border: String = ["lnL", "lnR", "lnT", "lnB"].iter().map(|n| line_tag(&t.border, e.opacity, n)).collect();
                let fill = self.fill(&t.cell_fill(r, c), 100.0, 100.0, e.opacity, rels);
                let _ = write!(
                    s,
                    r#"<a:tc{at}><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody><a:tcPr marL="{l}" marR="{rt}" marT="{tp}" marB="{b}" anchor="{anchor}">{border}{fill}</a:tcPr></a:tc>"#,
                    self.paras(&cell.text, e.opacity)
                );
            }
            s += "</a:tr>";
        }
        s + "</a:tbl>"
    }

    fn slide(&mut self, i: usize, slides: &HashMap<Id, usize>) -> (String, Rels) {
        let slide = self.doc.slides[i].clone();
        let mut rels = Rels::default();
        let l = LAYOUTS.iter().position(|l| l.0 == slide.layout).unwrap_or(0);
        rels.add("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", l + 1));
        let mut slots: Vec<_> = placeholders(self.doc, slide.layout).iter().enumerate().map(|(n, e)| (n + 9, e.placeholder)).collect();
        for e in slide.elements.iter().filter(|e| e.placeholder.is_some()) {
            if let Some(i) = slots.iter().position(|s| s.1 == e.placeholder) {
                self.ph_idx.insert(e.id, slots.remove(i).0);
            }
        }
        let mut tree = String::new();
        let mut spid: HashMap<Id, (usize, bool)> = HashMap::new();
        let mut next = 2;
        let (mut n, els) = (0, &slide.elements);
        while n < els.len() {
            let len = match els[n].group {
                Some(g) => els[n..].iter().take_while(|e| e.group == Some(g)).count(),
                None => 1,
            };
            if len > 1 {
                let gid = next;
                next += 1;
                let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
                for e in &els[n..n + len] {
                    let q = e.bounds();
                    b = [b[0].min(q[0]), b[1].min(q[1]), b[2].max(q[2]), b[3].max(q[3])];
                }
                let (x, y, w, h) = (emu(b[0]), emu(b[1]), emu(b[2] - b[0]), emu(b[3] - b[1]));
                let _ = write!(
                    tree,
                    r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{gid}" name="Group {gid}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/></a:xfrm></p:grpSpPr>"#
                );
                for e in &els[n..n + len] {
                    // PowerPoint keeps neither placeholders nor animated members inside groups.
                    let mut e = e.clone();
                    e.placeholder = None;
                    tree += &self.element(&e, next, &mut rels, slides);
                    spid.insert(e.id, (gid, true));
                    next += 1;
                }
                tree += "</p:grpSp>";
            } else {
                tree += &self.element(&els[n], next, &mut rels, slides);
                spid.insert(els[n].id, (next, false));
                next += 1;
            }
            n += len;
        }
        for (text, x, y, w, h, align, size) in footer_items(self.doc, i, &slide) {
            let text = if align == Align::Right { SLIDE_NUMBER } else { &text };
            let style = TextStyle { size, color: Color::theme(TX2), ..Default::default() };
            let mut e = Element::text_box(text, style, x, y, w, h);
            e.name = if align == Align::Right { "Slide number".into() } else { "Footer".into() };
            if let Kind::Shape(s) = &mut e.kind {
                s.text.paras[0].align = align;
                s.text.anchor = Anchor::Middle;
                s.text.inset = [0.0; 4];
            }
            tree += &self.element(&e, next, &mut rels, slides);
            next += 1;
        }
        let bg = match &slide.background {
            Some(f) if *f != Fill::None => {
                let (w, h) = (self.doc.width, self.doc.height);
                format!("<p:bg><p:bgPr>{}<a:effectLst/></p:bgPr></p:bg>", self.fill(f, w, h, 1.0, &mut rels))
            }
            _ => String::new(),
        };
        let show = if slide.hidden { r#" show="0""# } else { "" };
        let xml = format!(
            r#"{HEAD}<p:sld {NS}{show}><p:cSld>{bg}<p:spTree>{EMPTY_TREE}{tree}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>{}{}</p:sld>"#,
            transition(&slide.transition),
            timing(&slide, &spid, (self.doc.width, self.doc.height))
        );
        (xml, rels)
    }
}

fn frame(nv: &str, xf: &str, uri: &str, body: &str) -> String {
    format!(r#"<p:graphicFrame><p:nvGraphicFramePr>{nv}<p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{xf}<a:graphic><a:graphicData uri="{uri}">{body}</a:graphicData></a:graphic></p:graphicFrame>"#)
}

fn ph(p: Placeholder, idx: usize) -> String {
    match p {
        Placeholder::Title => r#"<p:ph type="title"/>"#.into(),
        // The index ties a slide's placeholder to the one in its layout.
        _ if idx == 0 => String::new(),
        Placeholder::Subtitle => format!(r#"<p:ph type="subTitle" idx="{idx}"/>"#),
        Placeholder::Body => format!(r#"<p:ph idx="{idx}"/>"#),
    }
}

fn src_rect(c: [f32; 4]) -> String {
    if c.iter().all(|v| v.abs() < 1e-5) {
        return String::new();
    }
    format!(r#"<a:srcRect l="{}" t="{}" r="{}" b="{}"/>"#, pct(c[0]), pct(c[1]), pct(c[2]), pct(c[3]))
}

fn xfrm(e: &Element, tag: &str) -> String {
    let mut a = String::new();
    if e.rot.rem_euclid(360.0) != 0.0 {
        let _ = write!(a, r#" rot="{}""#, deg(e.rot));
    }
    if e.flip_h {
        a += r#" flipH="1""#;
    }
    if e.flip_v {
        a += r#" flipV="1""#;
    }
    format!(r#"<{tag}{a}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{tag}>"#, emu(e.x), emu(e.y), emu(e.w).max(0), emu(e.h).max(0))
}

fn shadow(e: &Element) -> String {
    e.shadow.as_ref().map_or(String::new(), |s| {
        format!(
            r#"<a:effectLst><a:outerShdw blurRad="{}" dist="{}" dir="{}" algn="ctr" rotWithShape="0">{}</a:outerShdw></a:effectLst>"#,
            emu(s.blur),
            emu(s.dist),
            deg(s.angle),
            color(s.color, e.opacity)
        )
    })
}

fn line(s: &Stroke, alpha: f32) -> String {
    line_tag(s, alpha, "ln")
}
fn line_tag(s: &Stroke, alpha: f32, tag: &str) -> String {
    let Some(c) = s.color.filter(|_| s.width > 0.0) else { return format!("<a:{tag}><a:noFill/></a:{tag}>") };
    let dash = ["solid", "dash", "sysDot", "dashDot", "lgDash"][s.dash as usize];
    let head = |h: Head| ["none", "triangle", "arrow", "oval", "diamond"][h as usize];
    format!(
        r#"<a:{tag} w="{}">{}<a:prstDash val="{dash}"/><a:round/><a:headEnd type="{}"/><a:tailEnd type="{}"/></a:{tag}>"#,
        emu(s.width),
        solid(c, alpha),
        head(s.start),
        head(s.end)
    )
}

fn geometry(g: &Geom, adj: Option<f32>, w: f32, h: f32) -> String {
    if let Geom::Custom(p) = g {
        let (w, h) = (w.max(0.01), h.max(0.01));
        let pt = |x: f32, y: f32| format!(r#"<a:pt x="{}" y="{}"/>"#, emu(x), emu(y));
        let mut s = String::new();
        for c in geom::scale(p, w, h) {
            s += &match c {
                PathCmd::M(x, y) => format!("<a:moveTo>{}</a:moveTo>", pt(x, y)),
                PathCmd::L(x, y) => format!("<a:lnTo>{}</a:lnTo>", pt(x, y)),
                PathCmd::C(a, b, c, d, x, y) => format!("<a:cubicBezTo>{}{}{}</a:cubicBezTo>", pt(a, b), pt(c, d), pt(x, y)),
                PathCmd::Z => "<a:close/>".into(),
            };
        }
        return format!(
            r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="{}" h="{}">{s}</a:path></a:pathLst></a:custGeom>"#,
            emu(w),
            emu(h)
        );
    }
    let name = geom::SHAPES.iter().find(|s| s.0 == *g).map_or("line", |s| s.2);
    let mut av = String::new();
    if let Some(a) = adj {
        let key = match g {
            Geom::ArrowRight | Geom::ArrowLeft | Geom::ArrowUp | Geom::ArrowDown | Geom::ArrowLeftRight => {
                av += r#"<a:gd name="adj1" fmla="val 50000"/>"#;
                "adj2"
            }
            Geom::Frame => "adj1",
            _ => "adj",
        };
        let _ = write!(av, r#"<a:gd name="{key}" fmla="val {}"/>"#, pct(a));
    }
    format!(r#"<a:prstGeom prst="{name}"><a:avLst>{av}</a:avLst></a:prstGeom>"#)
}

// ---------- motion ----------

fn transition(t: &Transition) -> String {
    let adv = t.auto.map_or(String::new(), |s| format!(r#" advTm="{}""#, (s * 1000.0) as i64));
    // Our direction is the side the new slide comes from; PowerPoint's is where it moves to.
    let d = ["r", "l", "d", "u"][t.dir as usize];
    let body = match t.kind {
        TransKind::None if t.auto.is_none() => return String::new(),
        TransKind::None => String::new(),
        TransKind::Fade => "<p:fade/>".into(),
        TransKind::Push => format!(r#"<p:push dir="{d}"/>"#),
        TransKind::Wipe => format!(r#"<p:wipe dir="{d}"/>"#),
        TransKind::Cover => format!(r#"<p:cover dir="{d}"/>"#),
        TransKind::Uncover => format!(r#"<p:pull dir="{d}"/>"#),
        TransKind::Split => r#"<p:split orient="vert" dir="out"/>"#.into(),
        TransKind::Zoom => r#"<p:zoom dir="in"/>"#.into(),
        TransKind::Circle => "<p:circle/>".into(),
        TransKind::Clock => r#"<p:wheel spokes="1"/>"#.into(),
        // PowerPoint only knows which way the slats lie.
        TransKind::Blinds => format!(r#"<p:blinds dir="{}"/>"#, if matches!(t.dir, Dir::Left | Dir::Right) { "vert" } else { "horz" }),
        TransKind::Checker => r#"<p:checker dir="horz"/>"#.into(),
        TransKind::Dissolve => "<p:dissolve/>".into(),
        TransKind::Flip => format!(r#"<p14:flip dir="{}"/>"#, if matches!(t.dir, Dir::Left | Dir::Up) { "r" } else { "l" }),
        TransKind::Morph => r#"<p159:morph option="byObject"/>"#.into(),
    };
    let ms = (t.dur * 1000.0) as i64;
    // Older versions fall back to a fade for what they don't know.
    let plain = if matches!(t.kind, TransKind::Flip | TransKind::Morph) { "<p:fade/>" } else { &body };
    if t.kind == TransKind::Morph {
        return format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p159="http://schemas.microsoft.com/office/powerpoint/2015/09/main" Requires="p159"><p:transition spd="slow" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" p14:dur="{ms}"{adv}>{body}</p:transition></mc:Choice><mc:Fallback><p:transition spd="slow"{adv}>{plain}</p:transition></mc:Fallback></mc:AlternateContent>"#
        );
    }
    format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14"><p:transition spd="med" p14:dur="{ms}"{adv}>{body}</p:transition></mc:Choice><mc:Fallback><p:transition spd="med"{adv}>{plain}</p:transition></mc:Fallback></mc:AlternateContent>"#
    )
}

/// PowerPoint's numbers for the effects; each class counts for itself.
pub const PRESETS: [(Effect, u32); 18] = [
    (Effect::Appear, 1),
    (Effect::Fade, 10),
    (Effect::Fly, 2),
    (Effect::Wipe, 22),
    (Effect::Zoom, 23),
    (Effect::Rise, 42),
    (Effect::Bounce, 26),
    (Effect::Turn, 31),
    (Effect::Stretch, 17),
    (Effect::Split, 16),
    (Effect::Pulse, 26),
    (Effect::Spin, 8),
    (Effect::Grow, 6),
    (Effect::Shake, 32),
    (Effect::Blink, 35),
    (Effect::Dim, 9),
    (Effect::Move, 0),
    (Effect::Circle, 1),
];
/// PowerPoint's subtype numbers for left, right, up and down.
pub const SUBTYPES: [u32; 4] = [8, 2, 1, 4];

/// `spid` has the number of each element's shape, and whether that is a group with others in it.
fn timing(slide: &Slide, spid: &HashMap<Id, (usize, bool)>, page: (f32, f32)) -> String {
    let steps = slide.steps();
    if steps.iter().all(Vec::is_empty) {
        return String::new();
    }
    let mut id = 2;
    let mut next = || {
        id += 1;
        id
    };
    let mut body = String::new();
    // Texts that are animated line by line.
    let mut builds = vec![];
    for (k, step) in steps.iter().enumerate() {
        if step.is_empty() {
            continue;
        }
        let auto = if k == 0 { r#"<p:cond evt="onBegin" delay="0"><p:tn val="2"/></p:cond>"# } else { "" };
        let _ = write!(body, r#"<p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/>{auto}</p:stCondLst><p:childTnLst>"#, next());
        // "After" effects open a new group that starts when everything before it has ended.
        let mut groups: Vec<(f32, Vec<usize>)> = vec![];
        for (i, start) in step {
            let a = &slide.anims[*i];
            if groups.is_empty() || a.trigger == Trigger::After {
                groups.push((start - a.delay, vec![]));
            }
            groups.last_mut().unwrap().1.push(*i);
        }
        for (start, members) in groups {
            let _ = write!(body, r#"<p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="{}"/></p:stCondLst><p:childTnLst>"#, next(), ms(start));
            for i in members {
                let a = &slide.anims[i];
                if let Some((sp, group)) = spid.get(&a.target) {
                    // Lines of text can't be animated inside a group; the first one stands for all.
                    if *group && a.para.is_some() && slide.anims[..i].iter().any(|b| b.para.is_some() && (b.target, b.effect, b.exit) == (a.target, a.effect, a.exit)) {
                        continue;
                    }
                    let para = a.para.filter(|_| !group);
                    if para.is_some() && !builds.contains(sp) {
                        builds.push(*sp);
                    }
                    effect(&mut body, a, *sp, para, page, &mut next);
                }
            }
            body += "</p:childTnLst></p:cTn></p:par>";
        }
        body += "</p:childTnLst></p:cTn></p:par>";
    }
    let mut list: String = builds.iter().map(|sp| format!(r#"<p:bldP spid="{sp}" grpId="0" build="p"/>"#)).collect();
    if !list.is_empty() {
        list = format!("<p:bldLst>{list}</p:bldLst>");
    }
    format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{body}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst>{list}</p:timing>"#
    )
}
fn ms(s: f32) -> i64 {
    (s * 1000.0).round() as i64
}

fn effect(o: &mut String, a: &Anim, sp: usize, para: Option<usize>, page: (f32, f32), next: &mut impl FnMut() -> i32) {
    let show = a.effect.class() == Class::Show;
    let class = match a.effect.class() {
        Class::Emphasis => "emph",
        Class::Path => "path",
        Class::Show => if a.exit { "exit" } else { "entr" },
    };
    let mut preset = PRESETS.iter().find(|p| p.0 == a.effect).unwrap().1;
    if a.effect == Effect::Rise && a.dir == Dir::Up {
        preset = 47;
    }
    let sub = match a.effect {
        Effect::Fly | Effect::Wipe => SUBTYPES[a.dir as usize],
        Effect::Zoom => if a.exit { 32 } else { 16 },
        Effect::Split => if a.exit { 21 } else { 37 },
        Effect::Stretch => 10,
        _ => 0,
    };
    let node = match a.trigger {
        Trigger::Click => "clickEffect",
        Trigger::With => "withEffect",
        Trigger::After => "afterEffect",
    };
    let dur = ms(if a.effect == Effect::Appear { 0.0 } else { a.dur }).max(1);
    let tgt = match para {
        Some(p) => format!(r#"<p:tgtEl><p:spTgt spid="{sp}"><p:txEl><p:pRg st="{p}" end="{p}"/></p:txEl></p:spTgt></p:tgtEl>"#),
        None => format!(r#"<p:tgtEl><p:spTgt spid="{sp}"/></p:tgtEl>"#),
    };
    let mut more = String::new();
    if para.is_some() {
        more += r#" grpId="0""#;
    }
    if a.repeat > 1 {
        let _ = write!(more, r#" repeatCount="{}""#, a.repeat * 1000);
    }
    if a.effect.class() == Class::Path {
        more += r#" accel="50000" decel="50000""#;
    }
    let _ = write!(
        o,
        r#"<p:par><p:cTn id="{}" presetID="{preset}" presetClass="{class}" presetSubtype="{sub}"{more} fill="hold" nodeType="{node}"><p:stCondLst><p:cond delay="{}"/></p:stCondLst><p:childTnLst>"#,
        next(),
        ms(a.delay)
    );
    let set = |o: &mut String, next: &mut dyn FnMut() -> i32| {
        let (delay, val) = if a.exit { (dur - 1, "hidden") } else { (0, "visible") };
        let _ = write!(
            o,
            r#"<p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst></p:cTn>{tgt}<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="{val}"/></p:to></p:set>"#,
            next()
        );
    };
    if show && !a.exit {
        set(o, next);
    }
    // Values of an attribute at moments from 0 to 1, as for coming in; leaving plays them backwards.
    let anim = |o: &mut String, next: &mut dyn FnMut() -> i32, attr: &str, points: &[(f32, String)]| {
        let mut points: Vec<(f32, &str)> = points.iter().map(|(t, v)| (if a.exit { 1.0 - t } else { *t }, v.as_str())).collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut list = String::new();
        for (t, v) in points {
            let v = if v.parse::<f32>().is_ok() { format!(r#"<p:fltVal val="{v}"/>"#) } else { format!(r#"<p:strVal val="{v}"/>"#) };
            let _ = write!(list, r#"<p:tav tm="{}"><p:val>{v}</p:val></p:tav>"#, (t * 100000.0).round());
        }
        let _ = write!(
            o,
            r#"<p:anim calcmode="lin" valueType="num"><p:cBhvr additive="base"><p:cTn id="{}" dur="{dur}" fill="hold"/>{tgt}<p:attrNameLst><p:attrName>{attr}</p:attrName></p:attrNameLst></p:cBhvr><p:tavLst>{list}</p:tavLst></p:anim>"#,
            next()
        );
    };
    let ends = |a: &str, b: &str| [(0.0, a.to_string()), (1.0, b.to_string())];
    let filter = |o: &mut String, next: &mut dyn FnMut() -> i32, f: &str| {
        let io = if a.exit { "out" } else { "in" };
        let _ = write!(o, r#"<p:animEffect transition="{io}" filter="{f}"><p:cBhvr><p:cTn id="{}" dur="{dur}"/>{tgt}</p:cBhvr></p:animEffect>"#, next());
    };
    let turn = |o: &mut String, next: &mut dyn FnMut() -> i32, by: f32, start: i64, dur: i64| {
        let _ = write!(
            o,
            r#"<p:animRot by="{}"><p:cBhvr><p:cTn id="{}" dur="{dur}" fill="hold"><p:stCondLst><p:cond delay="{start}"/></p:stCondLst></p:cTn>{tgt}<p:attrNameLst><p:attrName>r</p:attrName></p:attrNameLst></p:cBhvr></p:animRot>"#,
            (by * 60000.0) as i64,
            next()
        );
    };
    let scale = |o: &mut String, next: &mut dyn FnMut() -> i32, dur: i64, back: &str, by: f32| {
        let by = (by * 100000.0).round();
        let _ = write!(o, r#"<p:animScale><p:cBhvr><p:cTn id="{}" dur="{dur}"{back} fill="hold"/>{tgt}</p:cBhvr><p:by x="{by}" y="{by}"/></p:animScale>"#, next());
    };
    match a.effect {
        Effect::Appear => {}
        Effect::Fly => {
            let (x, y) = [("0-#ppt_w/2", "#ppt_y"), ("1+#ppt_w/2", "#ppt_y"), ("#ppt_x", "0-#ppt_h/2"), ("#ppt_x", "1+#ppt_h/2")][a.dir as usize];
            anim(o, next, "ppt_x", &ends(x, "#ppt_x"));
            anim(o, next, "ppt_y", &ends(y, "#ppt_y"));
        }
        Effect::Zoom => {
            anim(o, next, "ppt_w", &ends("0", "#ppt_w"));
            anim(o, next, "ppt_h", &ends("0", "#ppt_h"));
        }
        Effect::Fade => filter(o, next, "fade"),
        Effect::Wipe => filter(o, next, ["wipe(left)", "wipe(right)", "wipe(up)", "wipe(down)"][a.dir as usize]),
        Effect::Split => filter(o, next, if a.exit { "barn(inVertical)" } else { "barn(outVertical)" }),
        Effect::Rise => {
            filter(o, next, "fade");
            anim(o, next, "ppt_x", &ends("#ppt_x", "#ppt_x"));
            let from = format!("#ppt_y{}{}", if a.dir == Dir::Up { "-" } else { "+" }, motion::RISE);
            anim(o, next, "ppt_y", &ends(&from, "#ppt_y"));
        }
        Effect::Bounce => {
            filter(o, next, "fade");
            let at = |i: i32| {
                let p = i as f32 / 22.0;
                (p, if i == 22 { "#ppt_y".into() } else { format!("#ppt_y-{:.4}", motion::DROP * (1.0 - motion::bounce(p))) })
            };
            anim(o, next, "ppt_y", &(0..=22).map(at).collect::<Vec<_>>());
        }
        Effect::Turn => {
            anim(o, next, "ppt_w", &ends("0", "#ppt_w"));
            anim(o, next, "ppt_h", &ends("0", "#ppt_h"));
            anim(o, next, "style.rotation", &ends("90", "0"));
            filter(o, next, "fade");
        }
        Effect::Stretch => {
            anim(o, next, "ppt_w", &ends("0", "#ppt_w"));
            anim(o, next, "ppt_h", &ends("#ppt_h", "#ppt_h"));
        }
        Effect::Pulse => scale(o, next, (dur / 2).max(1), r#" autoRev="1""#, 1.12),
        Effect::Grow => scale(o, next, dur, "", a.amount),
        Effect::Spin => turn(o, next, 360.0, 0, dur),
        Effect::Shake => {
            // Two swings to either side, each a quarter there and back.
            let q = (dur / 8).max(1);
            for (i, (by, n)) in [(1.0, 1), (-2.0, 2), (2.0, 2), (-2.0, 2), (1.0, 1)].into_iter().enumerate() {
                turn(o, next, by * motion::SHAKE, q * [0, 1, 3, 5, 7][i], q * n);
            }
        }
        Effect::Blink => {
            let _ = write!(
                o,
                r#"<p:anim calcmode="discrete" valueType="str"><p:cBhvr><p:cTn id="{}" dur="{dur}" fill="hold"/>{tgt}<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:tavLst><p:tav tm="0"><p:val><p:strVal val="hidden"/></p:val></p:tav><p:tav tm="50000"><p:val><p:strVal val="visible"/></p:val></p:tav></p:tavLst></p:anim>"#,
                next()
            );
        }
        Effect::Dim => {
            let v = (a.amount * 100.0).round() / 100.0;
            let _ = write!(
                o,
                r#"<p:set><p:cBhvr><p:cTn id="{}" dur="{dur}"/>{tgt}<p:attrNameLst><p:attrName>style.opacity</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="{v}"/></p:to></p:set>"#,
                next()
            );
            let _ = write!(o, r#"<p:animEffect filter="image" prLst="opacity: {v}"><p:cBhvr rctx="IE"><p:cTn id="{}" dur="{dur}"/>{tgt}</p:cBhvr></p:animEffect>"#, next());
        }
        Effect::Move | Effect::Circle => {
            // Paths are measured in parts of the slide.
            let at = |p: (f32, f32)| format!("{:.5} {:.5}", p.0 / page.0, p.1 / page.1);
            let mut path = "M 0 0".to_string();
            let mut points = "AA".to_string();
            if a.effect == Effect::Move {
                let _ = write!(path, " L {}", at(a.by));
            } else {
                let c = (a.by.0 / 2.0, a.by.1 / 2.0);
                // A quarter of a circle as a Bézier curve, four times.
                let (a, b, k) = ((-c.0, -c.1), rotate((-c.0, -c.1), 90.0), 0.5522848);
                for i in 0..4 {
                    let p = |p: (f32, f32), q: (f32, f32), k: f32| {
                        let r = rotate((p.0 + q.0 * k, p.1 + q.1 * k), i as f32 * 90.0);
                        at((r.0 + c.0, r.1 + c.1))
                    };
                    let _ = write!(path, " C {} {} {}", p(a, b, k), p(b, a, k), p(b, a, 0.0));
                }
                points = "AAAAA".into();
            }
            let _ = write!(
                o,
                r#"<p:animMotion origin="layout" path="{path} E" pathEditMode="relative" ptsTypes="{points}"><p:cBhvr><p:cTn id="{}" dur="{dur}" fill="hold"/>{tgt}<p:attrNameLst><p:attrName>ppt_x</p:attrName><p:attrName>ppt_y</p:attrName></p:attrNameLst></p:cBhvr></p:animMotion>"#,
                next()
            );
        }
    }
    if show && a.exit {
        set(o, next);
    }
    *o += "</p:childTnLst></p:cTn></p:par>";
}

// ---------- charts ----------

fn col_name(i: usize) -> String {
    let mut n = i + 1;
    let mut s = String::new();
    while n > 0 {
        s.insert(0, (b'A' + ((n - 1) % 26) as u8) as char);
        n = (n - 1) / 26;
    }
    s
}

fn chart(c: &Chart) -> String {
    let nc = c.cats.len();
    let tinted = |size: f32, bold: bool, color: Color| {
        format!(
            r#"<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="{}" b="{}">{}</a:defRPr></a:pPr><a:endParaRPr lang="en-US"/></a:p></c:txPr>"#,
            (size * 100.0) as i64,
            bold as u8,
            solid(color, 1.0)
        )
    };
    let tx = |size: f32, bold: bool| tinted(size, bold, c.color);
    let round = c.is_round();
    let nser = if round { c.series.len().min(1) } else { c.series.len() };
    let shared_labels = |on: bool| {
        format!(
            r#"<c:dLbls>{}<c:showLegendKey val="0"/><c:showVal val="{}"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="{}"/><c:showBubbleSize val="0"/></c:dLbls>"#,
            if on && round { tinted(c.size, true, Color::theme(BG)) } else if on { tx(c.size * 0.85, false) } else { String::new() },
            (on && !round) as u8,
            (on && round) as u8
        )
    };
    let mut ser = String::new();
    for i in 0..nser {
        let s = &c.series[i];
        let col = col_name(i + 1);
        let fill = c.series_color(i);
        let _ = write!(
            ser,
            r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:strRef><c:f>Sheet1!${col}$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{}</c:v></c:pt></c:strCache></c:strRef></c:tx>"#,
            esc(&s.name)
        );
        ser += &match c.kind {
            ChartKind::Line => format!(
                r#"<c:spPr><a:ln w="31750" cap="rnd">{0}<a:round/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:size val="7"/><c:spPr>{0}<a:ln><a:noFill/></a:ln></c:spPr></c:marker>"#,
                solid(fill, 1.0)
            ),
            _ if round => String::new(),
            ChartKind::Area => format!("<c:spPr>{}</c:spPr>", solid(fill, if c.stacked { 0.85 } else { 0.55 })),
            _ => format!(r#"<c:spPr>{}</c:spPr><c:invertIfNegative val="0"/>"#, solid(fill, 1.0)),
        };
        if round {
            for p in 0..nc {
                let _ = write!(
                    ser,
                    r#"<c:dPt><c:idx val="{p}"/><c:bubble3D val="0"/><c:spPr>{}<a:ln w="19050">{}</a:ln></c:spPr></c:dPt>"#,
                    solid(palette(p), 1.0),
                    solid(Color::theme(BG), 1.0)
                );
            }
        }
        ser += &shared_labels(c.labels);
        let last = nc + 1;
        let _ = write!(ser, r#"<c:cat><c:strRef><c:f>Sheet1!$A$2:$A${last}</c:f><c:strCache><c:ptCount val="{nc}"/>"#);
        for (p, n) in c.cats.iter().enumerate() {
            let _ = write!(ser, r#"<c:pt idx="{p}"><c:v>{}</c:v></c:pt>"#, esc(n));
        }
        let _ = write!(ser, r#"</c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Sheet1!${col}$2:${col}${last}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{nc}"/>"#);
        for p in 0..nc {
            let _ = write!(ser, r#"<c:pt idx="{p}"><c:v>{}</c:v></c:pt>"#, c.value(i, p));
        }
        ser += "</c:numCache></c:numRef></c:val>";
        if c.kind == ChartKind::Line {
            ser += r#"<c:smooth val="0"/>"#;
        }
        ser += "</c:ser>";
    }
    let grouping = |plain: &str| format!(r#"<c:grouping val="{}"/><c:varyColors val="0"/>"#, if c.stacked { "stacked" } else { plain });
    let ax = r#"<c:axId val="111111"/><c:axId val="222222"/>"#;
    let plot = match c.kind {
        ChartKind::Column | ChartKind::Bar => format!(
            r#"<c:barChart><c:barDir val="{}"/>{}{ser}<c:gapWidth val="{}"/><c:overlap val="{}"/>{ax}</c:barChart>"#,
            if c.kind == ChartKind::Bar { "bar" } else { "col" },
            grouping("clustered"),
            if c.stacked { 47 } else { 47 * nser.max(1) },
            if c.stacked { 100 } else { -5 }
        ),
        ChartKind::Line => format!(r#"<c:lineChart>{}{ser}<c:marker val="1"/>{ax}</c:lineChart>"#, grouping("standard")),
        ChartKind::Area => format!(r#"<c:areaChart>{}{ser}{ax}</c:areaChart>"#, grouping("standard")),
        ChartKind::Pie => format!(r#"<c:pieChart><c:varyColors val="1"/>{ser}<c:firstSliceAng val="0"/></c:pieChart>"#),
        ChartKind::Doughnut => format!(r#"<c:doughnutChart><c:varyColors val="1"/>{ser}<c:firstSliceAng val="0"/><c:holeSize val="55"/></c:doughnutChart>"#),
    };
    let axes = if round {
        String::new()
    } else {
        let bar = c.kind == ChartKind::Bar;
        let faint = |a: f32| format!(r#"<c:spPr><a:ln w="9525">{}</a:ln></c:spPr>"#, solid(c.color, a));
        let grid = if c.grid { format!("<c:majorGridlines>{}</c:majorGridlines>", faint(0.15)) } else { String::new() };
        let t = tx(c.size, false);
        format!(
            r##"<c:catAx><c:axId val="111111"/><c:scaling><c:orientation val="{}"/></c:scaling><c:delete val="0"/><c:axPos val="{}"/><c:numFmt formatCode="General" sourceLinked="0"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="low"/>{}{t}<c:crossAx val="222222"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/><c:noMultiLvlLbl val="0"/></c:catAx><c:valAx><c:axId val="222222"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="{}"/>{grid}<c:numFmt formatCode="General" sourceLinked="0"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="{}"/><c:spPr><a:ln><a:noFill/></a:ln></c:spPr>{t}<c:crossAx val="111111"/><c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>"##,
            if bar { "maxMin" } else { "minMax" },
            if bar { "l" } else { "b" },
            faint(0.5),
            if bar { "b" } else { "l" },
            // With the categories reversed, "high" puts the values back at the bottom.
            if bar { "high" } else { "nextTo" }
        )
    };
    let title = if c.title.is_empty() {
        r#"<c:autoTitleDeleted val="1"/>"#.to_string()
    } else {
        format!(
            r#"<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr/></a:pPr><a:r><a:rPr lang="en-US" sz="{}" b="1">{}</a:rPr><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title><c:autoTitleDeleted val="0"/>"#,
            (c.size * 130.0) as i64,
            solid(c.color, 1.0),
            esc(&c.title)
        )
    };
    let legend = if c.legend { format!(r#"<c:legend><c:legendPos val="b"/><c:overlay val="0"/>{}</c:legend>"#, tx(c.size, false)) } else { String::new() };
    format!(
        r#"{HEAD}<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}"><c:date1904 val="0"/><c:roundedCorners val="0"/><c:chart>{title}<c:plotArea><c:layout/>{plot}{axes}</c:plotArea>{legend}<c:plotVisOnly val="1"/><c:dispBlanksAs val="gap"/></c:chart><c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#
    )
}

/// The spreadsheet PowerPoint opens for "Edit Data".
fn workbook(c: &Chart) -> Vec<u8> {
    let text = |r: String, t: &str| format!(r#"<c r="{r}" t="inlineStr"><is><t>{}</t></is></c>"#, esc(t));
    let mut rows = format!(r#"<row r="1">{}"#, text("A1".into(), " "));
    for (i, s) in c.series.iter().enumerate() {
        rows += &text(format!("{}1", col_name(i + 1)), &s.name);
    }
    rows += "</row>";
    for (p, cat) in c.cats.iter().enumerate() {
        let r = p + 2;
        let _ = write!(rows, r#"<row r="{r}">{}"#, text(format!("A{r}"), cat));
        for i in 0..c.series.len() {
            let _ = write!(rows, r#"<c r="{}{r}"><v>{}</v></c>"#, col_name(i + 1), c.value(i, p));
        }
        rows += "</row>";
    }
    let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let mut top = Rels::default();
    top.add("officeDocument", "xl/workbook.xml");
    let mut wb = Rels::default();
    wb.add("worksheet", "worksheets/sheet1.xml");
    zip_up(&[
        ("[Content_Types].xml".into(), format!(r#"{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{CT}.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="{CT}.spreadsheetml.worksheet+xml"/></Types>"#).into_bytes()),
        ("_rels/.rels".into(), top.xml().into_bytes()),
        ("xl/workbook.xml".into(), format!(r#"{HEAD}<workbook xmlns="{main}" xmlns:r="{REL}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#).into_bytes()),
        ("xl/_rels/workbook.xml.rels".into(), wb.xml().into_bytes()),
        ("xl/worksheets/sheet1.xml".into(), format!(r#"{HEAD}<worksheet xmlns="{main}"><sheetData>{rows}</sheetData></worksheet>"#).into_bytes()),
    ])
    .unwrap_or_default()
}

fn zip_up(files: &[(String, Vec<u8>)]) -> Res<Vec<u8>> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    for (n, b) in files {
        let packed = n.ends_with(".xml") || n.ends_with(".rels");
        let m = if packed { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
        z.start_file(n.as_str(), SimpleFileOptions::default().compression_method(m)).map_err(|e| e.to_string())?;
        z.write_all(b).map_err(|e| e.to_string())?;
    }
    Ok(z.finish().map_err(|e| e.to_string())?.into_inner())
}

// ---------- package ----------

fn theme_xml(t: &Theme) -> String {
    let c = |n: &str, i: usize| format!(r#"<a:{n}><a:srgbClr val="{:02X}{:02X}{:02X}"/></a:{n}>"#, t.colors[i][0], t.colors[i][1], t.colors[i][2]);
    let mut s = c("dk1", 1) + &c("lt1", 0) + &c("dk2", 3) + &c("lt2", 2);
    (1..7).for_each(|i| s += &c(&format!("accent{i}"), 3 + i));
    s += &c("hlink", 4);
    s += &c("folHlink", 8);
    let f = |n: &str, v: &str| format!(r#"<a:{n}><a:latin typeface="{}"/><a:ea typeface=""/><a:cs typeface=""/></a:{n}>"#, esc(v));
    let ph = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let ln = format!(r#"<a:ln w="9525">{ph}</a:ln>"#);
    let fx = "<a:effectStyle><a:effectLst/></a:effectStyle>";
    format!(
        r#"{HEAD}<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="{0}"><a:themeElements><a:clrScheme name="{0}">{s}</a:clrScheme><a:fontScheme name="{0}">{1}{2}</a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst>{ph}{ph}{ph}</a:fillStyleLst><a:lnStyleLst>{ln}{ln}{ln}</a:lnStyleLst><a:effectStyleLst>{fx}{fx}{fx}</a:effectStyleLst><a:bgFillStyleLst>{ph}{ph}{ph}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#,
        esc(&t.name),
        f("majorFont", &t.heading),
        f("minorFont", &t.body)
    )
}

const CLR_MAP: &str = r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;
const BG_REF: &str = r#"<p:bg><p:bgPr><a:solidFill><a:schemeClr val="bg1"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>"#;

fn placeholder_sp(e: &Element, id: usize, ph: &str, text: &str) -> String {
    let s = e.as_shape().unwrap();
    let anchor = ["t", "ctr", "b"][s.text.anchor as usize];
    let p = &s.text.paras[0];
    let st = &p.runs[0].style;
    let font = if st.font == Font::Heading { "+mj-lt" } else { "+mn-lt" };
    let (m, h) = indent(p, st.size);
    let bullet = if p.list == List::None { "<a:buNone/>" } else { r#"<a:buFont typeface="Arial"/><a:buChar char="•"/>"# };
    let style = format!(
        r#"<a:lvl1pPr marL="{}" indent="{}">{bullet}<a:defRPr sz="{}">{}<a:latin typeface="{font}"/></a:defRPr></a:lvl1pPr>"#,
        emu(m),
        emu(-h),
        (st.size * 100.0) as i64,
        solid(st.color, 1.0)
    );
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{text} {id}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr>{ph}</p:nvPr></p:nvSpPr><p:spPr>{}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr anchor="{anchor}"><a:normAutofit/></a:bodyPr><a:lstStyle>{style}</a:lstStyle><a:p><a:r><a:rPr lang="en-US"/><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp>"#,
        xfrm(e, "a:xfrm")
    )
}

pub fn write(doc: &Document) -> Res<Vec<u8>> {
    let r = Renderer::new().map_err(|e| format!("Could not start Direct2D: {e}"))?;
    let mut k = Pkg { doc, r, files: vec![], types: BTreeMap::new(), charts: 0, media: BTreeMap::new(), ph_idx: HashMap::new() };
    let slides: HashMap<Id, usize> = doc.slides.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
    let pml = format!("{CT}.presentationml");
    let theme_type = format!("{CT}.theme+xml");
    let mut pres = Rels::default();
    let master_rid = pres.add("slideMaster", "slideMasters/slideMaster1.xml");
    pres.add("theme", "theme/theme1.xml");
    k.part("ppt/theme/theme1.xml", &theme_type, theme_xml(&doc.theme));

    // Layouts and master.
    let mut mrels = Rels::default();
    let mut layout_ids = String::new();
    for (i, (l, name)) in LAYOUTS.iter().enumerate() {
        let mut tree = String::new();
        for (n, e) in placeholders(doc, *l).iter().enumerate() {
            let p = e.placeholder.unwrap();
            tree += &placeholder_sp(e, n + 2, &ph(p, n + 9), if p == Placeholder::Title { "Title" } else { "Text" });
        }
        let kind = ["title", "obj", "twoObj", "secHead", "titleOnly", "objTx", "blank"][i];
        let path = format!("ppt/slideLayouts/slideLayout{}.xml", i + 1);
        let xml = format!(r#"{HEAD}<p:sldLayout {NS} type="{kind}" preserve="1"><p:cSld name="{name}"><p:spTree>{EMPTY_TREE}{tree}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#);
        k.part(&path, &format!("{pml}.slideLayout+xml"), xml);
        let mut lr = Rels::default();
        lr.add("slideMaster", "../slideMasters/slideMaster1.xml");
        k.rels(&path, &lr);
        let rid = mrels.add("slideLayout", &format!("../slideLayouts/slideLayout{}.xml", i + 1));
        let _ = write!(layout_ids, r#"<p:sldLayoutId id="{}" r:id="{rid}"/>"#, 2147483649u32 + i as u32);
    }
    mrels.add("theme", "../theme/theme1.xml");
    let base = placeholders(doc, Layout::Content);
    let tree = placeholder_sp(&base[0], 2, r#"<p:ph type="title"/>"#, "Title") + &placeholder_sp(&base[1], 3, r#"<p:ph type="body" idx="1"/>"#, "Text");
    let lvl = |font: &str, size: u32| format!(r#"<a:lvl1pPr algn="l"><a:defRPr sz="{size}"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="{font}"/></a:defRPr></a:lvl1pPr>"#);
    let xml = format!(
        r#"{HEAD}<p:sldMaster {NS}><p:cSld>{BG_REF}<p:spTree>{EMPTY_TREE}{tree}</p:spTree></p:cSld>{CLR_MAP}<p:sldLayoutIdLst>{layout_ids}</p:sldLayoutIdLst><p:txStyles><p:titleStyle>{}</p:titleStyle><p:bodyStyle>{}</p:bodyStyle><p:otherStyle>{}</p:otherStyle></p:txStyles></p:sldMaster>"#,
        lvl("+mj-lt", 3800),
        lvl("+mn-lt", 2400),
        lvl("+mn-lt", 1800)
    );
    k.part("ppt/slideMasters/slideMaster1.xml", &format!("{pml}.slideMaster+xml"), xml);
    k.rels("ppt/slideMasters/slideMaster1.xml", &mrels);

    // Slides and notes.
    let has_notes = doc.slides.iter().any(|s| !s.notes.trim().is_empty());
    let mut ids = String::new();
    let nw = 540.0;
    let notes_box = Element::text_box("", TextStyle::default(), 54.0, 340.0, nw - 108.0, 320.0);
    for (i, s) in doc.slides.iter().enumerate() {
        let (xml, mut rels) = k.slide(i, &slides);
        let path = format!("ppt/slides/slide{}.xml", i + 1);
        if !s.notes.trim().is_empty() {
            rels.add("notesSlide", &format!("../notesSlides/notesSlide{}.xml", i + 1));
            let paras: String = s.notes.lines().map(|l| format!(r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{}</a:t></a:r></a:p>"#, esc(l))).collect();
            let np = format!("ppt/notesSlides/notesSlide{}.xml", i + 1);
            let nx = format!(
                r#"{HEAD}<p:notes {NS}><p:cSld><p:spTree>{EMPTY_TREE}<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Notes"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody></p:sp></p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:notes>"#
            );
            k.part(&np, &format!("{pml}.notesSlide+xml"), nx);
            let mut nr = Rels::default();
            nr.add("notesMaster", "../notesMasters/notesMaster1.xml");
            nr.add("slide", &format!("../slides/slide{}.xml", i + 1));
            k.rels(&np, &nr);
        }
        k.part(&path, &format!("{pml}.slide+xml"), xml);
        k.rels(&path, &rels);
        let rid = pres.add("slide", &format!("slides/slide{}.xml", i + 1));
        let _ = write!(ids, r#"<p:sldId id="{}" r:id="{rid}"/>"#, 256 + i);
    }
    let mut notes_ref = String::new();
    if has_notes {
        let rid = pres.add("notesMaster", "notesMasters/notesMaster1.xml");
        notes_ref = format!(r#"<p:notesMasterIdLst><p:notesMasterId r:id="{rid}"/></p:notesMasterIdLst>"#);
        let img = r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="Slide"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="685800" y="685800"/><a:ext cx="5486400" cy="3086100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr></p:sp>"#;
        let body = placeholder_sp(&notes_box, 3, r#"<p:ph type="body" sz="quarter" idx="1"/>"#, "Notes").replace("sz=\"1800\"", "sz=\"1200\"");
        let xml = format!(r#"{HEAD}<p:notesMaster {NS}><p:cSld>{BG_REF}<p:spTree>{EMPTY_TREE}{img}{body}</p:spTree></p:cSld>{CLR_MAP}</p:notesMaster>"#);
        k.part("ppt/notesMasters/notesMaster1.xml", &format!("{pml}.notesMaster+xml"), xml);
        let mut nr = Rels::default();
        nr.add("theme", "../theme/theme2.xml");
        k.rels("ppt/notesMasters/notesMaster1.xml", &nr);
        k.part("ppt/theme/theme2.xml", &theme_type, theme_xml(&crate::layouts::themes()[1]));
    }
    let xml = format!(
        r#"{HEAD}<p:presentation {NS} saveSubsetFonts="1"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="{master_rid}"/></p:sldMasterIdLst>{notes_ref}<p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="{}" cy="{}"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#,
        emu(doc.width),
        emu(doc.height)
    );
    k.part("ppt/presentation.xml", &format!("{pml}.presentation.main+xml"), xml);
    if doc.repeat {
        pres.add("presProps", "presProps.xml");
        let xml = format!(r#"{HEAD}<p:presentationPr {NS}><p:showPr loop="1"><p:present/></p:showPr></p:presentationPr>"#);
        k.part("ppt/presProps.xml", &format!("{pml}.presProps+xml"), xml);
    }
    k.rels("ppt/presentation.xml", &pres);

    let mut top = Rels::default();
    top.add("officeDocument", "ppt/presentation.xml");
    k.files.push(("_rels/.rels".into(), top.xml().into_bytes()));
    let mut types = format!(r#"{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="xlsx" ContentType="{CT}.spreadsheetml.sheet"/>"#);
    let mut exts: Vec<&str> = k.media.values().filter_map(|n| n.rsplit('.').next()).collect();
    exts.sort();
    exts.dedup();
    for x in exts {
        let mime = match x {
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "emf" => "image/x-emf",
            "wmf" => "image/x-wmf",
            "svg" => "image/svg+xml",
            "tif" | "tiff" => "image/tiff",
            _ => "image/png",
        };
        let _ = write!(types, r#"<Default Extension="{x}" ContentType="{mime}"/>"#);
    }
    for (p, t) in &k.types {
        let _ = write!(types, r#"<Override PartName="{p}" ContentType="{t}"/>"#);
    }
    types += "</Types>";
    k.files.insert(0, ("[Content_Types].xml".into(), types.into_bytes()));
    zip_up(&k.files)
}
