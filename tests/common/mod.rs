//! A presentation that uses every feature of the model.
use hexaslides::layouts;
use hexaslides::model::*;
use hexaslides::textedit::{self, Pos};
use std::sync::Arc;

pub fn png(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, 140]));
    let mut b = std::io::Cursor::new(vec![]);
    img.write_to(&mut b, image::ImageFormat::Png).unwrap();
    b.into_inner()
}

pub fn set_text(e: &mut Element, t: &str) {
    let b = e.text_mut(None).unwrap();
    let s = textedit::style_at(b, Pos::default());
    textedit::insert(b, Pos::default(), t, &s);
}

pub fn deck() -> Document {
    let mut d = Document::default();
    let key = d.add_media(png(400, 300), "png");
    let mut add = |s: Slide| d.slides.push(Arc::new(s));
    let base = Document::default();

    let mut s = layouts::new_slide(&base, Layout::Title);
    set_text(&mut s.elements[0], "Quarterly review <&> \"plans\"");
    set_text(&mut s.elements[1], "Émilie & 山田 — naïve façade 😀");
    s.notes = "First note\nSecond line & more".into();
    s.transition = Transition { kind: TransKind::Push, dir: Dir::Right, dur: 0.8, auto: Some(5.0) };
    add(s);

    let mut s = layouts::new_slide(&base, Layout::Content);
    set_text(&mut s.elements[0], "Rich text");
    let b = s.elements[1].text_mut(None).unwrap();
    let st = b.paras[0].runs[0].style.clone();
    textedit::insert(b, Pos::default(), "Bold, italic, under, strike\nIndented item\nH2O and E=mc2\nHighlighted words\nNumbered one\nNumbered two\nBroken\u{2028}line", &st);
    textedit::restyle(b, Pos::new(0, 0), Pos::new(0, 4), |s| s.bold = true);
    textedit::restyle(b, Pos::new(0, 6), Pos::new(0, 12), |s| s.italic = true);
    textedit::restyle(b, Pos::new(0, 14), Pos::new(0, 19), |s| s.underline = true);
    textedit::restyle(b, Pos::new(0, 21), Pos::new(0, 27), |s| s.strike = true);
    textedit::restyle(b, Pos::new(2, 1), Pos::new(2, 2), |s| s.script = -1);
    textedit::restyle(b, Pos::new(2, 12), Pos::new(2, 13), |s| s.script = 1);
    textedit::restyle(b, Pos::new(3, 0), Pos::new(3, 11), |s| s.highlight = Some(Color::rgb(255, 230, 0)));
    b.paras[1].level = 1;
    b.paras[4].list = List::Number;
    b.paras[5].list = List::Number;
    s.transition.kind = TransKind::Fade;
    add(s);

    // Every preset shape.
    let mut s = Slide::default();
    for (i, (g, ..)) in hexaslides::geom::SHAPES.iter().enumerate() {
        let mut e = Element::shape(g.clone(), 20.0 + (i % 8) as f32 * 116.0, 20.0 + (i / 8) as f32 * 128.0, 100.0, 90.0);
        if let Kind::Shape(s) = &mut e.kind {
            s.fill = Fill::Solid(Color::theme(ACCENT + (i % 6) as u8).shade([0.0, 0.4, -0.3][i % 3]));
            s.stroke = Stroke { color: Some(Color::theme(TX)), width: 1.5, ..Default::default() };
        }
        s.elements.push(e);
    }
    add(s);

    let mut s = layouts::new_slide(&base, Layout::TitleOnly);
    set_text(&mut s.elements[0], "Effects");
    s.background = Some(Fill::Gradient { stops: vec![(0.0, Color::rgb(235, 242, 255)), (1.0, Color::rgb(255, 255, 255))], angle: 90.0, radial: false });
    let mut e = Element::shape(Geom::Round, 60.0, 140.0, 200.0, 120.0);
    set_text(&mut e, "Turned");
    e.rot = 20.0;
    e.shadow = Some(Shadow::default());
    e.link = Some(Link::Url("https://example.com/?a=1&b=2".into()));
    s.elements.push(e);
    let mut e = Element::shape(Geom::ArrowRight, 300.0, 140.0, 200.0, 120.0);
    e.flip_h = true;
    e.opacity = 0.5;
    if let Kind::Shape(s) = &mut e.kind {
        s.adj = Some(0.7);
        s.fill = Fill::Gradient { stops: vec![(0.0, Color::theme(5)), (1.0, Color::theme(6))], angle: 45.0, radial: false };
        s.stroke = Stroke { color: Some(Color::theme(TX)), width: 3.0, dash: Dash::Dash, ..Default::default() };
    }
    e.link = Some(Link::Next);
    s.elements.push(e);
    let mut e = Element::shape(Geom::Line, 540.0, 150.0, 200.0, 90.0);
    e.flip_v = true;
    if let Kind::Shape(s) = &mut e.kind {
        s.stroke = Stroke { color: Some(Color::theme(7)), width: 4.0, dash: Dash::Solid, start: Head::Circle, end: Head::Triangle };
    }
    s.elements.push(e);
    let mut e = Element::new(Kind::Picture(Picture { media: key.clone(), crop: [0.1, 0.0, 0.2, 0.0], geom: Geom::Ellipse, ..Default::default() }), 60.0, 300.0, 200.0, 180.0);
    e.alt = "A colourful gradient".into();
    s.elements.push(e);
    let (b, p) = hexaslides::geom::freehand(&[(300.0, 400.0), (340.0, 330.0), (400.0, 460.0), (470.0, 340.0)]);
    let mut e = Element::shape(Geom::Custom(p), b[0], b[1], b[2], b[3]);
    if let Kind::Shape(s) = &mut e.kind {
        s.fill = Fill::None;
        s.stroke = Stroke { color: Some(Color::theme(7)), width: 4.0, end: Head::Open, ..Default::default() };
    }
    s.elements.push(e);
    let g = new_id();
    for i in 0..3 {
        let mut e = Element::shape(Geom::Ellipse, 540.0 + i as f32 * 70.0, 320.0, 60.0, 60.0);
        e.group = Some(g);
        s.elements.push(e);
    }
    let mut e = Element::shape(Geom::Rect, 780.0, 300.0, 140.0, 160.0);
    if let Kind::Shape(s) = &mut e.kind {
        s.fill = Fill::Picture(key.clone());
    }
    s.elements.push(e);
    let a = |target, effect, exit, dir, trigger, delay| Anim { target, effect, exit, dir, trigger, dur: 0.5, delay, ..Default::default() };
    let id = |i: usize| s.elements[i].id;
    s.anims = vec![
        a(id(1), Effect::Fly, false, Dir::Left, Trigger::Click, 0.0),
        a(id(2), Effect::Fade, false, Dir::Left, Trigger::With, 0.2),
        a(id(3), Effect::Wipe, false, Dir::Right, Trigger::After, 0.0),
        a(id(4), Effect::Zoom, false, Dir::Left, Trigger::Click, 0.0),
        a(id(4), Effect::Spin, false, Dir::Left, Trigger::After, 0.0),
        a(id(5), Effect::Appear, false, Dir::Left, Trigger::Click, 0.0),
        a(id(1), Effect::Pulse, false, Dir::Left, Trigger::Click, 0.0),
        a(id(1), Effect::Fade, true, Dir::Left, Trigger::Click, 0.0),
    ];
    add(s);

    let mut s = layouts::new_slide(&base, Layout::TitleOnly);
    set_text(&mut s.elements[0], "Table and charts");
    let mut t = Table::new(4, 3, 400.0, 130.0);
    for r in 0..4 {
        for c in 0..3 {
            let b = &mut t.cells[r][c].text;
            let st = b.paras[0].runs[0].style.clone();
            textedit::insert(b, Pos::default(), &format!("R{r} C{c}"), &st);
        }
    }
    assert!(t.set_span(1, 0, (2, 1)));
    assert!(t.set_span(2, 2, (1, 2)));
    t.cells[3][0].fill = Some(Fill::Solid(Color::theme(6)));
    s.elements.push(Element::new(Kind::Table(t), 40.0, 120.0, 400.0, 130.0));
    let kinds = [ChartKind::Column, ChartKind::Bar, ChartKind::Line, ChartKind::Area, ChartKind::Pie, ChartKind::Doughnut];
    for (i, k) in kinds.into_iter().enumerate() {
        let c = Chart { kind: k, title: format!("{k:?}"), size: 10.0, labels: i % 2 == 0, stacked: i == 1, ..Default::default() };
        let (x, y) = if i < 2 { (460.0 + i as f32 * 240.0, 110.0) } else { (20.0 + (i - 2) as f32 * 235.0, 320.0) };
        s.elements.push(Element::new(Kind::Chart(c), x, y, 230.0, 200.0));
    }
    s.hidden = false;
    add(s);
    let mut s = layouts::new_slide(&base, Layout::Section);
    set_text(&mut s.elements[0], "Hidden");
    s.background = Some(Fill::Picture(key));
    s.hidden = true;
    add(s);
    d.footer = Footer { text: "Confidential".into(), show_text: true, show_number: true, skip_title: true };
    d
}

