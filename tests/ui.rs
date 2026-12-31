//! Drives the real interface with mouse and keyboard events, without opening a window.
mod common;
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexaslides::app::{App, Cmd, Tab, Tool};
use hexaslides::model::*;

type H<'a> = Harness<'a, App>;

/// Stands in for the system fonts that eframe finds when running for real.
fn system_font(r: &egui::epaint::text::FallbackRequest<'_>) -> Option<egui::epaint::text::FontInsert> {
    let cjk = r.cluster.chars().next()? > '\u{2E80}';
    let files: &[&str] = if cjk {
        &[
            "C:/Windows/Fonts/msyh.ttc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        ]
    } else {
        &["C:/Windows/Fonts/seguisym.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/System/Library/Fonts/Apple Symbols.ttf"]
    };
    let (file, data) = files.iter().find_map(|f| Some((*f, std::fs::read(f).ok()?)))?;
    Some(egui::epaint::text::FontInsert::new(file, egui::FontData::from_owned(data), vec![]))
}
/// The graphics interface that the drawing engine can share.
fn graphics() -> egui_kittest::wgpu::WgpuTestRenderer {
    use eframe::{egui_wgpu, wgpu};
    let mut s = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    s.native_adapter_selector = Some(std::sync::Arc::new(|all: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| {
        let direct = cfg!(all(windows, not(feature = "skia")));
        let own = |b| if direct { b == wgpu::Backend::Dx12 } else { matches!(b, wgpu::Backend::Vulkan | wgpu::Backend::Metal) };
        let fit: Vec<_> = all.iter().filter(|a| own(a.get_info().backend)).cloned().collect();
        hexaslides::render::best_adapter(&fit, surface)
    }));
    egui_kittest::wgpu::WgpuTestRenderer::from_setup(s.into())
}
/// Set HEXA_GPU to run every test with slides drawn in place, and HEXA_MOTION to run them with
/// the motion of the interface, which the test harness turns off.
fn app() -> H<'static> {
    app_on(std::env::var_os("HEXA_GPU").is_some())
}
fn app_on(gpu: bool) -> H<'static> {
    let mut b = Harness::builder().with_size(vec2(1360.0, 820.0)).with_step_dt(1.0 / 30.0).with_theme(egui::Theme::Light);
    if gpu {
        b = b.renderer(graphics());
    }
    let mut h = b.build_eframe(|cc| {
        cc.egui_ctx.add_font_provider(std::sync::Arc::new(system_font));
        let mut a = App::new(&cc.egui_ctx, false, None).unwrap();
        if gpu {
            a.share(cc.wgpu_render_state.as_ref().unwrap(), true);
            assert!(a.is_shared(), "{}", a.graphics);
        }
        a
    });
    if std::env::var_os("HEXA_MOTION").is_some() {
        let ctx = h.ctx.clone();
        h.state_mut().animate(&ctx, true);
    }
    h.run_steps(3);
    h
}
#[test]
fn phone() {
    use hexaslides::app::Page;
    let mut h = app();
    h.set_size(vec2(390.0, 800.0));
    h.run_steps(4);
    let look = |h: &mut H, name: &str| {
        if std::env::var_os("HEXA_GPU").is_some() {
            std::fs::create_dir_all("target/shots").unwrap();
            h.render().unwrap().save(format!("target/shots/{name}.png")).unwrap();
        }
    };
    look(&mut h, "phone");
    for (name, page) in [("Format", Page::Format), ("Notes", Page::Notes), ("All slides", Page::List), ("Slide", Page::Slide)] {
        h.get_all_by_label(name).last().unwrap().click();
        h.run_steps(4);
        assert_eq!(h.state().page, page);
        look(&mut h, &format!("phone-{name}"));
    }
    let r = h.get_all_by_label_contains("Present").last().unwrap().rect();
    assert!(r.right() <= 390.0 && r.left() >= 0.0);
}
/// An app showing one slide with the given elements.
fn with(els: Vec<Element>) -> H<'static> {
    let mut h = app();
    let a = h.state_mut();
    a.slide_mut().elements = els;
    h.run_steps(20);
    h
}
fn at(h: &H, x: f32, y: f32) -> Pos2 {
    h.state().on_screen((x, y))
}
fn button(h: &mut H, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers });
    h.step();
}
fn drag_with(h: &mut H, a: (f32, f32), b: (f32, f32), m: Modifiers) {
    let (p, q) = (at(h, a.0, a.1), at(h, b.0, b.1));
    h.event(Event::PointerMoved(p));
    h.step();
    button(h, p, true, m);
    for i in 1..=4 {
        h.event(Event::PointerMoved(p + (q - p) * i as f32 / 4.0));
        h.step();
    }
    button(h, q, false, m);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    // Far enough apart that two clicks are not a double click.
    h.run_steps(20);
}
fn drag(h: &mut H, a: (f32, f32), b: (f32, f32)) {
    drag_with(h, a, b, Modifiers::ALT);
}
fn click(h: &mut H, x: f32, y: f32) {
    drag_with(h, (x, y), (x, y), Modifiers::NONE);
}
fn key(h: &mut H, m: Modifiers, k: Key) {
    h.key_press_modifiers(m, k);
    h.run_steps(2);
}
fn typ(h: &mut H, t: &str) {
    h.event(Event::Text(t.into()));
    h.run_steps(2);
}
fn rect(x: f32, y: f32) -> Element {
    Element::shape(Geom::Rect, x, y, 100.0, 80.0)
}
fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}
fn shot(h: &mut H, name: &str) {
    // One at a time: tests run side by side and would keep each other's pictures waiting.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if let Ok(d) = std::env::var("HEXA_OUT") {
        let _one = ONE.lock();
        h.render().unwrap().save(format!("{d}/{name}.png")).unwrap();
    }
}

