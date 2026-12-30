#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::materialize::tmp_sweep::StaleSummary;

use super::{human_bytes, stale_tmp_hint, stale_tmp_text, utc_day};

const DAY: Duration = Duration::from_secs(86_400);

#[test]
fn utc_day_counts_whole_days_from_the_epoch() {
    assert_eq!(utc_day(UNIX_EPOCH), 0);
    assert_eq!(utc_day(UNIX_EPOCH + DAY - Duration::from_secs(1)), 0);
    assert_eq!(utc_day(UNIX_EPOCH + DAY), 1);
}

#[test]
fn a_clock_before_the_epoch_counts_as_day_zero() {
    assert_eq!(utc_day(UNIX_EPOCH - DAY), 0);
}

#[test]
fn human_bytes_picks_the_largest_unit_that_keeps_one_or_more() {
    assert_eq!(human_bytes(0), "0 B");
    assert_eq!(human_bytes(1023), "1023 B");
    assert_eq!(human_bytes(1024), "1 KiB");
    assert_eq!(human_bytes(3 * 1024 * 1024 + 5), "3 MiB");
    assert_eq!(human_bytes(6 * 1024 * 1024 * 1024), "6 GiB");
}

#[test]
fn the_hint_names_the_count_size_retention_and_command() {
    let summary = StaleSummary {
        count: 4,
        bytes: 2 * 1024 * 1024,
        bytes_partial: false,
        unreadable: 0,
    };

    let text = stale_tmp_text(&summary, 168);

    assert_eq!(
        text,
        "llmenv: 4 state/tmp entries (2 MiB) have not changed in 168 hours. \
         Fix: run `llmenv clean` to remove them."
    );
}

#[test]
fn the_hint_is_shown_once_per_day_and_only_when_entries_are_stale() {
    let state = tempfile::tempdir().unwrap();
    let tmp = state.path().join("tmp");
    let stale = tmp.join("cargo-old");
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("artifact"), [0_u8; 64]).unwrap();
    // An entry is stale by its newest mtime, so the file inside is aged along with the folder.
    let long_ago = SystemTime::now() - 30 * DAY;
    for path in [stale.clone(), stale.join("artifact")] {
        fs::File::open(&path)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }
    let now = SystemTime::now();

    let first = stale_tmp_hint(
        (state.path(), state.path()),
        168,
        now,
        crate::materialize::cache::AgeSource::MtimeOnly,
        || Ok(Vec::new()),
    )
    .expect("a stale entry gives a hint");
    assert!(first.contains("1 state/tmp entries"), "{first}");
    assert!(
        stale_tmp_hint(
            (state.path(), state.path()),
            168,
            now,
            crate::materialize::cache::AgeSource::MtimeOnly,
            || Ok(Vec::new()),
        )
        .is_none(),
        "the hint repeated on the same day"
    );
    assert!(
        stale_tmp_hint(
            (state.path(), state.path()),
            168,
            now + DAY,
            crate::materialize::cache::AgeSource::MtimeOnly,
            || Ok(Vec::new()),
        )
        .is_some(),
        "the hint did not return on the next day"
    );
    assert!(stale.exists(), "the hint removed an entry");
}

#[test]
fn no_hint_when_nothing_is_stale() {
    let state = tempfile::tempdir().unwrap();
    fs::create_dir_all(state.path().join("tmp").join("fresh")).unwrap();

    assert!(
        stale_tmp_hint(
            (state.path(), state.path()),
            168,
            SystemTime::now(),
            crate::materialize::cache::AgeSource::MtimeOnly,
            || Ok(Vec::new()),
        )
        .is_none()
    );
}
