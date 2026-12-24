//! A temp root that is a link is left alone by the sweep and by its count.

use std::time::{Duration, SystemTime};

use super::{stale_summary_in, sweep};
use crate::materialize::expiry::AgeRule;

#[cfg(unix)]
#[test]
fn a_linked_root_is_neither_counted_nor_swept() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    let entry = real.join("entry");
    std::fs::write(&entry, "x").unwrap();
    let link = dir.path().join("tmp");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    // A clock one hour ahead makes the entry old without a wait.
    let now = SystemTime::now() + Duration::from_secs(3600);
    let rule = AgeRule::new(Duration::from_secs(1));

    let summary = stale_summary_in(&link, rule, &[], now).unwrap();
    assert_eq!(summary.count, 0);
    let report = sweep(&link, rule, &[], false, now).unwrap();
    assert!(report.failed.contains_key(&link), "{:?}", report.failed);
    assert!(entry.exists());
}
