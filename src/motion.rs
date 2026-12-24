//! How things move in a slide show: the state of animated elements at any moment, and the slides
//! in between two slides that morph into each other.
use crate::model::*;
use crate::render::{ElMod, Mods};
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};

/// Fast at first, then slowing down.
fn ease(p: f32) -> f32 {
    1.0 - (1.0 - p).powi(3)
}
/// Slow at both ends.
pub fn smooth(p: f32) -> f32 {
    p * p * (3.0 - 2.0 * p)
}
/// Falls to 1 and bounces there.
pub fn bounce(p: f32) -> f32 {
    let (n, d) = (7.5625, 2.75);
    let f = |x: f32, add: f32| n * x * x + add;
    match p * d {
        x if x < 1.0 => f(x / d, 0.0),
        x if x < 2.0 => f((x - 1.5) / d, 0.75),
        x if x < 2.5 => f((x - 2.25) / d, 0.9375),
        x => f((x - 2.625) / d, 0.984375),
    }
}
/// How far above its place a bouncing element starts, as a part of the slide's height.
pub const DROP: f32 = 0.35;
/// How far a rising element travels, as a part of the slide's height.
pub const RISE: f32 = 0.1;
/// Degrees that a shaking element turns to either side.
pub const SHAKE: f32 = 5.0;

/// An element that is partly there: `v` runs from 0 to 1 when it comes in, and back when it leaves.
fn showing(a: &Anim, v: f32, b: [f32; 4], page: (f32, f32)) -> ElMod {
    let mut m = ElMod::default();
    if v <= 0.0 {
        m.alpha = 0.0;
        return m;
    }
    if v >= 1.0 {
        return m;
    }
    let q = 1.0 - ease(v);
    match a.effect {
        Effect::Fade => m.alpha = v,
        Effect::Zoom => m.scale = ease(v),
        Effect::Wipe => {
            m.clip = Some(match a.dir {
                Dir::Left => [-0.1, -0.1, v, 1.1],
                Dir::Right => [1.0 - v, -0.1, 1.1, 1.1],
                Dir::Up => [-0.1, -0.1, 1.1, v],
                Dir::Down => [-0.1, 1.0 - v, 1.1, 1.1],
            })
        }
        Effect::Fly => match a.dir {
            Dir::Left => m.dx = -b[2] * q,
            Dir::Right => m.dx = (page.0 - b[0]) * q,
            Dir::Up => m.dy = -b[3] * q,
            Dir::Down => m.dy = (page.1 - b[1]) * q,
        },
        Effect::Rise => {
            m.alpha = v;
            m.dy = page.1 * RISE * if a.dir == Dir::Up { -q } else { q };
        }
        Effect::Bounce => {
            m.alpha = (v * 5.0).min(1.0);
            m.dy = -page.1 * DROP * (1.0 - bounce(v));
        }
        Effect::Turn => {
            m.alpha = v;
            m.scale = ease(v);
            m.rot = 90.0 * q;
        }
        Effect::Stretch => m.wide = ease(v),
        Effect::Split => m.clip = Some([0.5 - v * 0.6, -0.1, 0.5 + v * 0.6, 1.1]),
        _ => {}
    }
    m
}

/// Adds an effect that plays on an element which stays; `p` runs from 0 to 1.
fn play(m: &mut ElMod, a: &Anim, p: f32) {
    let e = smooth(p);
    match a.effect {
        Effect::Pulse => m.scale *= 1.0 + 0.12 * (p * PI).sin(),
        Effect::Spin if p < 1.0 => m.rot += ease(p) * 360.0,
        Effect::Grow => m.scale *= 1.0 + (a.amount - 1.0) * e,
        Effect::Shake if p < 1.0 => m.rot += SHAKE * (p * TAU * 2.0).sin(),
        Effect::Blink if p < 0.5 => m.alpha = 0.0,
        Effect::Dim => m.alpha *= 1.0 + (a.amount - 1.0) * p,
        Effect::Move => {
            m.dx += a.by.0 * e;
            m.dy += a.by.1 * e;
        }
        Effect::Circle if p < 1.0 => {
            let c = (a.by.0 / 2.0, a.by.1 / 2.0);
            let r = rotate(c, e * 360.0);
            m.dx += c.0 - r.0;
            m.dy += c.1 - r.1;
        }
        _ => {}
    }
}