/// Slides drawn straight into the window look like those that are copied over.
#[test]
fn drawing_in_place() {
    let shots = [false, true].map(|gpu| {
        let mut h = app_on(gpu);
        h.state_mut().open_path("tests/sample.pptx".as_ref());
        h.run_steps(4);
        (0..6)
            .map(|i| {
                h.state_mut().cur = i;
                // The second size makes the textures anew.
                h.set_size(if i < 3 { vec2(1360.0, 820.0) } else { vec2(1200.0, 700.0) });
                h.run_steps(4);
                let r = h.render().unwrap();
                if let Ok(d) = std::env::var("HEXA_OUT") {
                    r.save(format!("{d}/place-{i}-{gpu}.png")).unwrap();
                }
                r
            })
            .collect::<Vec<_>>()
    });
    for (i, (a, b)) in shots[0].iter().zip(&shots[1]).enumerate() {
        assert_eq!(a.dimensions(), b.dimensions());
        let far = a.pixels().zip(b.pixels()).filter(|(p, q)| p.0.iter().zip(q.0).any(|(x, y)| x.abs_diff(y) > 60)).count();
        let share = far as f32 / (a.width() * a.height()) as f32;
        assert!(share < 0.01, "slide {}: {:.2}% of the window differs", i + 1, share * 100.0);
    }
}

#[test]
fn move_resize_rotate_and_undo() {
    let mut h = with(vec![rect(200.0, 200.0)]);
    let id = h.state().slide().elements[0].id;
    let get = |h: &H| h.state().el(id).unwrap().clone();
    drag(&mut h, (250.0, 240.0), (350.0, 290.0));
    let e = get(&h);
    assert!(near(e.x, 300.0) && near(e.y, 250.0), "{} {}", e.x, e.y);
    assert_eq!(h.state().sel, [id]);
    // The bottom right corner; the opposite corner stays.
    drag(&mut h, (400.0, 330.0), (450.0, 350.0));
    let e = get(&h);
    assert!(near(e.w, 150.0) && near(e.h, 100.0) && near(e.x, 300.0) && near(e.y, 250.0), "{e:?}");
    // The rotation knob is 24 screen points above; drag it to the right of the shape.
    let k = (at(&h, 100.0, 0.0).x - at(&h, 0.0, 0.0).x) / 100.0;
    drag(&mut h, (375.0, 250.0 - 24.0 / k), (600.0, 300.0));
    assert!(near(get(&h).rot, 90.0), "{}", get(&h).rot);
    let ctrl = Modifiers::COMMAND;
    for _ in 0..3 {
        assert!(h.state().can_undo());
        key(&mut h, ctrl, Key::Z);
    }
    let e = get(&h);
    assert!(near(e.x, 200.0) && near(e.w, 100.0) && e.rot == 0.0);
    for _ in 0..3 {
        key(&mut h, ctrl, Key::Y);
    }
    assert!(near(get(&h).rot, 90.0));
    assert!(!h.state().can_redo());
}

