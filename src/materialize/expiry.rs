//! The age test that decides whether a cache or temp entry is old enough to remove (#2954).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// An mtime this far ahead of the clock is a fresh write, not skew. A coarse file-system
/// timestamp can put a write slightly ahead of the clock read.
pub(crate) const CLOCK_SKEW_TOLERANCE: Duration = Duration::from_secs(5);

/// An mtime this far ahead of the clock is not a clock that stepped back. A snapshot restore or a
/// bad clock step is a matter of hours or days, so a file stamped a month ahead is stale by any
/// rule, and the cleanup removes it (#4132). A smaller gap is kept, as before (#2860).
const FAR_FUTURE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// When an entry counts as expired, and which timestamp measures the age of its files (#3195).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgeRule {
    /// An entry whose age is more than this is expired.
    pub older_than: Duration,
    /// The timestamp that judges the files under the entry.
    pub source: crate::materialize::cache::AgeSource,
}

impl AgeRule {
    /// The production rule: entries older than `older_than`, judged by mtime or change time, so a
    /// restored tree is kept (#3195). Only tests build a rule with `AgeSource::MtimeOnly` (#3280).
    pub(crate) fn new(older_than: Duration) -> Self {
        Self {
            older_than,
            source: crate::materialize::cache::AgeSource::MtimeOrCtime,
        }
    }
}

/// The paths whose clock-skew error is already logged in this process. A cache sweep scans a
/// folder twice, once for its gate and once for the sweep, so one skewed entry would log twice.
static SKEW_REPORTED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// Record that `path` has a clock-skew report. True only the first time in this process (#3077).
fn first_skew_report(path: &Path) -> bool {
    SKEW_REPORTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path.to_path_buf())
}

/// Whether `path` has a clock-skew report in this process.
#[cfg(test)]
pub(crate) fn skew_was_reported(path: &Path) -> bool {
    SKEW_REPORTED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(path)
}

/// Check whether `mtime` is older than `older_than` relative to `now`.
///
/// An mtime in the future is kept. It stays kept until the clock passes it, and then its age is
/// measured normally. A clock that moved backward must not delete live data, and the `state/tmp`
/// sweep keeps such an entry too (#2860). A tree scan leaves a far-future stamp out before it
/// reaches this check (#4132), so a far-future file cannot pin its folder.
///
/// `now` is the only clock of the verdict, so a gate and the sweep that follows agree (#3374).
/// `now` is read once before a walk, so a write made during the walk can be ahead of it. Such an
/// entry is kept, and the wall clock decides only whether its mtime is logged as skew (#2954).
pub(crate) fn is_expired(
    now: SystemTime,
    mtime: SystemTime,
    older_than: Duration,
    path: &Path,
) -> bool {
    match now.duration_since(mtime) {
        Ok(elapsed) => elapsed > older_than,
        Err(_) => {
            let ahead = mtime.duration_since(SystemTime::now()).unwrap_or_default();
            report_future_mtime(path, ahead);
            false
        }
    }
}

/// Whether `stamp` is more than [`FAR_FUTURE`] ahead of the wall clock. A walk that takes the
/// newest stamp of a tree leaves such a stamp out, so one file from the year 2096 cannot keep the
/// whole tree alive, and a fresh file beside it still counts (#4132).
pub(crate) fn is_far_future(stamp: SystemTime) -> bool {
    is_far_future_at(SystemTime::now(), stamp)
}

/// [`is_far_future`] against the clock `now` that the caller already holds, so a judgement that
/// takes its own `now` uses one clock throughout (#4227).
pub(crate) fn is_far_future_at(now: SystemTime, stamp: SystemTime) -> bool {
    stamp
        .duration_since(now)
        .is_ok_and(|ahead| ahead > FAR_FUTURE)
}

/// Log that a scan of the tree at `root` left out `count` stamps that are more than [`FAR_FUTURE`]
/// ahead of the clock. `first` is the path of the first one and `ahead` is how far ahead it is.
/// It is logged once for each tree and process, because a cache folder is scanned twice, once for
/// its gate and once for the sweep (#4132).
pub(crate) fn report_far_future(root: &Path, count: usize, first: &Path, ahead: Duration) {
    if first_skew_report(root) {
        tracing::error!(
            skew_secs = ahead.as_secs(),
            "clock skew: {count} files under {} have a modification time more than {} days in the \
             future, so the cleanup leaves them out and judges the folder by its other files. The \
             first is {}, {} days ahead.",
            root.display(),
            FAR_FUTURE.as_secs() / 86_400,
            first.display(),
            ahead.as_secs() / 86_400
        );
    }
}

