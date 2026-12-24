//! Preset shapes as paths, shared by the renderer and the PowerPoint exporter.
use crate::model::{Geom, PathCmd};
use PathCmd::*;

/// (shape, name shown in the interface, PowerPoint preset name)
pub const SHAPES: &[(Geom, &str, &str)] = &[
    (Geom::Rect, "Rectangle", "rect"),
    (Geom::Round, "Rounded rectangle", "roundRect"),
    (Geom::Ellipse, "Ellipse", "ellipse"),
    (Geom::Triangle, "Triangle", "triangle"),
    (Geom::RightTriangle, "Right triangle", "rtTriangle"),
    (Geom::Diamond, "Diamond", "diamond"),
    (Geom::Parallelogram, "Parallelogram", "parallelogram"),
    (Geom::Trapezoid, "Trapezoid", "trapezoid"),
    (Geom::Pentagon, "Pentagon", "pentagon"),
    (Geom::Hexagon, "Hexagon", "hexagon"),
    (Geom::Octagon, "Octagon", "octagon"),
    (Geom::Star5, "5-point star", "star5"),
    (Geom::Star8, "8-point star", "star8"),
    (Geom::Plus, "Plus", "plus"),
    (Geom::ArrowRight, "Arrow right", "rightArrow"),
    (Geom::ArrowLeft, "Arrow left", "leftArrow"),
    (Geom::ArrowUp, "Arrow up", "upArrow"),
    (Geom::ArrowDown, "Arrow down", "downArrow"),
    (Geom::ArrowLeftRight, "Double arrow", "leftRightArrow"),
    (Geom::Chevron, "Chevron", "chevron"),
    (Geom::HomePlate, "Tag", "homePlate"),
    (Geom::Callout, "Speech bubble", "wedgeRoundRectCallout"),
    (Geom::Heart, "Heart", "heart"),
    (Geom::Cloud, "Cloud", "cloud"),
    (Geom::Donut, "Ring", "donut"),
    (Geom::Arc, "Arc", "arc"),
    (Geom::Cylinder, "Cylinder", "can"),
    (Geom::Frame, "Frame", "frame"),
    (Geom::Lightning, "Lightning bolt", "lightningBolt"),
];

pub fn label(g: &Geom) -> &'static str {
    match g {
        Geom::Line => "Line",
        Geom::Custom(_) => "Drawing",
        _ => SHAPES.iter().find(|s| s.0 == *g).map_or("Shape", |s| s.1),
    }
}

/// Default and largest value of the shape's adjustable proportion, relative to its shorter side.
pub fn adj_range(g: &Geom) -> Option<(f32, f32)> {
    Some(match g {
        Geom::Round => (0.16667, 0.5),
        Geom::Triangle => (0.5, 1.0),
        Geom::Parallelogram | Geom::Trapezoid | Geom::Hexagon => (0.25, 0.5),
        Geom::Octagon => (0.29289, 0.5),
        Geom::Star5 => (0.19098, 0.5),
        Geom::Star8 => (0.375, 0.5),
        Geom::Plus | Geom::Cylinder | Geom::Donut => (0.25, 0.5),
        Geom::Frame => (0.125, 0.5),
        Geom::Chevron | Geom::HomePlate => (0.5, 1.0),
        Geom::ArrowRight | Geom::ArrowLeft | Geom::ArrowUp | Geom::ArrowDown | Geom::ArrowLeftRight => (0.5, 1.0),
        _ => return None,
    })
}

const K: f32 = 0.552_284_8;

/// Elliptical arc as Bezier segments; angles in degrees, clockwise from the right.
pub fn arc(out: &mut Vec<PathCmd>, cx: f32, cy: f32, rx: f32, ry: f32, start: f32, sweep: f32, first: bool) {
    let n = (sweep.abs() / 90.0).ceil().max(1.0) as usize;
    let step = (sweep / n as f32).to_radians();
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = start.to_radians();
    let at = |a: f32| (cx + rx * a.cos(), cy + ry * a.sin());
    let p = at(a);
    out.push(if first { M(p.0, p.1) } else { L(p.0, p.1) });
    for _ in 0..n {
        let b = a + step;
        let ((x0, y0), (x1, y1)) = (at(a), at(b));
        out.push(C(
            x0 - k * rx * a.sin(),
            y0 + k * ry * a.cos(),
            x1 + k * rx * b.sin(),
            y1 - k * ry * b.cos(),
            x1,
            y1,
        ));
        a = b;
    }
}

