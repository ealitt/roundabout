//! Drives the real window, without a screen: add a made-up set of photos' folder, look at the
//! screens, build, and edit. Pictures of each screen go to ROUNDABOUT_SHOTS when it is set.
//! Set ROUNDABOUT_TEST_PHOTOS to a folder of photos (and ROUNDABOUT_TEST_VIDEO to a clip) to
//! run it; without them only the empty screens are checked.
use egui_kittest::{kittest::Queryable, Harness};
use eframe::egui;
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
/// A file of splats that lie on a ball of radius 1.
fn ball_of_splats(to: &std::path::Path) {
    let n = 8000;
    let names = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];
    let mut o = format!("ply\nformat binary_little_endian 1.0\nelement vertex {n}\n{}end_header\n", names.map(|n| format!("property float {n}\n")).concat()).into_bytes();
    for i in 0..n {
        let z = 1.0 - (2 * i + 1) as f32 / n as f32;
        let (r, t) = ((1.0 - z * z).sqrt(), i as f32 * 2.399_963);
        let (x, y) = (r * t.cos(), r * t.sin());
        [x, y, z, 1.0, -1.0, -1.0, 4.0, -3.8, -3.8, -6.0, 1.0 + z, -y, x, 0.0].iter().for_each(|v| o.extend(v.to_le_bytes()));
    }
    std::fs::write(to, o).unwrap();
}
fn window(files: Vec<std::path::PathBuf>) -> Harness<'static, App> {
    Harness::builder().with_size([1180.0, 780.0]).with_max_steps(8).wgpu().build_eframe(|cc| App::new(cc, files))
}

/// The tests here take turns: on a slow card, one that builds keeps the other from drawing in time.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn the_way_from_photos_to_a_model() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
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
    h.get_by_label("Settings").hover();
    h.run_steps(8);
    shot(&mut h, "1-hover");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Settings").click();
    h.run_steps(3);
    shot(&mut h, "1-settings");
    h.get_by_label("On the left").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Show the log").click();
    h.run_steps(2);
    h.get_by_label("Dark").click();
    h.run_steps(2);
    h.get_by_label("Done").click();
    h.run_steps(3);
    let kept: serde_json::Value = serde_json::from_slice(&std::fs::read(data.join("settings.json")).unwrap()).unwrap();
    assert_eq!((kept["side"].as_str(), kept["log"].as_bool(), kept["theme"].as_str()), (Some("left"), Some(true), Some("dark")));
    until(&mut h, 20, "pictures of the examples", |a| a.covers.len() == 6);
    shot(&mut h, "1-dark-log");
    h.get_by_label("Load the example Stone hound").click();
    h.run_steps(2);
    assert_eq!((h.state().screen, h.state().items.len()), (Screen::Setup, 65));
    until(&mut h, 120, "the example's photos", |a| a.items.iter().all(|i| i.picture.is_some()));
    h.get_by_label("Look at 002.jpg").click();
    until(&mut h, 30, "a large photo", |a| a.looking.as_ref().is_some_and(|l| l.pictures.len() == 3 && l.pictures.values().all(|p| p.is_some())));
    shot(&mut h, "2-photo-large");
    for (key, at) in [(egui::Key::ArrowRight, 2), (egui::Key::ArrowLeft, 1), (egui::Key::ArrowLeft, 0), (egui::Key::ArrowLeft, 0), (egui::Key::End, 64)] {
        h.key_press(key);
        h.run_steps(2);
        assert_eq!(h.state().looking.as_ref().unwrap().at, at);
    }
    h.key_press(egui::Key::Space);
    h.run_steps(2);
    assert!(!h.state().items[64].use_it);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().looking.is_none());
    let was = h.state().items[0].use_it;
    h.get_by_label("Use 001.jpg").click();
    h.run_steps(2);
    assert!(h.state().items[0].use_it != was && h.state().looking.is_none());
    shot(&mut h, "2-left-dark");
    h.get_by_label("Roundabout").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Hide the log").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Use light colors").click();
    h.run_steps(2);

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
    for on in [true, false] {
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Place all photos at once (FlashSfM)").scroll_to_me();
        h.run_steps(4);
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Place all photos at once (FlashSfM)").click();
        h.run_steps(3);
        assert_eq!(h.state().settings.own.get("flash"), on.then_some(&serde_json::Value::Bool(true)));
        if on {
            shot(&mut h, "4-setup-flash");
        }
    }
    h.get_by_label("Basic").click();
    h.run_steps(2);

    h.state_mut().prefs.log = true;
    h.run_steps(3);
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
    h.get_by_label("Show color").click();
    h.run_steps(2);

    // Its points, as they were measured and in one color.
    h.get_by_label("Point cloud…").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Point cloud…").click();
    h.run_steps(3);
    h.get_by_label("As measured").click();
    h.get_by_label("One for all").click();
    h.run_steps(3);
    shot(&mut h, "7c-points");
    let to = data.join("scan points.xyz");
    h.state_mut().save_points(to.clone());
    until(&mut h, 60, "a cloud of points", |a| a.points.job.is_none());
    assert!(matches!(&h.state().points.told, Some(Ok(t)) if t.contains("scan points.xyz")), "{:?}", h.state().points.told);
    let text = std::fs::read_to_string(to).unwrap();
    assert!(text.lines().count() > 10_000 && text.lines().all(|l| l.ends_with(" 224 122 64")));
    h.get_by_label("Close point cloud").click();
    h.run_steps(3);
    h.get_by_label("Basic").scroll_to_me();
    h.run_steps(4);

    // Cleaned up, looked at, and taken back.
    let built = h.state().open.as_ref().unwrap().scan.solid.tri.len();
    h.get_by_label("Basic").click();
    h.run_steps(2);
    h.get_by_label("Even squares").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Even squares").click();
    h.run_steps(2);
    until(&mut h, 300, "a clean model", |a| a.open.as_ref().unwrap().cleaning.is_none());
    assert!(h.state().trouble.is_none(), "{:?}", h.state().trouble);
    {
        let o = h.state().open.as_ref().unwrap();
        let d = o.entry.cleaned.as_ref().expect("cleaned");
        assert!(d.quads && o.scan.shape().0.tri.len() == d.after && o.scan.solid.tri.len() == built);
        assert!((o.size[2] - 120.0).abs() < 1.0, "the size stays: {:?}", o.size);
    }
    h.get_by_label("Show the faces").click();
    h.run_steps(4);
    shot(&mut h, "7b-model-clean");
    h.get_by_label("Undo the clean-up").scroll_to_me();
    h.run_steps(4);
    h.get_by_label("Undo the clean-up").click();
    h.run_steps(2);
    until(&mut h, 60, "the model as built", |a| a.open.as_ref().unwrap().cleaning.is_none());
    assert!(h.state().open.as_ref().unwrap().scan.cleaned.is_none());
    h.get_by_label("Roundabout").click();
    until(&mut h, 10, "the picture of the scan", |a| a.screen == Screen::Add && !a.covers.is_empty());
    shot(&mut h, "8-scans");
    // Splats need no scan. The box is behind Settings.
    let splats = data.join("ball.ply");
    ball_of_splats(&splats);
    h.get_by_label("Settings").click();
    h.run_steps(3);
    h.get_by_label("Point clouds…").click();
    h.run_steps(3);
    assert_eq!(h.state().points.source, roundabout::ui::points::Source::Splats);
    h.state_mut().points.file = Some(splats);
    h.state_mut().points.how.count = 50_000;
    h.run_steps(3);
    shot(&mut h, "8b-splats");
    h.state_mut().save_points(data.join("ball points.glb"));
    until(&mut h, 120, "points from splats", |a| a.points.job.is_none());
    assert!(matches!(&h.state().points.told, Some(Ok(t)) if t.contains("ball points.glb")), "{:?}", h.state().points.told);
    h.get_by_label("Close point cloud").click();
    h.run_steps(3);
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