#[test]
fn snapping_marquee_and_groups() {
    let mut h = with(vec![rect(100.0, 100.0), rect(400.0, 300.0)]);
    let ids: Vec<Id> = h.state().slide().elements.iter().map(|e| e.id).collect();
    // Dropped 3 points off the other's left edge, it snaps onto it.
    drag_with(&mut h, (150.0, 140.0), (453.0, 140.0), Modifiers::NONE);
    assert!(near(h.state().el(ids[0]).unwrap().x, 400.0));
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().sel.is_empty());
    drag(&mut h, (350.0, 60.0), (560.0, 450.0));
    assert_eq!(h.state().sel.len(), 2);
    key(&mut h, Modifiers::COMMAND, Key::G);
    key(&mut h, Modifiers::NONE, Key::Escape);
    click(&mut h, 450.0, 330.0);
    assert_eq!(h.state().sel.len(), 2, "clicking one member selects the group");
    key(&mut h, Modifiers::NONE, Key::Delete);
    assert!(h.state().slide().elements.is_empty());
    key(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(h.state().slide().elements.len(), 2);
}

#[test]
fn typing_and_formatting() {
    let mut h = with(vec![]);
    h.state_mut().tool = Tool::Text;
    click(&mut h, 200.0, 200.0);
    assert!(h.state().edit.is_some());
    typ(&mut h, "Hello world");
    let text = |h: &H| h.state().slide().elements[0].plain();
    assert_eq!(text(&h), "Hello world");
    let ctrl = Modifiers::COMMAND;
    let one_line = h.state().slide().elements[0].h;
    // Macs move by words with Option.
    let word = if cfg!(target_os = "macos") { Modifiers::ALT } else { ctrl };
    key(&mut h, word | Modifiers::SHIFT, Key::ArrowLeft);
    key(&mut h, ctrl, Key::B);
    let runs = h.state().slide().elements[0].text(None).unwrap().paras[0].runs.clone();
    assert_eq!(runs.iter().map(|r| (r.text.as_str(), r.style.bold)).collect::<Vec<_>>(), [("Hello ", false), ("world", true)]);
    typ(&mut h, "all");
    assert_eq!(text(&h), "Hello all");
    key(&mut h, Modifiers::NONE, Key::Enter);
    typ(&mut h, "x");
    assert_eq!(text(&h), "Hello all\nx");
    assert!(h.state().slide().elements[0].h > one_line * 1.4, "the box grows with its text");
    key(&mut h, Modifiers::NONE, Key::Backspace);
    key(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(text(&h), "Hello all");
    // Copy and paste inside the text.
    key(&mut h, ctrl, Key::A);
    h.event(Event::Copy);
    h.step();
    key(&mut h, Modifiers::NONE, Key::End);
    h.event(Event::Paste("Hello all".into()));
    h.run_steps(2);
    assert_eq!(text(&h), "Hello allHello all");
    shot(&mut h, "ui-typing");
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().edit.is_none());
}