fn poly(pts: &[(f32, f32)]) -> Vec<PathCmd> {
    let mut v: Vec<_> = pts.iter().enumerate().map(|(i, p)| if i == 0 { M(p.0, p.1) } else { L(p.0, p.1) }).collect();
    v.push(Z);
    v
}
fn ellipse(w: f32, h: f32) -> Vec<PathCmd> {
    let mut v = vec![];
    arc(&mut v, w / 2.0, h / 2.0, w / 2.0, h / 2.0, 0.0, 360.0, true);
    v.push(Z);
    v
}
fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<PathCmd> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let q = r * (1.0 - K);
    let (x1, y1) = (x + w, y + h);
    vec![
        M(x + r, y),
        L(x1 - r, y),
        C(x1 - q, y, x1, y + q, x1, y + r),
        L(x1, y1 - r),
        C(x1, y1 - q, x1 - q, y1, x1 - r, y1),
        L(x + r, y1),
        C(x + q, y1, x, y1 - q, x, y1 - r),
        L(x, y + r),
        C(x, y + q, x + q, y, x + r, y),
        Z,
    ]
}
/// Regular polygon or star squeezed so that it fills the box.
fn radial(n: usize, w: f32, h: f32, inner: Option<f32>) -> Vec<PathCmd> {
    let m = if inner.is_some() { n * 2 } else { n };
    let pts: Vec<_> = (0..m)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / m as f32 - std::f32::consts::FRAC_PI_2;
            let r = if i % 2 == 1 { inner.map_or(1.0, |v| v * 2.0) } else { 1.0 };
            (a.cos() * r, a.sin() * r)
        })
        .collect();
    let lo = pts.iter().fold((9.0f32, 9.0f32), |a, p| (a.0.min(p.0), a.1.min(p.1)));
    let hi = pts.iter().fold((-9.0f32, -9.0f32), |a, p| (a.0.max(p.0), a.1.max(p.1)));
    poly(&pts.iter().map(|p| ((p.0 - lo.0) / (hi.0 - lo.0) * w, (p.1 - lo.1) / (hi.1 - lo.1) * h)).collect::<Vec<_>>())
}

