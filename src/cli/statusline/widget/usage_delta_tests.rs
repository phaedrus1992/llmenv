//! Tests of the usage pace delta and its zone rule (#3911, #3745), split from `tests.rs` for the
//! module budget.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]

use super::super::RateLimitWindow;
use super::super::usage::{self, UsageArgs, render_usage};
use super::usage_delta;

#[test]
fn usage_delta_shows_the_marker_when_the_state_file_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("usage_5h"), "garbage").unwrap();
    assert_eq!(
        usage_delta(Some(dir.path()), "usage_5h", 20.0, 1_000_000, None),
        " (?)"
    );
    // The failed read rewrote the file, so the next render has a sample again.
    assert_eq!(
        usage_delta(
            Some(dir.path()),
            "usage_5h",
            20.0,
            1_000_060,
            Some((1_000_000, 1_018_000))
        ),
        ""
    );
}

/// A sample from an earlier zone is not comparable, so it gives no delta, as the first sample does.
#[test]
fn usage_delta_ignores_a_sample_from_an_earlier_zone() {
    let dir = tempfile::tempdir().unwrap();
    // Earlier zone: the sample is before the zone start at 1_000_000.
    assert_eq!(
        usage_delta(Some(dir.path()), "usage_5h", 20.0, 999_000, None),
        ""
    );
    assert_eq!(
        usage_delta(
            Some(dir.path()),
            "usage_5h",
            24.5,
            1_000_120,
            Some((1_000_000, 1_018_000))
        ),
        ""
    );
}

/// A sample dated after `now` is not comparable, and it is replaced.
#[test]
fn usage_delta_ignores_a_sample_dated_after_now() {
    let dir = tempfile::tempdir().unwrap();
    usage_delta(
        Some(dir.path()),
        "usage_5h",
        20.0,
        1_000_500,
        Some((1_000_000, 1_018_000)),
    );
    assert_eq!(
        usage_delta(
            Some(dir.path()),
            "usage_5h",
            24.5,
            1_000_120,
            Some((1_000_000, 1_018_000))
        ),
        ""
    );
}

/// Without a zone, no delta can be compared, so the unknown marker shows (#3745).
#[test]
fn usage_delta_shows_the_marker_without_a_zone() {
    let dir = tempfile::tempdir().unwrap();
    usage_delta(Some(dir.path()), "usage_5h", 20.0, 1_000_000, None);
    assert_eq!(
        usage_delta(Some(dir.path()), "usage_5h", 24.5, 1_000_120, None),
        " (?)"
    );
}

proptest::proptest! {
    /// A delta is shown only when the prior sample is inside the zone and not after `now`.
    #[test]
    fn usage_delta_compares_only_inside_the_zone(
        prev_ts in -1_000i64..3_000,
        now in 0i64..2_000,
        start in 0i64..1_000,
        width in 1i64..2_000,
        prev_pct in 0.0f64..50.0,
    ) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("usage_5h"), format!("{prev_pct} {prev_ts}")).unwrap();
        // A change of 5 points always rounds to a visible delta.
        let delta = usage_delta(
            Some(dir.path()),
            "usage_5h",
            prev_pct + 5.0,
            now,
            Some((start, start + width)),
        );
        let inside = prev_ts >= start && prev_ts <= now;
        proptest::prop_assert_eq!(!delta.is_empty(), inside, "delta {:?}", delta);
    }
}

/// A reset that has already passed names no current window, so an old sample gives the unknown
/// marker, not a delta across the reset.
#[test]
fn a_passed_reset_gives_the_marker_not_a_delta() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("usage_5h"), "20 999000").unwrap();
    let window = RateLimitWindow {
        used_percentage: Some(24.5),
        resets_at: Some(999_000),
    };
    let args = UsageArgs {
        window: Some(&window),
        now: 1_000_120,
        window_secs: usage::FIVE_HOUR_SECS,
        thresholds: [70, 90],
        state_dir: Some(dir.path()),
        state_key: "usage_5h",
        use_color: false,
    };
    assert_eq!(render_usage(&args, None, "{delta}"), " (?)");
}