#[test]
fn footnotes() {
    let mut h = with(vec![]);
    h.state_mut().tool = Tool::Text;
    click(&mut h, 200.0, 200.0);
    let keys = Modifiers::COMMAND | Modifiers::ALT;
    typ(&mut h, "Water boils at 100");
    key(&mut h, keys, Key::F);
    // The note can be written right away.
    typ(&mut h, "At sea level");
    let get = |h: &H, i: usize| h.state().slide().elements[i].clone();
    assert_eq!((get(&h, 0).plain(), get(&h, 1).plain()), ("Water boils at 1001".into(), "1 At sea level".into()));
    let last = get(&h, 0).text(None).unwrap().paras[0].runs.last().unwrap().clone();
    assert_eq!((last.text.as_str(), last.style.script), ("1", 1));
    // Notes have no notes.
    key(&mut h, keys, Key::F);
    assert_eq!(get(&h, 1).plain(), "1 At sea level");
    let (foot, tall) = (get(&h, 1).y + get(&h, 1).h, get(&h, 1).h);
    key(&mut h, Modifiers::NONE, Key::Escape);
    // A selected box gets it at its end, and the list grows upwards.
    h.state_mut().sel = vec![get(&h, 0).id];
    h.step();
    key(&mut h, keys, Key::F);
    typ(&mut h, "Second");
    assert_eq!((get(&h, 0).plain(), get(&h, 1).plain()), ("Water boils at 10012".into(), "1 At sea level\n2 Second".into()));
    let e = get(&h, 1);
    assert!(near(e.y + e.h, foot) && e.h > tall * 1.4 && e.y + e.h < 540.0, "{} {} {}", e.y, e.h, foot);
    shot(&mut h, "ui-footnotes");
}

#[test]
fn copy_paste_shapes_and_slides() {
    let mut h = with(vec![rect(100.0, 100.0)]);
    click(&mut h, 150.0, 140.0);
    h.event(Event::Copy);
    h.run_steps(2);
    let clip = "HexaSlides";
    // What the system would hand back is whatever was copied last.
    let copied = h.output().platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None });
    h.event(Event::Paste(copied.unwrap_or(clip.into())));
    h.run_steps(2);
    let n = h.state().slide().elements.len();
    assert_eq!(n, 2);
    let e = &h.state().slide().elements;
    assert!(e[0].id != e[1].id && e[0].x != e[1].x);
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::DuplicateSlide, &ctx);
    h.run_steps(2);
    assert_eq!((h.state().doc.slides.len(), h.state().cur), (2, 1));
    let d = &h.state().doc;
    assert_ne!(d.slides[0].id, d.slides[1].id);
}

#[test]
fn drawing_shapes_lines_and_pen() {
    let mut h = with(vec![]);
    h.state_mut().tool = Tool::Shape(Geom::Ellipse);
    drag(&mut h, (100.0, 100.0), (300.0, 200.0));
    h.state_mut().tool = Tool::Shape(Geom::Line);
    drag(&mut h, (500.0, 300.0), (400.0, 200.0));
    h.state_mut().tool = Tool::Pen;
    drag(&mut h, (600.0, 100.0), (700.0, 180.0));
    assert_eq!(h.state().tool, Tool::Pen);
    let e = h.state().slide().elements.clone();
    assert_eq!(e.len(), 3);
    assert!(near(e[0].w, 200.0) && near(e[0].h, 100.0));
    assert!(e[1].is_line() && e[1].flip_h && e[1].flip_v && near(e[1].x, 400.0));
    assert!(matches!(e[2].as_shape().unwrap().geom, Geom::Custom(_)));
}

#[test]
fn tables() {
    let mut h = with(vec![]);
    h.state_mut().insert_table(2, 2);
    h.run_steps(20);
    let e = h.state().slide().elements[0].clone();
    click(&mut h, e.x + 20.0, e.y + 10.0);
    assert_eq!(h.state().edit.as_ref().unwrap().cell, Some((0, 0)));
    for t in ["a", "b", "c", "d"] {
        typ(&mut h, t);
        key(&mut h, Modifiers::NONE, Key::Tab);
    }
    typ(&mut h, "e");
    shot(&mut h, "ui-table");
    let Kind::Table(t) = &h.state().slide().elements[0].kind else { panic!() };
    assert_eq!((t.rows.len(), t.cells[2][0].text.paras[0].runs[0].text.as_str()), (3, "e"));
    assert!(h.state().slide().elements[0].h > e.h);
}