/// The outline in points for a box of `w` x `h`. Several subpaths fill with the even-odd rule.
pub fn path(g: &Geom, adj: Option<f32>, w: f32, h: f32) -> Vec<PathCmd> {
    let s = w.min(h);
    let a = adj.unwrap_or_else(|| adj_range(g).map_or(0.0, |r| r.0));
    // Arrow pointing right in a box of l x t.
    let arrow = |l: f32, t: f32| {
        let head = (a * l.min(t)).min(l);
        vec![(0.0, t * 0.25), (l - head, t * 0.25), (l - head, 0.0), (l, t / 2.0), (l - head, t), (l - head, t * 0.75), (0.0, t * 0.75)]
    };
    match g {
        Geom::Rect => poly(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]),
        Geom::Round => round_rect(0.0, 0.0, w, h, a * s),
        Geom::Ellipse => ellipse(w, h),
        Geom::Triangle => poly(&[(w * a, 0.0), (w, h), (0.0, h)]),
        Geom::RightTriangle => poly(&[(0.0, 0.0), (w, h), (0.0, h)]),
        Geom::Diamond => poly(&[(w / 2.0, 0.0), (w, h / 2.0), (w / 2.0, h), (0.0, h / 2.0)]),
        Geom::Parallelogram => {
            let d = (a * s).min(w);
            poly(&[(d, 0.0), (w, 0.0), (w - d, h), (0.0, h)])
        }
        Geom::Trapezoid => {
            let d = (a * s).min(w / 2.0);
            poly(&[(d, 0.0), (w - d, 0.0), (w, h), (0.0, h)])
        }
        Geom::Pentagon => radial(5, w, h, None),
        Geom::Hexagon => {
            let d = (a * s).min(w / 2.0);
            poly(&[(d, 0.0), (w - d, 0.0), (w, h / 2.0), (w - d, h), (d, h), (0.0, h / 2.0)])
        }
        Geom::Octagon => {
            let d = a * s;
            poly(&[(d, 0.0), (w - d, 0.0), (w, d), (w, h - d), (w - d, h), (d, h), (0.0, h - d), (0.0, d)])
        }
        Geom::Star5 => radial(5, w, h, Some(a)),
        Geom::Star8 => radial(8, w, h, Some(a)),
        Geom::Plus => {
            let d = a * s;
            poly(&[
                (d, 0.0), (w - d, 0.0), (w - d, d), (w, d), (w, h - d), (w - d, h - d),
                (w - d, h), (d, h), (d, h - d), (0.0, h - d), (0.0, d), (d, d),
            ])
        }
        Geom::ArrowRight => poly(&arrow(w, h)),
        Geom::ArrowLeft => poly(&arrow(w, h).iter().map(|p| (w - p.0, p.1)).collect::<Vec<_>>()),
        Geom::ArrowDown => poly(&arrow(h, w).iter().map(|p| (p.1, p.0)).collect::<Vec<_>>()),
        Geom::ArrowUp => poly(&arrow(h, w).iter().map(|p| (p.1, h - p.0)).collect::<Vec<_>>()),
        Geom::ArrowLeftRight => {
            let d = (a * s).min(w / 2.0);
            poly(&[
                (0.0, h / 2.0), (d, 0.0), (d, h * 0.25), (w - d, h * 0.25), (w - d, 0.0),
                (w, h / 2.0), (w - d, h), (w - d, h * 0.75), (d, h * 0.75), (d, h),
            ])
        }
        Geom::Chevron => {
            let d = (a * s).min(w);
            poly(&[(0.0, 0.0), (w - d, 0.0), (w, h / 2.0), (w - d, h), (0.0, h), (d, h / 2.0)])
        }
        Geom::HomePlate => {
            let d = (a * s).min(w);
            poly(&[(0.0, 0.0), (w - d, 0.0), (w, h / 2.0), (w - d, h), (0.0, h)])
        }
        Geom::Callout => {
            // The tail tip matches PowerPoint's default: 20.8% left of and 62.5% below the centre.
            let mut v = round_rect(0.0, 0.0, w, h, s / 6.0);
            let tail = [L(w * 0.41667, h), L(w * 0.29167, h * 1.125), L(w * 0.16667, h)];
            v.splice(5..5, tail);
            v
        }
        Geom::Heart => vec![
            M(w * 0.5, h * 0.25),
            C(w * 0.70833, -h / 3.0, w * 1.52083, h * 0.25, w * 0.5, h),
            C(-w * 0.52083, h * 0.25, w * 0.29167, -h / 3.0, w * 0.5, h * 0.25),
            Z,
        ],
        Geom::Cloud => {
            let mut v = vec![];
            let lobes = [
                (0.20, 0.42, 0.17, 0.24, 125.0, 165.0), (0.38, 0.24, 0.16, 0.21, 190.0, 125.0),
                (0.60, 0.20, 0.15, 0.19, 200.0, 125.0), (0.79, 0.34, 0.16, 0.22, 235.0, 130.0),
                (0.84, 0.60, 0.155, 0.23, 300.0, 140.0), (0.63, 0.77, 0.17, 0.21, 10.0, 130.0),
                (0.38, 0.79, 0.16, 0.20, 40.0, 120.0), (0.17, 0.66, 0.155, 0.20, 80.0, 145.0),
            ];
            for (i, l) in lobes.iter().enumerate() {
                arc(&mut v, l.0 * w, l.1 * h, l.2 * w, l.3 * h, l.4, l.5, i == 0);
            }
            v.push(Z);
            v
        }
        Geom::Donut => {
            let mut v = ellipse(w, h);
            let d = a * s;
            arc(&mut v, w / 2.0, h / 2.0, (w / 2.0 - d).max(0.0), (h / 2.0 - d).max(0.0), 0.0, -360.0, true);
            v.push(Z);
            v
        }
        Geom::Arc => {
            let mut v = vec![];
            arc(&mut v, w / 2.0, h / 2.0, w / 2.0, h / 2.0, -90.0, 90.0, true);
            v
        }
        Geom::Cylinder => {
            let r = (a * s / 2.0).min(h / 2.0);
            let mut v = vec![];
            arc(&mut v, w / 2.0, r, w / 2.0, r, 180.0, 180.0, true);
            arc(&mut v, w / 2.0, h - r, w / 2.0, r, 0.0, 180.0, false);
            v.push(Z);
            // The front rim is an open line so that it is stroked but adds no area.
            arc(&mut v, w / 2.0, r, w / 2.0, r, 0.0, 180.0, true);
            v
        }
        Geom::Frame => {
            let d = a * s;
            let mut v = poly(&[(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]);
            v.extend(poly(&[(d, d), (d, h - d), (w - d, h - d), (w - d, d)]));
            v
        }
        Geom::Lightning => poly(
            &[
                (8472.0, 0.0), (12860.0, 6080.0), (11050.0, 6797.0), (16577.0, 12007.0), (14767.0, 12877.0),
                (21600.0, 21600.0), (10012.0, 14915.0), (12222.0, 13987.0), (5022.0, 9705.0), (7602.0, 8382.0), (0.0, 3890.0),
            ]
            .map(|p: (f32, f32)| (p.0 / 21600.0 * w, p.1 / 21600.0 * h)),
        ),
        Geom::Line => vec![M(0.0, 0.0), L(w, h)],
        Geom::Custom(p) => scale(p, w, h),
    }
}