/// An Extra model once stayed hidden: it was larger than one piece of memory on the card.
#[test]
fn a_model_too_large_for_one_piece_of_memory_shows() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    use roundabout_engine::{library::Entry, model::{Edits, Facts, Scan}, paint::Wrapped, solid::Mesh};
    // A ball of 8.4 million triangles, with a corner of its own for every other one of them.
    let (w, h) = (2900u32, 1450u32);
    let at = |x: u32, y: u32| { let (a, b) = (x as f32 / w as f32 * std::f32::consts::TAU, y as f32 / h as f32 * std::f32::consts::PI); [b.sin() * a.cos(), b.sin() * a.sin(), 1.0 - b.cos()] };
    let pos: Vec<[f32; 3]> = (0..=h).flat_map(|y| (0..=w).map(move |x| at(x, y))).collect();
    let n = w + 1;
    let tri: Vec<[u32; 3]> = (0..h).flat_map(|y| (0..w).flat_map(move |x| { let a = y * n + x; [[a, a + 1, a + n], [a + 1, a + n + 1, a + n]] })).collect();
    let mut wrapped = Wrapped { pos: pos.clone(), uv: vec![[0.5; 2]; pos.len()], tri: tri.clone(), picture: std::sync::Arc::new(image::RgbImage::from_pixel(8, 8, image::Rgb([200, 30, 30]))) , bumps: None };
    for t in wrapped.tri.iter_mut().step_by(2) {
        wrapped.pos.push(wrapped.pos[t[0] as usize]);
        wrapped.uv.push([0.5; 2]);
        t[0] = wrapped.pos.len() as u32 - 1;
    }
    assert!(wrapped.pos.len() * 36 > 256 << 20);
    let scan = Scan { cleaned: None, solid: Mesh { col: vec![[200, 30, 30]; pos.len()], pos, tri }, wrapped: Some(wrapped), eyes: vec![], facts: Facts::default(), edits: Edits::default(), points: None };
    let entry = Entry { cleaned: None, id: "large".into(), name: "Large".into(), made: 0, inputs: vec![], settings: Default::default(), sorted: Default::default(), facts: Facts::default(), edits: Edits::default(), eyes: vec![] };
    let mut h = window(vec![]);
    // The other test may have left its own choices.
    h.state_mut().prefs = Default::default();
    h.run_steps(2);
    let ready = roundabout::ui::view3d::ready(&scan, h.state().room());
    h.state_mut().show(entry, scan, ready);
    // Without a graphics card, Windows needs longer to draw it than the test may wait.
    if cfg!(windows) {
        assert!(!h.state().view.as_ref().unwrap().missing);
        return;
    }
    h.run_steps(2);
    let img = h.render().unwrap();
    let c = img.get_pixel(410, 410);
    assert!(c[0] > 100 && c[1] < 80, "the ball is not there: {c:?}");
    assert!(!h.state().view.as_ref().unwrap().missing);
}
