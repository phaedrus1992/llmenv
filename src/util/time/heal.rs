//! The heal of a stored timestamp that cannot be read (#3910).
//!
//! A timestamp in a task or a session file that does not parse is a bad write, or an edit by
//! another program. A reader that refuses the file leaves the commands that would fix it unable
//! to run. A reader instead takes the file time as the value, which is a close
//! estimate of the last write, and says so in one notice. The next write of the file saves the
//! value, so the repair needs no command. A read that is only a read does not write.

use std::path::Path;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

/// A stored time this far ahead of the clock is not a write of llmenv, so it is healed too. The
/// margin keeps a coarse timestamp or a small skew from raising a notice (#3910).
const FUTURE_MARGIN: Duration = Duration::from_secs(60 * 60);

/// The most characters of a bad value that a notice shows. The value is another program's text, so
/// it is cut and cleaned.
const SHOWN_VALUE_CHARS: usize = 40;

/// Replace `value` with the time of the file at `path` when it is not RFC 3339, or when it is more
/// than an hour ahead of the clock, and tell the agent once per process. `record` names the
/// record, such as `task 'x'`, and `field` names the field. Returns true when the value was healed.
///
/// The file time is capped at the clock. A file whose time is ahead of the clock, or cannot be
/// read, heals to the whole second of the clock, and the notice says so. The value in the file
/// stays as it is until the next write saves the record, because a read path must not write
/// (#3910).
pub(crate) fn heal_stored_field(
    value: &mut String,
    field: &str,
    record: &str,
    path: &Path,
) -> bool {
    let now = SystemTime::now();
    let Some(why) = problem(value, now) else {
        return false;
    };
    let (healed, source) = file_time(path, now);
    let shown: String = crate::util::strip_unsafe_chars(value)
        .chars()
        .take(SHOWN_VALUE_CHARS)
        .collect();
    let notice = match source {
        // The new value is in the text only when the file time gives it, so the text is the same
        // on every read and the in-process dedupe holds.
        Source::File => format!(
            "llmenv: {record} at {} has {field} \"{shown}\", which {why}, so it reads as {healed}, \
             the time of the file. Fix: any change to the record saves that value.",
            path.display()
        ),
        Source::Clock => format!(
            "llmenv: {record} at {} has {field} \"{shown}\", which {why}, so it reads as the current \
             time, because the time of the file is not usable. Fix: any change to the record \
             saves a readable value.",
            path.display()
        ),
    };
    crate::agent_notice::record_logged(notice);
    *value = healed;
    true
}

/// Where a healed time comes from.
enum Source {
    File,
    Clock,
}

/// Why `value` needs a heal: it is not RFC 3339, or it is more than [`FUTURE_MARGIN`] ahead of
/// `now`. A value that needs no heal gives `None`.
fn problem(value: &str, now: SystemTime) -> Option<&'static str> {
    match value.parse::<Timestamp>() {
        Err(_) => Some("is not RFC 3339"),
        Ok(ts) => SystemTime::from(ts)
            .duration_since(now)
            .is_ok_and(|ahead| ahead > FUTURE_MARGIN)
            .then_some("is more than an hour ahead of the clock"),
    }
}

