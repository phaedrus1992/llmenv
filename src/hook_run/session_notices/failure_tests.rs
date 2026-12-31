#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::SystemTime;

use super::{HINT_MARKER, stale_tmp_hint};

#[test]
fn a_marker_that_cannot_be_read_is_a_problem_notice() {
    let state = tempfile::tempdir().unwrap();
    // A directory where the marker file belongs: reading it fails, and it is not NotFound.
    fs::create_dir(state.path().join(HINT_MARKER)).unwrap();

    let notice = stale_tmp_hint(
        (state.path(), state.path()),
        168,
        SystemTime::now(),
        crate::materialize::cache::AgeSource::MtimeOnly,
        || Ok(Vec::new()),
    )
    .expect("an unreadable marker is shown, not skipped");

    assert!(notice.contains("cannot read"), "{notice}");
    assert!(notice.contains("llmenv doctor"), "no fix named: {notice}");
}

/// #4238: the hint only reads. An unreadable entry keeps its mode, and the hint counts it as
/// one that could not be read.
#[test]
fn an_unreadable_entry_is_counted_and_not_healed_by_the_hint() {
    let state = tempfile::tempdir().unwrap();
    let locked = state.path().join("tmp").join("locked");
    fs::create_dir_all(&locked).unwrap();
    fs::write(locked.join("inner"), b"i").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

    let notice = stale_tmp_hint(
        (state.path(), state.path()),
        168,
        SystemTime::now(),
        crate::materialize::cache::AgeSource::MtimeOnly,
        || Ok(Vec::new()),
    );

    let mode = fs::metadata(&locked).unwrap().permissions().mode() & 0o777;
    // Restore a mode that lets the tempdir be removed, whatever the result.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(mode, 0, "the hint must not change the mode: {mode:o}");
    let notice = notice.expect("an unreadable entry earns a notice");
    assert!(
        notice.contains("1 state/tmp entries could not be read"),
        "{notice}"
    );
}

// #4238: an entry inside a stale folder keeps its mode too, and the hint counts it as one that
// could not be read (#3746).
#[test]
fn an_entry_inside_a_stale_folder_is_counted_and_not_healed_by_the_hint() {
    let state = tempfile::tempdir().unwrap();
    let stale = state.path().join("tmp").join("stale");
    let locked = stale.join("locked");
    fs::create_dir_all(&locked).unwrap();
    fs::write(locked.join("inner"), b"i").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

    // A clock 30 days ahead makes the new folder older than the 7-day rule.
    let later = SystemTime::now() + std::time::Duration::from_secs(30 * 86_400);
    let notice = stale_tmp_hint(
        (state.path(), state.path()),
        168,
        later,
        crate::materialize::cache::AgeSource::MtimeOnly,
        || Ok(Vec::new()),
    );

    let mode = fs::metadata(&locked).unwrap().permissions().mode() & 0o777;
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(mode, 0, "the hint must not change the mode: {mode:o}");
    assert!(
        notice.is_some_and(|n| n.contains("could not be read")),
        "an unreadable entry must be reported"
    );
}

#[test]
fn a_folder_that_cannot_be_read_is_reported_again_the_same_day() {
    let state = tempfile::tempdir().unwrap();
    fs::write(state.path().join("tmp"), "not a folder").unwrap();
    let now = SystemTime::now();
    for _ in 0..2 {
        let notice = stale_tmp_hint(
            (state.path(), state.path()),
            168,
            now,
            crate::materialize::cache::AgeSource::MtimeOnly,
            || Ok(Vec::new()),
        );
        assert!(notice.is_some_and(|n| n.contains("check failed")));
    }
}

#[test]
fn a_failed_list_of_open_files_runs_one_time_a_day() {
    let state = tempfile::tempdir().unwrap();
    let stale = state.path().join("tmp/cargo-old");
    fs::create_dir_all(&stale).unwrap();
    let long_ago = SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    fs::File::open(&stale)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    let now = SystemTime::now();
    let check = || {
        stale_tmp_hint(
            (state.path(), state.path()),
            168,
            now,
            crate::materialize::cache::AgeSource::MtimeOnly,
            || Err(anyhow::anyhow!("lsof timed out")),
        )
    };
    assert!(check().is_some_and(|n| n.contains("lsof timed out")));
    assert!(check().is_none());
}

/// The hint over one state folder, judged 30 days from now, with a count of the listings.
fn hint_with_failed_listing(
    state: &std::path::Path,
    listings: &std::cell::Cell<u32>,
) -> Option<String> {
    stale_tmp_hint(
        (state, state),
        168,
        SystemTime::now(),
        crate::materialize::cache::AgeSource::MtimeOnly,
        || {
            listings.set(listings.get() + 1);
            anyhow::bail!("lsof failed")
        },
    )
}

/// #4794: after `lsof` failed, later sessions of the day read the folders again with no second
/// `lsof` run, so a folder error stays visible.
#[test]
fn a_folder_error_after_a_failed_listing_is_told_again_without_lsof() {
    let state = tempfile::tempdir().unwrap();
    let tmp = state.path().join("tmp");
    fs::create_dir_all(tmp.join("stale")).unwrap();
    fs::write(tmp.join("stale").join("file"), b"f").unwrap();
    // An entry is stale by its newest mtime.
    let long_ago = SystemTime::now() - std::time::Duration::from_secs(30 * 86_400);
    for path in [tmp.join("stale").join("file"), tmp.join("stale")] {
        fs::File::open(path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }
    let listings = std::cell::Cell::new(0);
    hint_with_failed_listing(state.path(), &listings).expect("the failed listing is told");
    assert_eq!(
        hint_with_failed_listing(state.path(), &listings),
        None,
        "no folder error yet"
    );

    // A file in place of the folder cannot be read as one.
    fs::remove_dir_all(&tmp).unwrap();
    fs::write(&tmp, b"not a folder").unwrap();
    let notice = hint_with_failed_listing(state.path(), &listings).expect("the folder error");

    assert!(
        notice.contains("the stale state/tmp check failed"),
        "{notice}"
    );
    assert_eq!(listings.get(), 1);
}