#[test]
fn find_and_replace() {
    let mut h = app();
    h.state_mut().doc = common::deck();
    h.run_steps(3);
    h.state_mut().find.needle = "zzzz".into();
    assert_eq!(h.state_mut().replace(true), 0);
    h.state_mut().slide_mut().elements.push(Element::text_box("one two one", TextStyle::default(), 0.0, 0.0, 200.0, 30.0));
    h.state_mut().find.needle = "one two".into();
    h.state_mut().find.with = "three".into();
    assert_eq!(h.state_mut().replace(true), 1);
    assert_eq!(h.state().slide().elements.last().unwrap().plain(), "three one");
}

/// Plays the sample from start to end, and back.
#[test]
fn slide_show() {
    let mut h = app();
    h.state_mut().doc = common::deck();
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::F5);
    assert!(h.state().show.is_some());
    let mut visited = vec![h.state().show.as_ref().unwrap().cur];
    let mut clicks = 0;
    while !h.state().show.as_ref().unwrap().ended {
        key(&mut h, Modifiers::NONE, Key::Space);
        h.run_steps(4);
        shot(&mut h, &format!("show-{clicks:02}"));
        // Let running animations and transitions end.
        h.run_steps(90);
        let c = h.state().show.as_ref().unwrap().cur;
        if visited.last() != Some(&c) {
            visited.push(c);
        }
        clicks += 1;
        assert!(clicks < 60, "the show never ends");
    }
    let d = &h.state().doc;
    let expect: Vec<usize> = (0..d.slides.len()).filter(|i| !d.slides[*i].hidden).collect();
    assert_eq!(visited, expect);
    key(&mut h, Modifiers::NONE, Key::ArrowLeft);
    assert!(!h.state().show.as_ref().unwrap().ended);
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().show.is_none());
}

#[test]
fn spotlight_darkens_the_rest() {
    let mut h = app();
    h.state_mut().doc = common::deck();
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::F5);
    h.run_steps(90);
    let light = |h: &mut H| {
        let i = h.render().unwrap();
        let at = |x: f32, y: f32| { let p = i.get_pixel((i.width() as f32 * x) as u32, (i.height() as f32 * y) as u32); p[0] as i32 + p[1] as i32 + p[2] as i32 };
        (at(0.5, 0.5), at(0.03, 0.3))
    };
    h.hover_at(h.ctx.content_rect().center());
    h.run_steps(2);
    let before = light(&mut h);
    key(&mut h, Modifiers::NONE, Key::S);
    shot(&mut h, "show-spotlight");
    let after = light(&mut h);
    assert!((after.0 - before.0).abs() < 20 && after.1 * 2 < before.1, "{before:?} {after:?}");
    key(&mut h, Modifiers::NONE, Key::S);
    assert!((light(&mut h).1 - before.1).abs() < 20);
}

#[test]
fn repeating_show() {
    let mut h = app();
    h.state_mut().doc = common::deck();
    h.state_mut().doc.repeat = true;
    for s in &mut h.state_mut().doc.slides {
        let s = std::sync::Arc::make_mut(s);
        s.anims.clear();
        s.transition.auto = Some(0.1);
    }
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::F5);
    let first = h.state().show.as_ref().unwrap().cur;
    let (mut left, mut back) = (false, false);
    for _ in 0..3000 {
        h.step();
        let s = h.state().show.as_ref().unwrap();
        assert!(!s.ended);
        left |= s.cur != first;
        back = left && s.cur == first;
        if back {
            break;
        }
    }
    assert!(back, "the show does not start again");
    key(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().show.is_none());
}

#[test]
fn presenter_view() {
    let mut h = app();
    h.state_mut().doc = common::deck();
    h.run_steps(3);
    let ctx = h.ctx.clone();
    h.state_mut().run(Cmd::Rehearse, &ctx);
    h.run_steps(60);
    shot(&mut h, "ui-presenter");
    h.get_by_label("End show").click();
    h.run_steps(3);
    assert!(h.state().show.is_none());
}

