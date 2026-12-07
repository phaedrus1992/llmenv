//! Tests of the heal in the mtime walk: a folder that llmenv owns and cannot read or search is
//! set to 0o700, so one such folder does not keep its tree (#4200).

use std::fs::File;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{AgeSource, Heal, newest_file_mtime_or_record};

fn set(path: &Path, secs: u64) -> SystemTime {
    let when = UNIX_EPOCH + Duration::from_secs(secs);
    File::open(path).unwrap().set_modified(when).unwrap();
    when
}

/// #4200: an unreadable folder inside the tree is healed to 0o700, so its tree is still
/// scanned and the whole cache is not kept because of one folder.
#[cfg(unix)]
#[test]
fn an_unreadable_folder_inside_the_tree_is_healed_and_scanned() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    let inner = locked.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    let file = inner.join("f");
    std::fs::write(&file, b"x").unwrap();
    let stamp = set(&file, 1_000_000);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();

    let mut recorded = Vec::new();
    let got =
        newest_file_mtime_or_record(dir.path(), AgeSource::MtimeOnly, Heal::Fix, |path, _| {
            recorded.push(path);
        });

    let mode = std::fs::metadata(&locked).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "the folder is healed: {mode:o}");
    assert_eq!(got, Some(stamp), "the healed tree is scanned");
    assert!(recorded.is_empty(), "{recorded:?}");
}

/// #4200: a folder with the read bit and no search bit lists, and then every stat in it is
/// refused. It is healed once and scanned, so it does not keep its tree either.
#[cfg(unix)]
#[test]
fn a_folder_that_lists_but_cannot_be_searched_is_healed_and_scanned() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let file = locked.join("f");
    std::fs::write(&file, b"x").unwrap();
    let stamp = set(&file, 1_000_000);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o600)).unwrap();

    let mut recorded = Vec::new();
    let got =
        newest_file_mtime_or_record(dir.path(), AgeSource::MtimeOnly, Heal::Fix, |path, _| {
            recorded.push(path);
        });

    let mode = std::fs::metadata(&locked).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700, "the folder is healed: {mode:o}");
    assert_eq!(got, Some(stamp), "the healed tree is scanned");
    assert!(recorded.is_empty(), "{recorded:?}");
}

/// #4200: a root that is a path the heal refuses is reported once and not retried. A link to
/// an unreadable folder reads as denied, and the heal never changes the mode of its target.
#[cfg(unix)]
#[test]
fn a_link_to_an_unreadable_folder_is_recorded_once_and_its_target_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let mut recorded = Vec::new();
    let got = newest_file_mtime_or_record(&link, AgeSource::MtimeOrCtime, Heal::Fix, |path, _| {
        recorded.push(path);
    });

    let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(got, None);
    assert_eq!(recorded, vec![link], "reported once");
    assert_eq!(mode, 0o000, "the target keeps its mode: {mode:o}");
}

/// #4200: a path that is not a folder is reported once, not retried in a loop.
#[cfg(unix)]
#[test]
fn a_path_that_is_not_a_folder_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let not_a_folder = dir.path().join("plain");
    std::fs::write(&not_a_folder, b"x").unwrap();
    let mut recorded = Vec::new();
    let got = newest_file_mtime_or_record(
        &not_a_folder,
        AgeSource::MtimeOrCtime,
        Heal::Fix,
        |path, _| {
            recorded.push(path);
        },
    );
    assert_eq!(got, None);
    assert_eq!(recorded, vec![not_a_folder]);
}

/// A stamp decades ahead is no clock step. #4132.
fn far_future() -> SystemTime {
    SystemTime::now() + Duration::from_secs(70 * 365 * 86_400)
}

/// #4132: a tree's newest stamp leaves a far-future file out, so a fresh file beside it decides,
/// and the far file alone never pins the tree.
#[test]
fn a_far_future_file_is_left_out_of_the_newest_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let far = dir.path().join("far.txt");
    std::fs::write(&far, b"x").unwrap();
    File::open(&far)
        .unwrap()
        .set_modified(far_future())
        .unwrap();
    let fresh = dir.path().join("fresh.txt");
    std::fs::write(&fresh, b"y").unwrap();
    let stamp = set(&fresh, 1_000_000);

    let got = super::newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap();

    assert_eq!(got, stamp, "the far file is left out");
}

/// #4132: a root folder stamped far ahead does not decide the verdict either. Its fresh child
/// does, and a root with no readable stamp left reads as the oldest.
#[test]
fn a_far_future_root_stamp_does_not_decide_the_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, b"x").unwrap();
    let stamp = set(&file, 1_000_000);
    File::open(dir.path())
        .unwrap()
        .set_modified(far_future())
        .unwrap();

    let got = super::newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap();

    assert_eq!(got, stamp, "the file decides, not the far root");
}

/// #4132: a tree that holds only far-future stamps reads as the oldest, so the cleanup can
/// remove it. Nothing in it is a live write.
#[test]
fn a_tree_of_only_far_future_stamps_reads_as_the_oldest() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    std::fs::write(&file, b"x").unwrap();
    File::open(&file)
        .unwrap()
        .set_modified(far_future())
        .unwrap();
    File::open(dir.path())
        .unwrap()
        .set_modified(far_future())
        .unwrap();

    let got = super::newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap();

    assert_eq!(got, UNIX_EPOCH);
}

/// #4238: a folder that lists but cannot be searched is healed by a real walk. A read-only walk
/// fails on it and keeps its mode.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_searched_is_healed_only_with_the_fix_mode() {
    use std::os::unix::fs::PermissionsExt as _;
    for (heal, expect_ok, expected_mode) in [(Heal::Report, false, 0o600), (Heal::Fix, true, 0o700)]
    {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("listable");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("f"), b"x").unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o600)).unwrap();

        let got = super::newest_file_mtime(&folder, AgeSource::MtimeOnly, heal);

        let mode = std::fs::metadata(&folder).unwrap().permissions().mode() & 0o777;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(got.is_ok(), expect_ok, "{heal:?}");
        assert_eq!(mode, expected_mode, "{heal:?}: {mode:o}");
    }
}