/// State of every animated element at a moment `t` seconds into a step.
pub fn state(doc: &Document, slide: &Slide, step: usize, t: f32) -> Mods {
    // Whether an element is there, and what has been done to it, add up separately.
    let mut out: HashMap<(Id, Option<usize>), (ElMod, ElMod)> = HashMap::new();
    // What enters later is hidden at first.
    for a in slide.anims.iter().filter(|a| a.effect.class() == Class::Show) {
        out.entry((a.target, a.para)).or_insert_with(|| (ElMod { alpha: if a.exit { 1.0 } else { 0.0 }, ..Default::default() }, ElMod::default()));
    }
    for (n, s) in slide.steps().iter().enumerate().take(step + 1) {
        for (i, start) in s {
            let a = &slide.anims[*i];
            let time = if n < step { f32::MAX } else { t - start };
            let Some(e) = slide.el(a.target).filter(|_| time >= 0.0) else { continue };
            let (here, done) = out.entry((a.target, a.para)).or_default();
            // Which part of the last or current round has passed.
            let p = if time >= a.length() { 1.0 } else { (time / a.dur).fract() };
            if a.effect.class() == Class::Show {
                *here = showing(a, if a.exit { 1.0 - p } else { p }, e.bounds(), (doc.width, doc.height));
            } else {
                play(done, a, p);
            }
        }
    }
    let join = |(a, b): (ElMod, ElMod)| ElMod { alpha: a.alpha * b.alpha, dx: a.dx + b.dx, dy: a.dy + b.dy, scale: a.scale * b.scale, wide: a.wide, rot: a.rot + b.rot, clip: a.clip };
    out.into_iter().map(|(k, m)| (k, join(m))).collect()
}

/// How long a step takes until everything in it has finished.
pub fn length(slide: &Slide, step: usize) -> f32 {
    slide.steps().get(step).map_or(0.0, |s| s.iter().map(|(i, t)| t + slide.anims[*i].length()).fold(0.0, f32::max))
}

// ---------- morph ----------

fn mix(a: f32, b: f32, f: f32) -> f32 {
    a + (b - a) * f
}
fn mix_color(a: &Color, b: &Color, f: f32, t: &Theme) -> Color {
    if a == b {
        return *a;
    }
    let (p, q) = (a.resolve(t), b.resolve(t));
    let c = |i: usize| (mix(p[i], q[i], f) * 255.0).round() as u8;
    Color::rgb(c(0), c(1), c(2)).alpha(mix(p[3], q[3], f))
}

/// Finds which element of the old slide became which one of the new slide.
fn pairs(old: &[&Element], new: &[&Element]) -> Vec<Option<usize>> {
    let shape = |a: &Element, b: &Element| match (&a.kind, &b.kind) {
        (Kind::Shape(a), Kind::Shape(b)) => a.geom == b.geom,
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
    };
    // From the surest sign to the weakest. Names that start with !! are a promise by the author, as in PowerPoint.
    let tests: [&dyn Fn(&Element, &Element) -> bool; 6] = [
        &|a, b| a.name.starts_with("!!") && a.name == b.name,
        &|a, b| a.id == b.id,
        &|a, b| match (&a.kind, &b.kind) {
            (Kind::Picture(p), Kind::Picture(q)) => p.media == q.media,
            (Kind::Chart(p), Kind::Chart(q)) => p == q || !p.title.is_empty() && p.title == q.title,
            _ => shape(a, b) && !a.plain().is_empty() && a.plain() == b.plain(),
        },
        &|a, b| !a.name.is_empty() && a.name == b.name && shape(a, b),
        &|a, b| a.placeholder == Some(Placeholder::Title) && b.placeholder == a.placeholder,
        &|a, b| matches!(a.kind, Kind::Shape(_)) && shape(a, b) && a.plain().is_empty() && b.plain().is_empty(),
    ];
    let mut out = vec![None; new.len()];
    let mut used = vec![false; old.len()];
    for same in tests {
        for (n, b) in new.iter().enumerate() {
            if out[n].is_none() {
                if let Some(o) = (0..old.len()).find(|o| !used[*o] && same(old[*o], b)) {
                    used[o] = true;
                    out[n] = Some(o);
                }
            }
        }
    }
    out
}