pub const TRANSITIONS: [TransKind; 14] = {
    use TransKind::*;
    [Fade, Morph, Push, Wipe, Cover, Uncover, Split, Zoom, Circle, Clock, Blinds, Checker, Dissolve, Flip]
};
/// A presentation with every effect and transition.
#[allow(dead_code)]
pub fn moving() -> Document {
    use Effect::*;
    let mut d = Document::default();
    let mut s = Slide::default();
    let all = [Appear, Fade, Fly, Wipe, Zoom, Rise, Bounce, Turn, Stretch, Split, Pulse, Spin, Grow, Shake, Blink, Dim, Move, Circle];
    for (i, e) in all.into_iter().enumerate() {
        let mut b = Element::shape(Geom::Ellipse, 30.0 + (i % 6) as f32 * 150.0, 40.0 + (i / 6) as f32 * 110.0, 130.0, 80.0);
        set_text(&mut b, &format!("{e:?}"));
        let mut a = Anim::new(b.id, e);
        match e {
            Rise => a.dir = Dir::Up,
            Pulse | Blink => a.repeat = 3,
            Grow => a.amount = 0.6,
            Move => a.by = (-120.0, 60.0),
            Circle => a.by = (0.0, 90.0),
            _ => {}
        }
        s.anims.push(a.clone());
        if e.class() == Class::Show {
            s.anims.push(Anim { exit: true, trigger: Trigger::After, delay: 0.3, ..a });
        }
        s.elements.push(b);
    }
    let mut t = Element::text_box("", TextStyle::default(), 40.0, 380.0, 500.0, 120.0);
    set_text(&mut t, "First line\nSecond line\nThird line");
    t.text_mut(None).unwrap().paras.iter_mut().for_each(|p| p.list = List::Bullet("•".into()));
    s.anims.extend((0..3).map(|p| Anim { para: Some(p), ..Anim::new(t.id, [Fade, Wipe, Zoom][p]) }));
    s.elements.push(t);
    d.slides.push(Arc::new(s));
    for (i, kind) in TRANSITIONS.into_iter().enumerate() {
        let mut s = Slide { background: Some(Fill::Solid(Color::theme(ACCENT + (i % 6) as u8).shade(0.6))), ..Default::default() };
        let mut b = Element::shape(Geom::Ellipse, 40.0 + i as f32 * 50.0, 60.0 + (i % 3) as f32 * 120.0, 160.0, 120.0 + i as f32 * 8.0);
        set_text(&mut b, "Same");
        s.elements.push(b);
        s.elements.push(Element::text_box(&format!("{kind:?}"), TextStyle { size: 40.0, ..Default::default() }, 300.0, 440.0, 400.0, 60.0));
        s.transition = Transition { kind, dir: Dir::Right, dur: 1.0, auto: None };
        d.slides.push(Arc::new(s));
    }
    d
}