/// The modification time of `path` as RFC 3339 text in whole seconds, and where it came from. A
/// file time that is ahead of `now`, or cannot be read, gives the whole second of `now`.
fn file_time(path: &Path, now: SystemTime) -> (String, Source) {
    let modified = std::fs::metadata(path).and_then(|meta| meta.modified());
    let (time, source) = match modified {
        Ok(time) if time <= now => (time, Source::File),
        _ => (now, Source::Clock),
    };
    let ts = Timestamp::try_from(time).unwrap_or_else(|_| Timestamp::now());
    let whole = Timestamp::from_second(ts.as_second()).unwrap_or(ts);
    (whole.to_string(), source)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    fn file_with_time(dir: &Path, name: &str, secs_ago: u64) -> std::path::PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, b"{}").unwrap();
        let when = SystemTime::now() - Duration::from_secs(secs_ago);
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(when)
            .unwrap();
        path
    }

    #[test]
    fn a_value_that_is_not_rfc_3339_heals_to_the_file_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with_time(dir.path(), "task-heal-a.json", 3600);
        let mut value = "yesterday".to_string();

        let healed = heal_stored_field(&mut value, "created_at", "task 'heal-a'", &path);

        assert!(healed);
        let parsed: Timestamp = value.parse().unwrap();
        let age = SystemTime::now()
            .duration_since(SystemTime::from(parsed))
            .unwrap();
        assert!(
            age >= Duration::from_secs(3590) && age <= Duration::from_secs(3700),
            "the file time, an hour ago: {value}"
        );
        let notices = crate::agent_notice::current().unwrap_or_default();
        let ours: Vec<&str> = notices
            .lines()
            .filter(|line| line.contains("task 'heal-a'"))
            .collect();
        assert_eq!(ours.len(), 1, "{notices}");
        assert!(ours[0].contains("created_at"), "{}", ours[0]);
        assert!(ours[0].contains("\"yesterday\""), "{}", ours[0]);
        assert!(ours[0].contains("is not RFC 3339"), "{}", ours[0]);
        assert!(ours[0].contains(&value), "the new value: {}", ours[0]);
        assert!(ours[0].contains("Fix:"), "{}", ours[0]);
    }

    #[test]
    fn a_valid_value_is_left_alone_and_gives_no_notice() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with_time(dir.path(), "task-heal-b.json", 10);
        let mut value = "2026-01-01T00:00:00Z".to_string();

        assert!(!heal_stored_field(
            &mut value,
            "updated_at",
            "task 'heal-b'",
            &path
        ));

        assert_eq!(value, "2026-01-01T00:00:00Z");
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(!notices.contains("task 'heal-b'"), "{notices}");
    }

    /// A time more than an hour ahead heals too, and a time inside the margin is left alone.
    #[test]
    fn a_time_far_in_the_future_heals_and_a_small_skew_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with_time(dir.path(), "task-heal-c.json", 60);
        let ahead = |secs: u64| {
            Timestamp::try_from(SystemTime::now() + Duration::from_secs(secs))
                .unwrap()
                .to_string()
        };
        let mut far = ahead(3 * 3600);
        assert!(heal_stored_field(
            &mut far,
            "updated_at",
            "task 'heal-c'",
            &path
        ));
        let healed: Timestamp = far.parse().unwrap();
        assert!(SystemTime::from(healed) <= SystemTime::now(), "{far}");

        let mut near = ahead(60);
        let before = near.clone();
        assert!(!heal_stored_field(
            &mut near,
            "updated_at",
            "task 'heal-d'",
            &path
        ));
        assert_eq!(near, before);
    }

    /// The file time never lies ahead of the clock, so a file written under a clock that stepped
    /// back heals to the clock, and the source says so.
    #[test]
    fn a_file_time_ahead_of_the_clock_gives_the_clock() {
        let now = SystemTime::now();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("future-file.json");
        std::fs::write(&path, b"{}").unwrap();
        std::fs::File::open(&path)
            .unwrap()
            .set_modified(now + Duration::from_secs(86_400))
            .unwrap();
        let (text, source) = file_time(&path, now);
        let parsed: Timestamp = text.parse().unwrap();
        assert!(SystemTime::from(parsed) <= now, "{text}");
        assert!(matches!(source, Source::Clock));
    }

    #[test]
    fn a_file_that_cannot_be_read_gives_the_clock_in_whole_seconds() {
        let now = SystemTime::now();
        let (text, source) = file_time(Path::new("/llmenv-test/no-such-file.json"), now);
        let parsed: Timestamp = text.parse().unwrap();
        assert_eq!(parsed.subsec_nanosecond(), 0, "{text}");
        let gap = now
            .duration_since(SystemTime::from(parsed))
            .unwrap_or_default();
        assert!(gap < Duration::from_secs(5), "{text}");
        assert!(matches!(source, Source::Clock));
    }

    /// The text of a notice for a file with no usable time does not hold the clock, so a second
    /// read in the same process adds no second notice.
    #[test]
    fn a_repeat_read_of_a_file_with_no_usable_time_gives_one_notice() {
        let path = Path::new("/llmenv-test/heal-repeat.json");
        for _ in 0..3 {
            let mut value = "bad".to_string();
            heal_stored_field(&mut value, "created_at", "task 'heal-repeat'", path);
        }
        let notices = crate::agent_notice::current().unwrap_or_default();
        let count = notices.matches("task 'heal-repeat'").count();
        assert_eq!(count, 1, "{notices}");
    }

    #[test]
    fn the_future_notice_says_the_value_is_ahead_of_the_clock() {
        let dir = tempfile::tempdir().unwrap();
        let path = file_with_time(dir.path(), "task-heal-e.json", 60);
        let mut far = Timestamp::try_from(SystemTime::now() + Duration::from_secs(5 * 3600))
            .unwrap()
            .to_string();
        assert!(heal_stored_field(
            &mut far,
            "updated_at",
            "task 'heal-e'",
            &path
        ));
        crate::agent_notice::assert_noticed(&["task 'heal-e'", "ahead of the clock"]);
    }
}