pub fn scale(p: &[PathCmd], w: f32, h: f32) -> Vec<PathCmd> {
    p.iter()
        .map(|c| match *c {
            M(x, y) => M(x * w, y * h),
            L(x, y) => L(x * w, y * h),
            C(a, b, c, d, e, f) => C(a * w, b * h, c * w, d * h, e * w, f * h),
            Z => Z,
        })
        .collect()
}

/// Turns freehand points into a smooth path. Returns its box (x, y, w, h) and the path in it.
pub fn freehand(pts: &[(f32, f32)]) -> ([f32; 4], Vec<PathCmd>) {
    let mut p: Vec<(f32, f32)> = vec![pts[0]];
    for q in pts {
        let l = p[p.len() - 1];
        if (q.0 - l.0).hypot(q.1 - l.1) > 2.0 {
            p.push(*q);
        }
    }
    if p.len() == 1 {
        p.push((p[0].0 + 0.5, p[0].1 + 0.5));
    }
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for q in &p {
        b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
    }
    let (w, h) = ((b[2] - b[0]).max(1.0), (b[3] - b[1]).max(1.0));
    let n = |q: (f32, f32)| ((q.0 - b[0]) / w, (q.1 - b[1]) / h);
    let at = |i: isize| p[i.clamp(0, p.len() as isize - 1) as usize];
    let s = n(p[0]);
    let mut out = vec![M(s.0, s.1)];
    for i in 0..p.len() as isize - 1 {
        // Catmull-Rom to Bezier.
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        let c1 = n((p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0));
        let c2 = n((p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0));
        let e = n(p2);
        out.push(C(c1.0, c1.1, c2.0, c2.1, e.0, e.1));
    }
    ([b[0], b[1], w, h], out)
}

/// Where the text of a shape goes: left, top, right, bottom in its box.
pub fn text_rect(g: &Geom, adj: Option<f32>, w: f32, h: f32) -> [f32; 4] {
    let a = adj.unwrap_or_else(|| adj_range(g).map_or(0.0, |r| r.0));
    let s = w.min(h);
    let f = |l: f32, t: f32, r: f32, b: f32| [w * l, h * t, w * r, h * b];
    match g {
        Geom::Ellipse | Geom::Donut => f(0.146, 0.146, 0.854, 0.854),
        Geom::Round => {
            let d = a * s * 0.29289;
            [d, d, w - d, h - d]
        }
        Geom::Triangle => f(a / 2.0, 0.5, (a + 1.0) / 2.0, 1.0),
        Geom::RightTriangle => f(0.083, 0.583, 0.583, 0.917),
        Geom::Diamond => f(0.25, 0.25, 0.75, 0.75),
        Geom::Star5 => f(0.31, 0.38, 0.69, 0.76),
        Geom::Star8 => f(0.2, 0.2, 0.8, 0.8),
        Geom::Heart => f(0.17, 0.25, 0.83, 0.67),
        Geom::Cloud => f(0.14, 0.15, 0.79, 0.81),
        Geom::Pentagon => f(0.19, 0.24, 0.81, 1.0),
        Geom::ArrowRight | Geom::ArrowLeft | Geom::ArrowLeftRight => f(0.0, 0.25, 1.0, 0.75),
        Geom::ArrowUp | Geom::ArrowDown => f(0.25, 0.0, 0.75, 1.0),
        Geom::Chevron => {
            let d = (a * s).min(w / 2.5);
            [d, 0.0, w - d, h]
        }
        Geom::Cylinder => [0.0, a * s, w, h - a * s / 2.0],
        Geom::Frame => [a * s, a * s, w - a * s, h - a * s],
        Geom::Hexagon | Geom::Octagon | Geom::Parallelogram | Geom::Trapezoid => f(0.12, 0.08, 0.88, 0.92),
        _ => [0.0, 0.0, w, h],
    }
}
