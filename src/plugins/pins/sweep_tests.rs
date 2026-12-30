use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::sweep::{stamp, sweep_pins};

const USED: &str = "1111111111111111111111111111111111111111";
const UNUSED: &str = "2222222222222222222222222222222222222222";

fn set_age(path: &Path, days: u64) {
    let when = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    std::fs::File::open(path)
        .unwrap()
        .set_modified(when)
        .unwrap();
}

/// A record of `name` for `commit`, its clone, and an assembled folder, all `days` old.
fn pin(cache: &Path, name: &str, commit: &str, days: u64) -> [PathBuf; 3] {
    let market = cache.join("plugin-pins/m");
    let clone = market.join(commit);
    let record = market.join(format!("{name}@5.json"));
    let folder = cache.join("marketplaces-assembled").join(name);
    std::fs::create_dir_all(&clone).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    let text = format!(
        r#"{{"format":1,"commit":"{commit}","tag":null,"version":null,"plugin_dir":"",
        "looked_up_at":0}}"#
    );
    std::fs::write(&record, text).unwrap();
    let paths = [record, clone, folder];
    paths.iter().for_each(|p| set_age(p, days));
    paths
}

const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[test]
fn an_unused_pin_goes_with_its_clone_and_a_used_one_stays() {
    let cache = tempfile::tempdir().unwrap();
    let used = pin(cache.path(), "a", USED, 20);
    let unused = pin(cache.path(), "b", UNUSED, 31);

    let dry = sweep_pins(cache.path(), WEEK, true);
    assert!(
        unused.iter().all(|p| p.exists()),
        "a dry run removes nothing"
    );
    assert!(dry.failed.is_empty(), "{:?}", dry.failed);

    sweep_pins(cache.path(), WEEK, false);
    assert!(used.iter().all(|p| p.exists()));
    assert!(unused.iter().all(|p| !p.exists()), "{unused:?}");
}

#[test]
fn a_record_that_cannot_be_read_keeps_every_clone() {
    let cache = tempfile::tempdir().unwrap();
    let [record, clone, _] = pin(cache.path(), "a", USED, 1);
    std::fs::write(&record, "{").unwrap();
    set_age(&clone, 40);
    let report = sweep_pins(cache.path(), WEEK, false);
    assert!(clone.exists());
    assert_eq!(report.failed.len(), 1);
}

#[test]
fn a_render_stamps_an_old_path() {
    let cache = tempfile::tempdir().unwrap();
    let [record, ..] = pin(cache.path(), "a", USED, 40);
    stamp(&record);
    sweep_pins(cache.path(), WEEK, false);
    assert!(record.exists());
}

#[cfg(unix)]
#[test]
fn a_clone_that_a_kept_folder_links_to_stays() {
    let cache = tempfile::tempdir().unwrap();
    let [record, clone, folder] = pin(cache.path(), "a", USED, 40);
    let links = folder.join("m/.llmenv-pins");
    std::fs::create_dir_all(&links).unwrap();
    std::os::unix::fs::symlink(&clone, links.join("a")).unwrap();
    set_age(&folder, 1);

    sweep_pins(cache.path(), WEEK, false);

    assert!(!record.exists());
    assert!(
        clone.exists(),
        "an assembled folder still links into the clone"
    );
}

#[test]
fn a_stamped_folder_survives() {
    let cache = tempfile::tempdir().unwrap();
    let [_, _, folder] = pin(cache.path(), "a", USED, 40);
    stamp(&folder);
    sweep_pins(cache.path(), WEEK, false);
    assert!(folder.is_dir());
}