/// The contents in between, if one can turn into the other.
fn mix_kind(a: &Kind, b: &Kind, f: f32, t: &Theme) -> Option<Kind> {
    if a == b {
        return Some(b.clone());
    }
    match (a, b) {
        (Kind::Shape(p), Kind::Shape(q)) if p.geom == q.geom => {
            let mut s = q.clone();
            s.fill = match (&p.fill, &q.fill) {
                (x, y) if x == y => y.clone(),
                (Fill::Solid(x), Fill::Solid(y)) => Fill::Solid(mix_color(x, y, f, t)),
                (Fill::None, Fill::Solid(y)) => Fill::Solid(y.alpha(y.alpha * f)),
                (Fill::Solid(x), Fill::None) => Fill::Solid(x.alpha(x.alpha * (1.0 - f))),
                _ => return None,
            };
            s.stroke.width = mix(p.stroke.width, q.stroke.width, f);
            s.stroke.color = match (&p.stroke.color, &q.stroke.color) {
                (Some(x), Some(y)) => Some(mix_color(x, y, f, t)),
                (None, Some(y)) => Some(y.alpha(y.alpha * f)),
                (Some(x), None) => {
                    s.stroke = p.stroke.clone();
                    Some(x.alpha(x.alpha * (1.0 - f)))
                }
                (None, None) => None,
            };
            if let (Some(x), Some(y)) = (p.adj, q.adj) {
                s.adj = Some(mix(x, y, f));
            }
            let (x, y) = (&p.text, &mut s.text);
            if x.anchor != y.anchor || x.paras.len() != y.paras.len() {
                return None;
            }
            for (x, y) in x.paras.iter().zip(&mut y.paras) {
                if x.align != y.align || x.list != y.list || x.runs.len() != y.runs.len() {
                    return None;
                }
                for (x, y) in x.runs.iter().zip(&mut y.runs) {
                    if x.text != y.text || (x.style.bold, x.style.italic, &x.style.font) != (y.style.bold, y.style.italic, &y.style.font) {
                        return None;
                    }
                    y.style.size = mix(x.style.size, y.style.size, f);
                    y.style.color = mix_color(&x.style.color, &y.style.color, f, t);
                }
            }
            Some(Kind::Shape(s))
        }
        (Kind::Picture(p), Kind::Picture(q)) if p.media == q.media && p.geom == q.geom => {
            let mut s = q.clone();
            s.crop.iter_mut().zip(p.crop).for_each(|(y, x)| *y = mix(x, *y, f));
            Some(Kind::Picture(s))
        }
        _ => None,
    }
}