/// Opens every panel and menu for each slide of the sample; pictures are for looking at.
#[test]
fn every_panel() {
    use hexaslides::app::Tab;
    let mut h = app();
    shot(&mut h, "ui-start");
    h.state_mut().doc = common::deck();
    for i in 0..h.state().doc.slides.len() {
        h.state_mut().go(i);
        let ids: Vec<Id> = h.state().slide().elements.iter().map(|e| e.id).collect();
        for tab in [Tab::Slide, Tab::Motion, Tab::Format] {
            h.state_mut().tab = tab;
            h.run_steps(2);
            shot(&mut h, &format!("ui-{i}-{}", match tab { Tab::Slide => "slide", Tab::Motion => "motion", Tab::Format => "format" }));
        }
        for (n, id) in ids.iter().enumerate() {
            h.state_mut().sel = vec![*id];
            h.run_steps(2);
            shot(&mut h, &format!("ui-{i}-sel{n}"));
        }
    }
    let dirty = h.state().is_dirty();
    h.state_mut().sorter = true;
    h.run_steps(2);
    shot(&mut h, "ui-sorter");
    h.state_mut().sorter = false;
    h.state_mut().settings.dark = true;
    h.ctx.set_theme(egui::Theme::Dark);
    h.state_mut().find.open = true;
    h.run_steps(2);
    shot(&mut h, "ui-dark");
    h.get_by_label("Shapes").click();
    h.run_steps(3);
    shot(&mut h, "ui-shapes");
    assert!(dirty);
}

/// Merely looking at things must not change the document.
#[test]
fn looking_changes_nothing() {
    use hexaslides::app::Tab;
    let mut h = app();
    h.state_mut().doc = common::deck();
    h.run_steps(20);
    let before = h.state().doc.clone();
    for i in 0..before.slides.len() {
        h.state_mut().go(i);
        for id in before.slides[i].elements.iter().map(|e| e.id) {
            for tab in [Tab::Slide, Tab::Motion, Tab::Format] {
                h.state_mut().sel = vec![id];
                h.state_mut().tab = tab;
                h.run_steps(2);
                assert!(h.state().doc == before, "slide {i}, {:?}, {tab:?}", h.state().el(id).unwrap().describe());
            }
        }
    }
}

/// Plays every effect and transition, taking pictures halfway.
#[test]
fn all_motion_plays() {
    let mut h = app();
    h.set_size(vec2(640.0, 400.0));
    h.state_mut().doc = common::moving();
    h.run_steps(3);
    key(&mut h, Modifiers::NONE, Key::F5);
    let n = h.state().doc.slides.len();
    let mut last = (0, 0);
    for i in 0..200 {
        key(&mut h, Modifiers::NONE, Key::Space);
        h.run_steps(8);
        let s = h.state().show.as_ref().unwrap();
        if s.ended {
            break;
        }
        // Every other click only ends what is still running.
        if (s.cur, s.step) != last {
            last = (s.cur, s.step);
            shot(&mut h, &format!("motion-{i:03}"));
        }
    }
    assert_eq!(last.0, n - 1);
    assert!(h.state().show.as_ref().unwrap().ended);
}

