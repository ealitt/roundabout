//! Too few photos for FlashSfM's way: the build goes on and says which way placed them.
//! Set ROUNDABOUT_TEST_PHOTOS to the folder of the hound.
use roundabout_engine::{job::Job, photos, pipeline};

#[test]
fn a_sparse_set_still_gets_built() {
    let Some(folder) = std::env::var_os("ROUNDABOUT_TEST_PHOTOS") else { return };
    let few: Vec<_> = photos::gather(&[folder.into()]).into_iter().step_by(5).map(pipeline::Input::new).collect();
    let mut settings = pipeline::Settings::default();
    settings.own.insert("flash".into(), true.into());
    let work = std::env::temp_dir().join(format!("roundabout-at-once-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    let built = pipeline::build(&few, &settings, None, &work, &Job::quiet()).map(|b| b.scan.facts);
    std::fs::remove_dir_all(&work).unwrap();
    let f = built.unwrap();
    let by = f.placed_by.unwrap();
    println!("{} of {} placed by {by}", f.placed, f.used);
    assert!(f.placed >= 3 && f.triangles > 0);
    // Either it placed enough of them by itself, or the usual way took over.
    assert!(by.starts_with("the usual way") || f.placed * 10 >= f.used * 6, "{by}: {} of {}", f.placed, f.used);
}
