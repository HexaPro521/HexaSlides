//! Built-in themes and slide layouts.
use crate::model::*;

const fn hex(v: u32) -> [u8; 3] {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

pub fn themes() -> Vec<Theme> {
    let t = |name: &str, c: [u32; 10], heading: &str, body: &str| Theme {
        name: name.into(),
        colors: c.map(hex),
        heading: heading.into(),
        body: body.into(),
    };
    // background, text, background 2, text 2, accents
    vec![
        t("Hexa", [0xFFFFFF, 0x1B1F2A, 0xEEF1F6, 0x4A5368, 0x3B5BDB, 0x0CA678, 0xF08C00, 0xE03131, 0x7048E8, 0x1098AD], "Segoe UI Semibold", "Segoe UI"),
        t("Office", [0xFFFFFF, 0x000000, 0xE7E6E6, 0x44546A, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47], "Calibri Light", "Calibri"),
        t("Midnight", [0x11151F, 0xF1F4FA, 0x1D2433, 0xAAB6CF, 0x5C9DFF, 0x3DD6A3, 0xFFB454, 0xFF6B81, 0xB48CFF, 0x4DD4E8], "Segoe UI Semibold", "Segoe UI"),
        t("Paper", [0xFBF7EF, 0x2E2A25, 0xF0E8D8, 0x6E6255, 0xA8452C, 0x4F6F52, 0xC98F2B, 0x34566B, 0x7D4E72, 0x8A7B5C], "Georgia", "Georgia"),
        t("Forest", [0xF6FAF6, 0x16281D, 0xE1EDE3, 0x3F5D4A, 0x2D6A4F, 0x95B43B, 0xD98E04, 0x1F7A8C, 0x8D5B4C, 0x52B788], "Trebuchet MS", "Trebuchet MS"),
        t("Mono", [0xFFFFFF, 0x111111, 0xF0F0F0, 0x555555, 0x111111, 0x5F5F5F, 0x949494, 0xE5383B, 0xBDBDBD, 0x343434], "Arial", "Arial"),
        t("Ember", [0x221A1E, 0xFFF3EA, 0x34272D, 0xD9BFB5, 0xFF7A45, 0xFFC857, 0xE4576B, 0x5BC0BE, 0xC78BFA, 0x9AD576], "Verdana", "Verdana"),
        t("Ocean", [0xF4FAFD, 0x0B2A3A, 0xDCEEF6, 0x35617A, 0x0077B6, 0x00A896, 0xF4A261, 0xE76F51, 0x6A67CE, 0x48BFE3], "Tahoma", "Tahoma"),
    ]
}

pub const LAYOUTS: &[(Layout, &str)] = &[
    (Layout::Title, "Title slide"),
    (Layout::Content, "Title and content"),
    (Layout::TwoContent, "Two columns"),
    (Layout::Section, "Section header"),
    (Layout::TitleOnly, "Title only"),
    (Layout::Caption, "Content with caption"),
    (Layout::Blank, "Blank"),
];

pub fn prompt(p: Placeholder) -> &'static str {
    match p {
        Placeholder::Title => "Click to add title",
        Placeholder::Subtitle => "Click to add subtitle",
        Placeholder::Body => "Click to add text",
    }
}

/// Empty placeholders of a layout, sized for the document.
pub fn placeholders(doc: &Document, layout: Layout) -> Vec<Element> {
    let (kx, ky) = (doc.width / 960.0, doc.height / 540.0);
    let k = kx.min(ky);
    let make = |p: Placeholder, r: [f32; 4], size: f32, align: Align, anchor: Anchor| {
        let title = p == Placeholder::Title;
        let style = TextStyle {
            font: if title { Font::Heading } else { Font::Body },
            size: (size * k).round(),
            color: Color::theme(if p == Placeholder::Subtitle { TX2 } else { TX }),
            ..Default::default()
        };
        let mut e = Element::text_box("", style, r[0] * kx, r[1] * ky, r[2] * kx, r[3] * ky);
        e.placeholder = Some(p);
        if let Kind::Shape(s) = &mut e.kind {
            s.text.anchor = anchor;
            s.text.shrink = true;
            let para = &mut s.text.paras[0];
            para.align = align;
            para.line = if title { 0.9 } else { 1.0 };
            if p == Placeholder::Body {
                para.list = List::Bullet("•".into());
                para.before = 6.0;
            }
        }
        e
    };
    use Placeholder::*;
    let title = || make(Title, [60.0, 28.0, 840.0, 84.0], 38.0, Align::Left, Anchor::Middle);
    match layout {
        Layout::Title => vec![
            make(Title, [96.0, 130.0, 768.0, 150.0], 56.0, Align::Left, Anchor::Bottom),
            make(Subtitle, [96.0, 292.0, 768.0, 90.0], 24.0, Align::Left, Anchor::Top),
        ],
        Layout::Content => vec![title(), make(Body, [60.0, 126.0, 840.0, 356.0], 24.0, Align::Left, Anchor::Top)],
        Layout::TwoContent => vec![
            title(),
            make(Body, [60.0, 126.0, 408.0, 356.0], 22.0, Align::Left, Anchor::Top),
            make(Body, [492.0, 126.0, 408.0, 356.0], 22.0, Align::Left, Anchor::Top),
        ],
        Layout::Section => vec![
            make(Title, [96.0, 170.0, 768.0, 130.0], 48.0, Align::Left, Anchor::Bottom),
            make(Subtitle, [96.0, 310.0, 768.0, 70.0], 22.0, Align::Left, Anchor::Top),
        ],
        Layout::TitleOnly => vec![title()],
        Layout::Caption => vec![
            make(Title, [60.0, 60.0, 290.0, 120.0], 30.0, Align::Left, Anchor::Bottom),
            make(Subtitle, [60.0, 190.0, 290.0, 270.0], 18.0, Align::Left, Anchor::Top),
            make(Body, [386.0, 60.0, 514.0, 420.0], 24.0, Align::Left, Anchor::Top),
        ],
        Layout::Blank => vec![],
    }
}

pub fn new_slide(doc: &Document, layout: Layout) -> Slide {
    Slide { layout, elements: placeholders(doc, layout), ..Default::default() }
}

/// Moves a slide to another layout. Filled placeholders take the new positions in order; those
/// without a counterpart stay where they are, and empty ones are dropped.
pub fn apply(doc: &Document, slide: &mut Slide, layout: Layout) {
    let mut slots = placeholders(doc, layout);
    slide.layout = layout;
    let group = |p: Placeholder| p == Placeholder::Title;
    let mut kept = vec![];
    for mut e in std::mem::take(&mut slide.elements) {
        let Some(p) = e.placeholder else {
            kept.push(e);
            continue;
        };
        let slot = slots
            .iter()
            .position(|s| s.placeholder == Some(p))
            .or_else(|| slots.iter().position(|s| group(s.placeholder.unwrap()) == group(p)));
        if e.is_prompt() {
            continue;
        }
        if let Some(i) = slot {
            let s = slots.remove(i);
            (e.x, e.y, e.w, e.h, e.rot, e.placeholder) = (s.x, s.y, s.w, s.h, 0.0, s.placeholder);
            if let (Kind::Shape(d), Kind::Shape(s)) = (&mut e.kind, &s.kind) {
                d.text.anchor = s.text.anchor;
                let size = s.text.paras[0].runs[0].style.size;
                let old = d.text.paras[0].runs[0].style.size.max(1.0);
                d.text.each_style(|t| t.size = (t.size * size / old).round());
            }
        }
        kept.push(e);
    }
    slots.extend(kept);
    slide.elements = slots;
    slide.prune();
}