#[test]
fn animating_in_the_editor() {
    let mut h = with(vec![rect(200.0, 200.0), Element::text_box("", TextStyle::default(), 500.0, 100.0, 300.0, 100.0)]);
    let ids: Vec<Id> = h.state().slide().elements.iter().map(|e| e.id).collect();
    common::set_text(&mut h.state_mut().slide_mut().elements[1], "One\nTwo\n\nThree");
    h.state_mut().tab = Tab::Motion;
    h.state_mut().sel = vec![ids[0]];
    let ctx = h.ctx.clone();
    h.state_mut().add_anim(Effect::Move, false);
    h.state_mut().preview_last(&ctx);
    h.run_steps(5);
    assert!(h.state().is_previewing());
    shot(&mut h, "preview");
    h.run_steps(90);
    assert!(!h.state().is_previewing(), "a preview ends by itself");
    // The path starts in the middle of the shape and goes 200 to the right.
    drag(&mut h, (450.0, 240.0), (450.0, 400.0));
    let by = h.state().slide().anims[0].by;
    assert!(near(by.0, 200.0) && near(by.1, 160.0), "{by:?}");
    assert!(near(h.state().el(ids[0]).unwrap().x, 200.0));
    shot(&mut h, "path");
    key(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(h.state().slide().anims[0].by, (200.0, 0.0));
    // Selecting another object keeps the panel.
    h.state_mut().sel = vec![ids[1]];
    h.state_mut().add_anim(Effect::Fade, false);
    h.run_steps(2);
    h.get_by_label("Animate line by line").click();
    h.run_steps(3);
    let paras: Vec<_> = h.state().slide().anims[1..].iter().map(|a| (a.para, a.trigger)).collect();
    assert_eq!(paras, [0, 1, 3].map(|p| (Some(p), Trigger::Click)));
    shot(&mut h, "lines");
    // A paragraph that is deleted takes its animation along.
    h.state_mut().slide_mut().elements[1].text_mut(None).unwrap().paras.truncate(2);
    h.run_steps(2);
    assert_eq!(h.state().slide().anims.len(), 3);
    h.get_by_label("Preview here").click();
    h.run_steps(5);
    assert!(h.state().is_previewing());
    // A click on the slide goes on with the work.
    drag(&mut h, (900.0, 500.0), (901.0, 500.0));
    assert!(!h.state().is_previewing());
}

/// The interface moves, ends up in the right place, and then rests.
#[test]
fn interface_moves() {
    let mut h = with(vec![]);
    let ctx = h.ctx.clone();
    h.state_mut().animate(&ctx, true);
    let width = |h: &H| at(h, 100.0, 0.0).x - at(h, 0.0, 0.0).x;
    let before = width(&h);
    h.state_mut().run(Cmd::ZoomIn, &ctx);
    h.run_steps(2);
    let half = width(&h);
    h.run_steps(15);
    let after = width(&h);
    assert!(before < half && half < after, "{before} {half} {after}");
    assert!((after / before - 1.2).abs() < 0.01);
    h.state_mut().run(Cmd::ZoomFit, &ctx);
    h.run_steps(15);
    assert!((width(&h) - before).abs() < 0.01);

    // Slides that make room, a panel, the sorter and a dialog.
    for _ in 0..3 {
        h.state_mut().run(Cmd::NewSlide, &ctx);
        h.run_steps(15);
    }
    h.state_mut().go(0);
    h.state_mut().run(Cmd::NewSlide, &ctx);
    h.run_steps(3);
    shot(&mut h, "move-slides");
    h.run_steps(15);
    let (from, to) = (h.get_by_label("Slide 1").rect().center(), h.get_by_label("Slide 4").rect().center());
    h.drag_at(from);
    h.run_steps(2);
    h.hover_at(to);
    h.run_steps(2);
    shot(&mut h, "move-drag");
    let first = h.state().doc.slides[0].id;
    h.drop_at(to + vec2(0.0, 10.0));
    h.run_steps(3);
    shot(&mut h, "move-drop");
    h.run_steps(15);
    assert_eq!(h.state().doc.slides[3].id, first);
    h.state_mut().settings.notes = false;
    h.state_mut().find.open = true;
    h.run_steps(3);
    shot(&mut h, "move-panels");
    h.run_steps(15);
    shot(&mut h, "move-panels-end");
    h.state_mut().find.open = false;
    h.state_mut().run(Cmd::About, &ctx);
    h.run_steps(3);
    shot(&mut h, "move-dialog");
    h.run_steps(15);
    h.state_mut().dialog = None;
    h.state_mut().tab = Tab::Motion;
    h.run_steps(3);
    shot(&mut h, "move-tab");
    // Panics if it keeps asking for new frames.
    h.run_steps(20);
    h.run();
}
