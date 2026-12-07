//! Tests of how the walk judges one entry that another process removed (#3276).

use crate::materialize::cache::Heal;
use std::time::{Duration, SystemTime};

use super::walk::{Scan, judge_entry};
use crate::materialize::cache::AgeSource;
use crate::materialize::expiry::AgeRule;

fn rule() -> AgeRule {
    AgeRule {
        older_than: Duration::from_secs(86_400),
        source: AgeSource::MtimeOnly,
    }
}

#[test]
fn an_entry_removed_during_the_walk_is_neither_stale_nor_failed() {
    let root = tempfile::tempdir().unwrap();
    let gone = root.path().join("removed-after-listing");
    let mut scan = Scan::new(Heal::Fix);
    judge_entry(&gone, true, rule(), SystemTime::now(), &mut scan);
    assert!(scan.stale.is_empty(), "a vanished entry was marked stale");
    assert!(
        scan.failed.is_empty(),
        "a vanished entry was counted as unreadable"
    );
    assert_eq!(scan.kept, 0);
}

#[test]
fn a_file_entry_removed_during_the_walk_is_neither_stale_nor_failed() {
    let root = tempfile::tempdir().unwrap();
    let gone = root.path().join("file-removed-after-listing");
    let mut scan = Scan::new(Heal::Fix);
    judge_entry(&gone, false, rule(), SystemTime::now(), &mut scan);
    assert!(scan.stale.is_empty());
    assert!(scan.failed.is_empty());
}

/// #4227: a file with a stamp years ahead ages from its change time, so it is removed once that is
/// old enough. A stamp five days ahead is kept.
#[cfg(unix)]
#[test]
fn a_far_future_file_is_judged_by_its_change_time() {
    let root = tempfile::tempdir().unwrap();
    let far = root.path().join("far.txt");
    let near = root.path().join("near.txt");
    for (file, ahead) in [(&far, 90 * 86_400), (&near, 5 * 86_400)] {
        std::fs::write(file, b"x").unwrap();
        std::fs::File::open(file)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(ahead))
            .unwrap();
    }
    // The change time of both files is now. A clock eight days on makes the far file eight days
    // old by it, and the near file three days old by its mtime.
    let later = SystemTime::now() + Duration::from_secs(8 * 86_400);
    let by_change_time = AgeRule {
        older_than: Duration::from_secs(7 * 86_400),
        source: AgeSource::MtimeOrCtime,
    };
    let mut scan = Scan::new(Heal::Fix);
    judge_entry(&far, false, by_change_time, later, &mut scan);
    judge_entry(&near, false, by_change_time, later, &mut scan);

    let stale: Vec<_> = scan.stale.iter().map(|s| (s.path.clone(), s.age)).collect();
    assert_eq!(stale.len(), 1, "{stale:?}");
    assert_eq!(stale[0].0, far);
    let days = stale[0].1.as_secs() / 86_400;
    assert_eq!(days, 8, "the far file ages from its change time");
    assert_eq!(scan.kept, 1);
}

/// #4225: a split root that cannot be read is set to 0700 and listed, so the entries in it are
/// judged and no failure is recorded.
#[cfg(unix)]
#[test]
fn an_unreadable_split_root_is_healed_and_its_entries_are_judged() {
    use super::claude_root::scan_split_root;
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().unwrap();
    let split = root.path().join("claude-4225");
    std::fs::create_dir(&split).unwrap();
    let child = split.join("old.txt");
    std::fs::write(&child, b"x").unwrap();
    let old = SystemTime::now() - Duration::from_secs(3 * 86_400);
    std::fs::File::open(&child)
        .unwrap()
        .set_modified(old)
        .unwrap();
    std::fs::set_permissions(&split, std::fs::Permissions::from_mode(0o000)).unwrap();

    let mut scan = Scan::new(Heal::Fix);
    scan_split_root(&split, rule(), &[], SystemTime::now(), &mut scan);

    let mode = std::fs::metadata(&split).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "the root is healed: {mode:o}");
    assert!(scan.failed.is_empty(), "{:?}", scan.failed);
    assert_eq!(scan.stale.len(), 1, "the old entry is judged stale");
}
