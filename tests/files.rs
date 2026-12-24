//! Files survive being written and read back, and what is written looks right when drawn.
mod common;
use common::deck;
use hexaslides::model::*;
use hexaslides::render::{Opts, Renderer};
use hexaslides::*;

/// Where to leave files for a look by hand: set HEXA_OUT to keep them.
fn out(name: &str) -> std::path::PathBuf {
    let dir = std::env::var_os("HEXA_OUT").map_or_else(|| std::env::temp_dir().join("hexaslides-tests"), Into::into);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn native_round_trip() {
    let d = deck();
    let r = storage::from_bytes(&storage::to_bytes(&d).unwrap()).unwrap();
    assert!(r == d);
    assert_eq!(r.media, d.media);
    assert!(new_id() > d.slides.iter().flat_map(|s| s.elements.iter().map(|e| e.id)).max().unwrap());
}

#[test]
fn rejects_other_files() {
    assert!(storage::from_bytes(b"hello").is_err());
    assert!(pptx_read::read(b"hello").is_err());
}

#[test]
fn pptx_round_trip() {
    let d = deck();
    let bytes = pptx_write::write(&d).unwrap();
    std::fs::write(out("deck.pptx"), &bytes).unwrap();
    let r = pptx_read::read(&bytes).unwrap();
    std::fs::write(out("deck-again.pptx"), pptx_write::write(&r).unwrap()).unwrap();
    assert_eq!((r.width, r.height), (960.0, 540.0));
    assert_eq!(r.theme.colors, d.theme.colors);
    assert_eq!((&r.theme.heading, &r.theme.body), (&d.theme.heading, &d.theme.body));
    assert_eq!(r.slides.len(), d.slides.len());
    let close = |a: f32, b: f32| (a - b).abs() < 0.02;
    for (n, (a, b)) in d.slides.iter().zip(&r.slides).enumerate() {
        assert_eq!(a.notes, b.notes);
        assert_eq!(a.hidden, b.hidden);
        assert_eq!(a.layout, b.layout);
        assert_eq!(a.transition, b.transition, "slide {n}");
        assert!(b.elements.len() >= a.elements.len(), "slide {n}: {} of {}", b.elements.len(), a.elements.len());
        for (x, y) in a.elements.iter().zip(&b.elements) {
            let what = format!("slide {n}, {}", x.describe());
            assert!(close(x.x, y.x) && close(x.y, y.y) && close(x.w, y.w), "{what}");
            assert!(close(x.rot, y.rot) && x.flip_h == y.flip_h && x.flip_v == y.flip_v, "{what}");
            assert_eq!(x.plain(), y.plain(), "{what}");
            assert_eq!(x.placeholder, y.placeholder, "{what}");
            assert_eq!(x.shadow.is_some(), y.shadow.is_some(), "{what}");
            assert_eq!(x.alt, y.alt);
            assert_eq!(x.group.is_some(), y.group.is_some());
            match (&x.kind, &y.kind) {
                (Kind::Shape(p), Kind::Shape(q)) => {
                    if !matches!(p.geom, Geom::Custom(_)) {
                        assert_eq!(p.geom, q.geom, "{what}");
                    }
                    assert_eq!(p.adj, q.adj, "{what}");
                    if x.opacity == 1.0 {
                        // Arcs are written without a fill, as PowerPoint would draw a slice of pie.
                        if p.geom != Geom::Arc {
                            assert_eq!(p.fill, q.fill, "{what}");
                        }
                    }
                    assert_eq!((p.stroke.dash, p.stroke.start, p.stroke.end), (q.stroke.dash, q.stroke.start, q.stroke.end));
                    let lines = if p.geom == Geom::Line { 0 } else { p.text.paras.len() };
                    for (s, t) in p.text.paras.iter().zip(&q.text.paras).take(lines) {
                        assert_eq!((s.align, &s.list, s.level), (t.align, &t.list, t.level), "{what}");
                        if !s.is_empty() && !p.text.is_empty() {
                            let f = |p: &Para| p.runs.iter().map(|r| (r.text.clone(), r.style.clone())).collect::<Vec<_>>();
                            assert_eq!(f(s), f(t), "{what}");
                        }
                    }
                }
                (Kind::Picture(p), Kind::Picture(q)) => {
                    assert_eq!(p.geom, q.geom);
                    assert!(p.crop.iter().zip(q.crop).all(|(a, b)| close(*a, b)));
                    assert_eq!(d.media[&p.media], r.media[&q.media]);
                }
                (Kind::Table(p), Kind::Table(q)) => {
                    let f = |t: &Table| t.cells.iter().flatten().map(|c| (c.span, c.text.plain())).collect::<Vec<_>>();
                    assert_eq!(f(p), f(q));
                }
                (Kind::Chart(p), Kind::Chart(q)) => {
                    assert_eq!((p.kind, &p.title, &p.cats, p.stacked, p.labels), (q.kind, &q.title, &q.cats, q.stacked, q.labels));
                    assert_eq!(p.series[0], q.series[0]);
                }
                _ => panic!("{what} changed its kind"),
            }
        }
        let f = |s: &Slide| s.anims.iter().map(|a| (s.elements.iter().position(|e| e.id == a.target), a.effect, a.exit, a.trigger, a.delay)).collect::<Vec<_>>();
        assert_eq!(f(a), f(b), "slide {n}");
    }
    let links: Vec<_> = r.slides[3].elements.iter().filter_map(|e| e.link.clone()).collect();
    assert_eq!(links, [Link::Url("https://example.com/?a=1&b=2".into()), Link::Next]);
}

#[test]
fn exports_pictures_and_pdf() {
    let d = deck();
    let mut r = Renderer::new().unwrap();
    for i in 0..d.slides.len() {
        export::png(&mut r, &d, i, 960, &out(&format!("slide-{}.png", i + 1))).unwrap();
    }
    let p = out("deck.pdf");
    let vector = export::pdf(&mut r, &d, &p).unwrap();
    let b = std::fs::read(&p).unwrap();
    println!("vector: {vector}, {} bytes", b.len());
    assert!(b.starts_with(b"%PDF"));
    let raster = export::raster_pdf(&mut r, &d, &[0, 1]).unwrap();
    std::fs::write(out("raster.pdf"), &raster).unwrap();
    assert!(raster.ends_with(b"%%EOF\n"));
}

#[test]
fn draws_the_expected_pixels() {
    let mut d = Document::default();
    let mut s = Slide::default();
    let mut e = Element::shape(Geom::Rect, 100.0, 100.0, 200.0, 100.0);
    if let Kind::Shape(s) = &mut e.kind {
        s.fill = Fill::Solid(Color::rgb(255, 0, 0));
    }
    let mut f = e.clone();
    (f.id, f.x, f.opacity) = (new_id(), 500.0, 0.5);
    s.elements = vec![e, f];
    s.background = Some(Fill::Solid(Color::rgb(0, 0, 255)));
    d.slides.push(std::sync::Arc::new(s));
    let mut r = Renderer::new().unwrap();
    let (w, _, px) = r.render_slide(&d, 0, 960, &Opts::default()).unwrap();
    let at = |x: usize, y: usize| <[u8; 4]>::try_from(&px[(y * w as usize + x) * 4..][..4]).unwrap();
    assert_eq!(at(10, 10), [0, 0, 255, 255]);
    assert_eq!(at(200, 150), [255, 0, 0, 255]);
    let mix = at(600, 150);
    assert!((126..=129).contains(&mix[0]) && (126..=129).contains(&mix[2]), "{mix:?}");
}

#[test]
fn keeps_motion() {
    let d = common::moving();
    let bytes = hexaslides::pptx_write::write(&d).unwrap();
    std::fs::write(out("moving.pptx"), &bytes).unwrap();
    let r = hexaslides::pptx_read::read(&bytes).unwrap();
    assert_eq!(d.slides.len(), r.slides.len());
    for (a, b) in d.slides.iter().zip(&r.slides) {
        assert_eq!((a.transition.kind, a.transition.dir, a.transition.dur), (b.transition.kind, b.transition.dir, b.transition.dur));
        assert_eq!(a.anims.len(), b.anims.len());
        for (p, q) in a.anims.iter().zip(&b.anims) {
            let at = |s: &Slide, a: &Anim| s.elements.iter().position(|e| e.id == a.target);
            assert_eq!(at(a, p), at(b, q));
            assert_eq!((p.effect, p.exit, p.para, p.dir, p.trigger, p.repeat, p.delay), (q.effect, q.exit, q.para, q.dir, q.trigger, q.repeat, q.delay));
            assert!((p.amount - q.amount).abs() < 0.01 && (p.by.0 - q.by.0).abs() < 0.1 && (p.by.1 - q.by.1).abs() < 0.1, "{p:?} {q:?}");
            assert!(p.effect == Effect::Appear || (p.dur - q.dur).abs() < 0.01, "{p:?} {q:?}");
        }
    }
}

/// Files from before the newer effects still open.
#[test]
fn old_animations_open() {
    let a: Anim = serde_json::from_str(r#"{"target":7,"effect":"Fly","exit":true,"dir":"Up","trigger":"After","dur":0.5,"delay":0.1}"#).unwrap();
    assert_eq!((a.target, a.effect, a.para, a.repeat), (7, Effect::Fly, None, 1));
}

/// Animating a paragraph moves that one and leaves the others alone.
#[test]
fn paragraphs_move_alone() {
    let d = common::moving();
    let mut one = d.clone();
    let id = d.slides[0].elements.last().unwrap().id;
    one.slide_mut(0).elements.retain(|e| e.id == id);
    let mut r = Renderer::new().unwrap();
    let mut rows = |mods: hexaslides::render::Mods| {
        let (w, h, px) = r.render_slide(&one, 0, 960, &Opts { mods: Some(&mods), ..Default::default() }).unwrap();
        (0..h as usize).map(|y| (0..w as usize).filter(|x| px[(y * w as usize + x) * 4] < 128).count()).collect::<Vec<_>>()
    };
    let hide = |p| ((id, Some(p)), hexaslides::render::ElMod { alpha: 0.0, ..Default::default() });
    let still = |p| ((id, Some(p)), hexaslides::render::ElMod { ..Default::default() });
    let full = rows(Default::default());
    let ink = |v: &[usize]| v.iter().sum::<usize>();
    assert!(ink(&full) > 300);
    // Drawing them one by one gives the same picture.
    assert_eq!(full, rows((0..3).map(still).collect()));
    assert_eq!(ink(&rows((0..3).map(hide).collect())), 0);
    let parts: usize = (0..3).map(|p| ink(&rows((0..3).filter(|q| *q != p).map(hide).collect()))).sum();
    assert_eq!(parts, ink(&full));
}
