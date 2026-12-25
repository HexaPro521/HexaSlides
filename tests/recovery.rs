//! Its own program, because it redirects the folders for application data.
use eframe::egui;
use egui_kittest::{Harness, kittest::Queryable};
use hexaslides::app::{App, Dialog};
use hexaslides::model::*;

fn start() -> Harness<'static, App> {
    let mut h = Harness::builder().with_step_dt(0.5).build_eframe(|cc| App::new(&cc.egui_ctx, true, None).unwrap());
    h.run_steps(2);
    h
}

#[test]
fn work_survives_a_crash() {
    let dir = std::env::temp_dir().join(format!("hexaslides-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // Safe: the only test of this program, and nothing else runs yet.
    unsafe {
        std::env::set_var("LOCALAPPDATA", &dir);
        std::env::set_var("APPDATA", &dir);
        std::env::set_var("HOME", &dir);
        std::env::set_var("XDG_CONFIG_HOME", &dir);
        std::env::set_var("XDG_STATE_HOME", &dir);
    }
    let data = dir.join(if cfg!(windows) {
        "HexaSlides"
    } else if cfg!(target_os = "macos") {
        "Library/Application Support/HexaSlides"
    } else {
        "hexaslides"
    });
    let mut a = start();
    assert!(a.state().dialog.is_none());
    a.state_mut().add(Element::text_box("precious", TextStyle::default(), 10.0, 10.0, 200.0, 30.0));
    a.run_steps(70);
    let files = || std::fs::read_dir(&data).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>();
    let copy = files().into_iter().find(|p| p.extension().is_some_and(|e| e == "hexaslides")).expect("autosaved");

    // While the first is running, a second one must not claim its work.
    let b = start();
    assert!(b.state().dialog.is_none());
    drop(b);
    assert!(copy.exists());

    // What a crash leaves behind: the copy, without anyone holding its lock.
    let bytes = std::fs::read(&copy).unwrap();
    drop(a);
    assert!(!copy.exists(), "a clean exit leaves nothing");
    std::fs::write(&copy, &bytes).unwrap();
    std::fs::write(copy.with_extension("lock"), "").unwrap();

    // Offered, and offered again if the program dies before the user has answered.
    for _ in 0..2 {
        assert!(matches!(&start().state().dialog, Some(Dialog::Recover(f)) if f.len() == 1));
    }
    let mut c = start();
    c.get_by_label("Recover").click();
    c.run_steps(3);
    assert!(c.state().dialog.is_none() && c.state().is_dirty());
    assert_eq!(c.state().slide().elements.last().unwrap().plain(), "precious");
    assert!(!copy.exists());
    // Closing now has to ask, as the work is saved nowhere else.
    c.input_mut().viewports.get_mut(&egui::ViewportId::ROOT).unwrap().events.push(egui::ViewportEvent::Close);
    c.run_steps(2);
    assert!(matches!(c.state().dialog, Some(Dialog::Unsaved(_))));
    drop(c);
    std::fs::remove_dir_all(&dir).unwrap();
}