/// Log an entry whose mtime is `ahead` of the wall clock. A small gap is a write during the walk
/// or a coarse clock; a larger gap is clock skew, logged once for each path.
fn report_future_mtime(path: &Path, ahead: Duration) {
    if ahead <= CLOCK_SKEW_TOLERANCE {
        tracing::debug!(
            "{} has an mtime {}ms ahead of the clock, within tolerance, so it is kept",
            path.display(),
            ahead.as_millis()
        );
    } else if first_skew_report(path) {
        // Error level: an entry with a future mtime is kept, so the cause must show.
        tracing::error!(
            skew_secs = ahead.as_secs(),
            "clock skew: {} has an mtime {}s in the future; keeping the entry",
            path.display(),
            ahead.as_secs()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clock_skew_path_is_reported_once_per_process() {
        // A unique path, because the set is process-wide and other tests share it.
        let path = Path::new("/llmenv-test/skew-report-once/entry");
        assert!(first_skew_report(path));
        assert!(!first_skew_report(path));
    }

    const OLDER_THAN: Duration = Duration::from_secs(60);

    proptest::proptest! {
        // An entry is expired exactly when its age is above the limit, and a larger age stays
        // expired. An mtime at or after the clock is never expired.
        #[test]
        fn expiry_is_a_threshold_on_the_age(
            age in 0u64..10_000,
            limit in 0u64..10_000,
            extra in 0u64..10_000,
            ahead in 0u64..10_000,
        ) {
            let now = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000);
            let path = Path::new("/llmenv-test/expiry-threshold");
            let limit = Duration::from_secs(limit);
            let expired = |age: u64| is_expired(now, now - Duration::from_secs(age), limit, path);
            proptest::prop_assert_eq!(expired(age), Duration::from_secs(age) > limit);
            if expired(age) {
                proptest::prop_assert!(expired(age + extra));
            }
            let future = now + Duration::from_secs(ahead);
            proptest::prop_assert!(!is_expired(now, future, limit, path));
        }
    }

    /// The given clock is the only clock of the verdict (#3374). An mtime after it is kept, even
    /// when the wall clock calls the entry old.
    #[test]
    fn an_mtime_after_the_given_clock_is_kept_whatever_the_wall_clock_says() {
        let now = std::time::UNIX_EPOCH + Duration::from_secs(1_000);
        let mtime = std::time::UNIX_EPOCH + Duration::from_secs(2_000);
        assert!(!is_expired(now, mtime, OLDER_THAN, Path::new("/ahead")));
    }

    #[test]
    fn a_stamp_is_far_in_the_future_only_past_the_limit() {
        let now = SystemTime::now();
        assert!(is_far_future(now + FAR_FUTURE + Duration::from_secs(60)));
        assert!(!is_far_future(now + Duration::from_secs(86_400)));
        assert!(!is_far_future(now - Duration::from_secs(86_400)));
    }

    #[test]
    fn an_entry_older_than_the_threshold_is_expired() {
        let now = SystemTime::now();
        assert!(is_expired(
            now,
            now - Duration::from_secs(61),
            OLDER_THAN,
            Path::new("e")
        ));
    }

    #[test]
    fn an_entry_exactly_at_the_threshold_is_kept() {
        let now = SystemTime::now();
        assert!(!is_expired(
            now,
            now - OLDER_THAN,
            OLDER_THAN,
            Path::new("e")
        ));
    }

    #[test]
    fn a_future_mtime_beyond_the_tolerance_is_kept() {
        let now = SystemTime::now();
        let future = now + Duration::from_secs(3600);
        assert!(!is_expired(now, future, Duration::ZERO, Path::new("e")));
    }

    #[test]
    fn a_future_mtime_within_the_tolerance_is_kept() {
        let now = SystemTime::now();
        let slightly_ahead = now + Duration::from_secs(1);
        assert!(!is_expired(
            now,
            slightly_ahead,
            Duration::ZERO,
            Path::new("e")
        ));
    }
}
