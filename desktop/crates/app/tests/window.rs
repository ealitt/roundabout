//! Drives the real window, without a screen: add a made-up set of photos' folder, look at the
//! screens, build, and edit. Pictures of each screen go to ROUNDABOUT_SHOTS when it is set.
//! Set ROUNDABOUT_TEST_PHOTOS to a folder of photos (and ROUNDABOUT_TEST_VIDEO to a clip) to
//! run it; without them only the empty screens are checked.
use egui_kittest::{kittest::Queryable, Harness};
use roundabout::ui::{App, Screen};
use std::time::{Duration, Instant};

fn shot(h: &mut Harness<'_, App>, name: &str) {
    let Some(dir) = std::env::var_os("ROUNDABOUT_SHOTS") else { return };
    std::fs::create_dir_all(&dir).unwrap();
    h.render().unwrap().save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
}
fn until(h: &mut Harness<'_, App>, most: u64, what: &str, ok: impl Fn(&App) -> bool) {
    let t = Instant::now();
    while !ok(h.state()) {
        assert!(t.elapsed() < Duration::from_secs(most), "waited too long: {what}");
        std::thread::sleep(Duration::from_millis(30));
        h.step();
    }
    h.run_steps(4);
}
fn window(files: Vec<std::path::PathBuf>) -> Harness<'static, App> {
    Harness::builder().with_size([1180.0, 780.0]).with_max_steps(8).wgpu().build_eframe(|cc| App::new(cc, files))
}

#[test]
fn the_way_from_photos_to_a_model() {
    let data = std::env::temp_dir().join(format!("roundabout-window-{}", std::process::id()));
    unsafe { std::env::set_var("ROUNDABOUT_DATA", &data) };
    let mut h = window(vec![]);
    h.run_steps(3);
    h.get_by_label("Choose photos");
    shot(&mut h, "1-add");
    h.get_by_label("About").click();
    h.run_steps(3);
    shot(&mut h, "1-about");
    h.get_by_label("Close").click();
    h.run_steps(3);

    let Some(photos) = std::env::var_os("ROUNDABOUT_TEST_PHOTOS") else { return };
    h.state_mut().add(vec![photos.into()]);
    until(&mut h, 120, "photos shown", |a| a.items.iter().all(|i| i.picture.is_some()) && a.items.iter().any(|i| i.blurry));
    shot(&mut h, "2-setup-basic");
    h.get_by_label("Words").click();
    h.run_steps(3);
    assert!(h.state().missing().is_some());
    h.get_by_label("Set up SAM 3…").click();
    h.run_steps(3);
    shot(&mut h, "2-sam3");
    // The download stays shut until the license is accepted.
    h.get_by_label_contains("Download").click();
    h.run_steps(3);
    assert!(!data.join("models").exists());
    h.get_by_label("Not now").click();
    h.run_steps(3);
    h.get_by_label("Click").click();
    until(&mut h, 60, "a picture to click on", |a| a.clicking.shown.is_some());
    h.state_mut().clicking.on.push([0.5, 0.55]);
    h.state_mut().outline();
    until(&mut h, 120, "an outline", |a| !a.clicking.working);
    shot(&mut h, "3-click");
    h.get_by_label("Off").click();
    h.run_steps(2);
    h.get_by_label("Advanced").click();
    h.run_steps(3);
    shot(&mut h, "4-setup-advanced");
    h.get_by_label("Basic").click();
    h.run_steps(2);

    h.get_by_label("Create model").click();
    h.run_steps(2);
    assert_eq!(h.state().screen, Screen::Building);
    // Long waits: a borrowed computer can be slow. And a quick one may be done between two looks.
    until(&mut h, 240, "points", |a| a.screen != Screen::Building || a.run.as_ref().is_some_and(|r| r.step == "depth" && r.inside > 0.2));
    shot(&mut h, "5-building");
    until(&mut h, 300, "a model", |a| a.screen != Screen::Building);
    assert_eq!(h.state().screen, Screen::Model, "{:?}", h.state().trouble);
    shot(&mut h, "6-model-basic");
    {
        let a = h.state_mut();
        let o = a.open.as_mut().unwrap();
        assert!(o.entry.facts.closed && o.scan.set_length(2, 120.0));
        a.edited();
    }
    h.get_by_label("Advanced").click();
    h.run_steps(2);
    h.get_by_label("Show shape only").click();
    h.run_steps(4);
    assert!((h.state().open.as_ref().unwrap().size[2] - 120.0).abs() < 0.1);
    shot(&mut h, "7-model-advanced");
    h.get_by_label("Roundabout").click();
    until(&mut h, 10, "the picture of the scan", |a| a.screen == Screen::Add && !a.covers.is_empty());
    shot(&mut h, "8-scans");
    h.get_by_label("Storage").click();
    h.run_steps(3);
    h.get_by_label("Delete every scan").click();
    h.run_steps(3);
    shot(&mut h, "9-delete");
    h.get_by_label("Delete for good").click();
    h.run_steps(3);
    assert!(h.state().library.is_empty() && roundabout_engine::library::list().is_empty());

    if let Some(v) = std::env::var_os("ROUNDABOUT_TEST_VIDEO") {
        h.state_mut().add(vec![v.into()]);
        until(&mut h, 120, "the video", |a| a.items.iter().any(|i| i.samples.is_some() && i.picture.is_some()));
        shot(&mut h, "10-video");
    }
    let _ = std::fs::remove_dir_all(data);
}