/// The slide between two others; `f` runs from 0 to 1. Goes with changes that hide what has yet to appear.
pub fn morph(doc: &Document, old: &Slide, new: &Slide, f: f32) -> (Slide, Mods) {
    let f = smooth(f);
    let there = |m: &Mods, e: &Element| m.get(&(e.id, None)).is_none_or(|m| m.alpha > 0.0);
    let last = state(doc, old, old.steps().len(), 0.0);
    let mut first = state(doc, new, 0, -1.0);
    // Continue from where the animations of the old slide left everything.
    let left: Vec<Element> = old
        .elements
        .iter()
        .filter(|e| there(&last, e))
        .map(|e| {
            let mut e = e.clone();
            if let Some(m) = last.get(&(e.id, None)) {
                (e.x, e.y, e.opacity) = (e.x + m.dx, e.y + m.dy, e.opacity * m.alpha);
            }
            e
        })
        .collect();
    let a: Vec<&Element> = left.iter().collect();
    let b: Vec<&Element> = new.elements.iter().filter(|e| there(&first, e)).collect();
    let pairs = pairs(&a, &b);
    let mut out = Slide { elements: vec![], anims: vec![], ..old.clone() };
    // The new background fades in over the old one.
    let bg = |s: &Slide| s.background.clone().unwrap_or(Fill::Solid(Color::theme(BG)));
    if bg(old) != bg(new) {
        let mut page = Element::shape(Geom::Rect, 0.0, 0.0, doc.width, doc.height);
        if let Kind::Shape(s) = &mut page.kind {
            (s.fill, s.stroke) = (bg(new), Stroke::default());
        }
        page.opacity = f;
        out.elements.push(page);
    }
    for (i, e) in a.iter().enumerate() {
        if !pairs.contains(&Some(i)) {
            // Gone quickly, so that it isn't in the way.
            out.elements.push(Element { opacity: e.opacity * (1.0 - f * 1.6).max(0.0), id: 0, ..(*e).clone() });
        }
    }
    for (e, from) in b.iter().zip(&pairs) {
        let Some(o) = from.map(|i| a[i]) else {
            out.elements.push(Element { opacity: e.opacity * (f * 1.6 - 0.6).max(0.0), ..(*e).clone() });
            continue;
        };
        let turn = (e.rot - o.rot + 180.0).rem_euclid(360.0) - 180.0;
        let place = |c: &Element, kind: Kind, opacity: f32| {
            let mut n = Element { kind, opacity, x: mix(o.x, e.x, f), y: mix(o.y, e.y, f), rot: o.rot + turn * f, ..c.clone() };
            n.set_size(mix(o.w, e.w, f), mix(o.h, e.h, f));
            n
        };
        if let Some(k) = mix_kind(&o.kind, &e.kind, f, &doc.theme).filter(|_| (o.flip_h, o.flip_v) == (e.flip_h, e.flip_v)) {
            out.elements.push(place(e, k, mix(o.opacity, e.opacity, f)));
        } else {
            // Fade from one to the other on the way.
            out.elements.push(Element { id: 0, ..place(o, o.kind.clone(), o.opacity * (1.0 - f)) });
            out.elements.push(place(e, e.kind.clone(), e.opacity * f));
        }
    }
    first.retain(|_, m| m.alpha <= 0.0);
    (out, first)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn two() -> (Slide, Id, Id) {
        let mut s = Slide::default();
        s.elements = (0..2).map(|i| Element::shape(Geom::Rect, i as f32 * 100.0, 0.0, 50.0, 50.0)).collect();
        let (a, b) = (s.elements[0].id, s.elements[1].id);
        (s, a, b)
    }
    #[test]
    fn steps_and_states() {
        let (mut s, a, b) = two();
        let an = |target, effect, exit, trigger| Anim { exit, trigger, dur: 1.0, ..Anim::new(target, effect) };
        s.anims = vec![an(a, Effect::Fade, false, Trigger::Click), an(b, Effect::Fly, false, Trigger::After), an(a, Effect::Fade, true, Trigger::Click)];
        assert_eq!(s.steps(), vec![vec![], vec![(0, 0.0), (1, 1.0)], vec![(2, 0.0)]]);
        assert_eq!(length(&s, 1), 2.0);
        let d = Document::default();
        let (a, b) = ((a, None), (b, None));
        let at = |step, t| state(&d, &s, step, t);
        assert_eq!((at(0, 9.0)[&a].alpha, at(0, 9.0)[&b].alpha), (0.0, 0.0));
        assert_eq!((at(1, 0.5)[&a].alpha, at(1, 0.5)[&b].alpha), (0.5, 0.0));
        assert!(at(1, 1.2)[&b].dx < 0.0);
        assert_eq!(at(1, 5.0)[&b], ElMod::default());
        assert_eq!((at(2, 1.0)[&a].alpha, at(2, 1.0)[&b].alpha), (0.0, 1.0));
    }
    /// Every effect starts and ends where it should, and does something in between.
    #[test]
    fn every_effect() {
        use Effect::*;
        let d = Document::default();
        let (mut s, a, _) = two();
        for e in [Appear, Fade, Fly, Wipe, Zoom, Rise, Bounce, Turn, Stretch, Split, Pulse, Spin, Grow, Shake, Blink, Dim, Move, Circle] {
            for exit in [false, true] {
                s.anims = vec![Anim { exit, dur: 1.0, ..Anim::new(a, e) }];
                let at = |t| state(&d, &s, 1, t)[&(a, None)];
                let whole = ElMod::default();
                if e.class() == Class::Show {
                    let hidden = |m: ElMod| m.alpha == 0.0;
                    assert_eq!((hidden(state(&d, &s, 0, 9.0)[&(a, None)]), hidden(at(9.0))), (!exit, exit), "{e:?}");
                    assert!(e == Appear || at(0.4) != whole && !hidden(at(0.4)), "{e:?}");
                } else {
                    assert!((0..9).any(|i| at(i as f32 / 10.0) != whole), "{e:?}");
                    assert_eq!(at(9.0) == whole, !matches!(e, Grow | Dim | Move), "{e:?}");
                }
                let m = at(0.4);
                assert!([m.alpha, m.dx, m.dy, m.scale, m.wide, m.rot].iter().all(|v| v.is_finite()));
            }
        }
    }
    #[test]
    fn effects_add_up() {
        let (mut s, a, _) = two();
        let again = Anim { trigger: Trigger::After, ..Anim::new(a, Effect::Move) };
        let shown = Anim { trigger: Trigger::After, ..Anim::new(a, Effect::Fade) };
        s.anims = vec![Anim { by: (100.0, 50.0), ..Anim::new(a, Effect::Move) }, Anim { repeat: 3, ..Anim::new(a, Effect::Pulse) }, again, shown];
        assert_eq!(s.anims[1].length(), 1.5);
        let m = state(&Document::default(), &s, 2, 99.0)[&(a, None)];
        assert_eq!((m.dx, m.dy, m.alpha), (300.0, 50.0, 1.0));
        assert!((bounce(1.0) - 1.0).abs() < 1e-5 && bounce(0.0) == 0.0);
    }
    #[test]
    fn morphing() {
        let d = Document::default();
        let (mut old, a, _) = two();
        old.elements[1] = Element::text_box("Hello", TextStyle::default(), 0.0, 200.0, 100.0, 30.0);
        old.anims = vec![Anim { by: (0.0, 40.0), ..Anim::new(a, Effect::Move) }];
        let mut new = old.duplicate();
        new.anims.clear();
        (new.elements[0].x, new.elements[0].w, new.elements[0].rot) = (400.0, 150.0, -90.0);
        (new.elements[1].y, new.elements[1].opacity) = (300.0, 0.5);
        new.elements.push(Element::shape(Geom::Ellipse, 0.0, 0.0, 10.0, 10.0));
        // Swapping the order must not confuse them.
        new.elements.swap(0, 1);
        let get = |f| morph(&d, &old, &new, f).0.elements;
        let (from, half, to) = (get(0.0), get(0.5), get(1.0));
        assert_eq!(half.len(), 3);
        assert_eq!((from[1].x, from[1].y, from[1].w), (0.0, 40.0, 50.0));
        assert_eq!((half[1].x, half[1].y, half[1].w, half[1].rot), (200.0, 20.0, 100.0, -45.0));
        assert_eq!((half[0].y, half[0].opacity), (250.0, 0.75));
        assert_eq!((from[2].opacity, to[2].opacity), (0.0, 1.0));
        assert_eq!(to, new.elements);
    }
}
