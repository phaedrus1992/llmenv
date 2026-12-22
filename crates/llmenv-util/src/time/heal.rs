//! The heal of a stored timestamp that cannot be read (#3910).
//!
//! A timestamp in a task or a session file that does not parse is a bad write, or an edit by
//! another program. A reader that refuses the file leaves the commands that would fix it unable
//! to run. A reader instead takes the file time as the value, which is a close
//! estimate of the last write, and says so in one notice. The next write of the file saves the
//! value, so the repair needs no command. A read that is only a read does not write the record.
//! A record that nothing saves again keeps its bad value, so a marker file in the state folder
//! keeps the notice to once for each value. Only a process that delivers its notices makes the
//! marker, so a status line render cannot use up the notice (#4229).

use std::path::Path;
use std::time::{Duration, SystemTime};

use jiff::Timestamp;

/// A stored time this far ahead of the clock is not a write of llmenv, so it is healed too. The
/// margin keeps a coarse timestamp or a small skew from raising a notice (#3910).
const FUTURE_MARGIN: Duration = Duration::from_secs(60 * 60);

/// The most characters of a bad value that a notice shows. The value is another program's text, so
/// it is cut and cleaned.
const SHOWN_VALUE_CHARS: usize = 40;

/// Replace `value` with the time of the file at `path` when it is not a readable RFC 3339 time, or
/// when it is more than an hour ahead of the clock, and tell the agent once per process. `record`
/// names the record, such as `task 'x'`, and `field` names the field. Returns true when
/// the value was healed.
///
/// The file time is capped at the clock. A file whose time is ahead of the clock, or cannot be
/// read, heals to the whole second of the clock, and the notice says so. The value in the file
/// stays as it is until the next write saves the record, because a read path must not write
/// (#3910).
pub fn heal_stored_field(value: &mut String, field: &str, record: &str, path: &Path) -> bool {
    let now = SystemTime::now();
    let Some(why) = problem(value, now) else {
        return false;
    };
    let (healed, source) = file_time(path, now);
    let shown = shown(value);
    // The record name comes from the file too, so it is cut and cleaned like the value.
    let record = shown_record(record);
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
    // A process that does not deliver notices records one for itself and makes no marker, so the
    // next hook run still shows it.
    if !crate::agent_notice::delivers() || first_notice(path, field, value) {
        crate::agent_notice::record_logged(notice);
    } else {
        tracing::debug!(path = %path.display(), field, "a healed timestamp was noticed before");
    }
    *value = healed;
    true
}

/// `text` without unsafe characters, cut to [`SHOWN_VALUE_CHARS`].
fn shown(text: &str) -> String {
    crate::strip_unsafe_chars(text)
        .chars()
        .take(SHOWN_VALUE_CHARS)
        .collect()
}

/// The record name for a notice: the same clean and cut as a value, with room for a label.
fn shown_record(record: &str) -> String {
    crate::strip_unsafe_chars(record)
        .chars()
        .take(SHOWN_VALUE_CHARS + 20)
        .collect()
}

/// How long a marker stays. A record that is saved heals for good, so its marker is then dead.
const MARKER_DAYS: u64 = 30;

/// Whether this is the first time that `path` shows `value` in `field`. A marker file in the
/// `heal-seen` folder of the state folder keeps the answer across processes, so a record that
/// nothing saves again gives one notice, not one for each hook run. The marker also names the
/// modification time of the record, so a program that writes the same bad value again gets a new
/// notice. A marker that cannot be made gives a notice, because a repeated notice costs less than
/// a hidden one.
fn first_notice(path: &Path, field: &str, value: &str) -> bool {
    let Some(state_dir) = state_dir_of(path) else {
        return true;
    };
    let dir = state_dir.join("heal-seen");
    let modified = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok();
    match make_marker(&dir, &marker_name(path, field, value, modified)) {
        Ok(first) => first,
        Err(e) => {
            tracing::warn!(dir = %dir.display(), "cannot keep the heal marker: {e}");
            true
        }
    }
}

/// The state folder of a task or session file: `<state>/tasks/<file>` and
/// `<state>/tasks/sessions/<file>`. `None` for a path that has neither layout, or that is not
/// absolute, so no marker is made in the current folder.
fn state_dir_of(path: &Path) -> Option<&Path> {
    if !path.is_absolute() {
        return None;
    }
    let records = path.parent()?;
    let name = |dir: &Path| dir.file_name().and_then(|n| n.to_str()).map(str::to_owned);
    let tasks = if name(records).as_deref() == Some("sessions") {
        records.parent()?
    } else {
        records
    };
    if name(tasks).as_deref() != Some("tasks") {
        return None;
    }
    tasks.parent()
}

/// The name of the marker for one bad value of one field of one record, at one modification time.
fn marker_name(path: &Path, field: &str, value: &str, modified: Option<SystemTime>) -> String {
    use sha2::{Digest, Sha256};
    let nanos = modified
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos());
    let mut hasher = Sha256::new();
    for part in [
        path.as_os_str().as_encoded_bytes(),
        field.as_bytes(),
        value.as_bytes(),
        &nanos.to_le_bytes(),
    ] {
        // The length keeps ("ab", "c") apart from ("a", "bc").
        hasher.update(part.len().to_le_bytes());
        hasher.update(part);
    }
    // Lower-case hex of the first 16 bytes. `write!` to a `String` cannot fail.
    hasher.finalize()[..16]
        .iter()
        .fold(String::new(), |mut text, byte| {
            let _ = std::fmt::Write::write_fmt(&mut text, format_args!("{byte:02x}"));
            text
        })
}

/// Make the marker `name` in `dir`. `true` when it is new. Markers older than [`MARKER_DAYS`] are
/// removed when a new one is made, so the folder stays small.
fn make_marker(dir: &Path, name: &str) -> std::io::Result<bool> {
    llmenv_paths::create_dir_owner_only(dir).map_err(std::io::Error::other)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    llmenv_paths::refuse_symlink(&mut options);
    match options.open(dir.join(name)) {
        Ok(_) => {
            prune_markers(dir);
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// Remove the markers in `dir` that are older than [`MARKER_DAYS`]. A marker that cannot be
/// removed is logged.
fn prune_markers(dir: &Path) {
    let max_age = Duration::from_secs(MARKER_DAYS * 86_400);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old
            && let Err(e) = std::fs::remove_file(entry.path())
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                "cannot remove the old heal marker {}: {e}",
                entry.path().display()
            );
        }
    }
}

/// Where a healed time comes from.
enum Source {
    File,
    Clock,
}

/// Why `value` needs a heal: it is not a readable RFC 3339 time, or it is more than
/// [`FUTURE_MARGIN`] ahead of `now`. A value that needs no heal gives `None`.
fn problem(value: &str, now: SystemTime) -> Option<&'static str> {
    match super::parse_rfc3339(value) {
        Err(_) => Some("is not a readable RFC 3339 time"),
        Ok(at) => at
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
mod props;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    /// A record file under `<dir>/tasks`, so the marker folder of the heal is under `dir` too.
    fn file_with_time(dir: &Path, name: &str, secs_ago: u64) -> std::path::PathBuf {
        let folder = dir.join("tasks");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(name);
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
            .duration_since(SystemTime::try_from(parsed).unwrap())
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
        assert!(
            ours[0].contains("is not a readable RFC 3339 time"),
            "{}",
            ours[0]
        );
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
        assert!(
            SystemTime::try_from(healed).unwrap() <= SystemTime::now(),
            "{far}"
        );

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
        assert!(SystemTime::try_from(parsed).unwrap() <= now, "{text}");
        assert!(matches!(source, Source::Clock));
    }

    #[test]
    fn a_file_that_cannot_be_read_gives_the_clock_in_whole_seconds() {
        let now = SystemTime::now();
        let (text, source) = file_time(Path::new("/llmenv-test/no-such-file.json"), now);
        let parsed: Timestamp = text.parse().unwrap();
        assert_eq!(parsed.subsec_nanosecond(), 0, "{text}");
        let gap = now
            .duration_since(SystemTime::try_from(parsed).unwrap())
            .unwrap_or_default();
        assert!(gap < Duration::from_secs(5), "{text}");
        assert!(matches!(source, Source::Clock));
    }

    /// The text of a notice for a file with no usable time does not hold the clock, so a second
    /// read in the same process adds no second notice.
    #[test]
    fn a_repeat_read_of_a_file_with_no_usable_time_gives_one_notice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks").join("heal-repeat.json");
        for _ in 0..3 {
            let mut value = "bad".to_string();
            heal_stored_field(&mut value, "created_at", "task 'heal-repeat'", &path);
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

    /// #4229: a record that nothing saves again gives one notice for each value, across processes.
    #[test]
    fn a_marker_keeps_the_notice_to_once_for_one_value_of_one_field() {
        let state = tempfile::tempdir().unwrap();
        let record = file_with_time(state.path(), "t.json", 100);
        assert!(first_notice(&record, "created_at", "bad"));
        assert!(
            !first_notice(&record, "created_at", "bad"),
            "same value, same field"
        );
        assert!(first_notice(&record, "updated_at", "bad"), "another field");
        assert!(
            first_notice(&record, "created_at", "worse"),
            "another value"
        );
        let other = file_with_time(state.path(), "u.json", 100);
        assert!(first_notice(&other, "created_at", "bad"), "another record");
    }

    /// A program that writes the same bad value again changes the modification time, so the
    /// notice shows again.
    #[test]
    fn the_same_bad_value_written_again_gives_a_new_notice() {
        let state = tempfile::tempdir().unwrap();
        let record = file_with_time(state.path(), "t.json", 100);
        assert!(first_notice(&record, "created_at", "bad"));
        assert!(!first_notice(&record, "created_at", "bad"));
        let later = SystemTime::now() - Duration::from_secs(10);
        std::fs::File::open(&record)
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(first_notice(&record, "created_at", "bad"));
    }

    /// The marker folder is in the state folder for a task file and for a session file.
    #[test]
    fn the_state_folder_comes_from_a_task_or_a_session_path() {
        let state = tempfile::tempdir().unwrap();
        let root = state.path();
        assert_eq!(state_dir_of(&root.join("tasks").join("t.json")), Some(root));
        assert_eq!(
            state_dir_of(&root.join("tasks").join("sessions").join("s.json")),
            Some(root)
        );
        assert_eq!(state_dir_of(&root.join("other").join("t.json")), None);
        assert_eq!(
            state_dir_of(Path::new("tasks/t.json")),
            None,
            "a relative path"
        );
        assert_eq!(state_dir_of(Path::new("t.json")), None);
    }

    #[test]
    fn a_session_file_puts_its_marker_in_the_state_folder() {
        let state = tempfile::tempdir().unwrap();
        let sessions = state.path().join("tasks").join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        let record = sessions.join("s.json");
        std::fs::write(&record, "{}").unwrap();
        assert!(first_notice(&record, "started_at", "bad"));
        assert!(state.path().join("heal-seen").is_dir());
        assert!(!state.path().join("tasks").join("heal-seen").exists());
    }

    #[test]
    fn a_record_with_no_state_folder_always_gives_a_notice() {
        assert!(first_notice(Path::new("t.json"), "created_at", "bad"));
        assert!(first_notice(Path::new("t.json"), "created_at", "bad"));
    }

    #[test]
    fn the_marker_name_keeps_the_parts_apart() {
        let record = Path::new("/s/tasks/t.json");
        assert_ne!(
            marker_name(record, "ab", "c", None),
            marker_name(record, "a", "bc", None)
        );
    }

    #[test]
    fn a_new_marker_removes_the_markers_that_are_too_old() {
        let state = tempfile::tempdir().unwrap();
        let record = file_with_time(state.path(), "t.json", 100);
        assert!(first_notice(&record, "created_at", "old"));
        let dir = state.path().join("heal-seen");
        let old = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let long_ago = SystemTime::now() - Duration::from_secs((MARKER_DAYS + 1) * 86_400);
        std::fs::File::open(&old)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
        assert!(first_notice(&record, "created_at", "new"));
        assert!(!old.exists(), "the old marker goes");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    /// #4229: in a process that delivers notices, a second process heals the value and stays quiet.
    #[test]
    fn a_second_process_heals_the_value_and_stays_quiet() {
        crate::agent_notice::mark_delivering();
        let state = tempfile::tempdir().unwrap();
        let record = file_with_time(state.path(), "t-4229.json", 3600);
        let mut value = "yesterday".to_string();
        assert!(heal_stored_field(
            &mut value,
            "created_at",
            "task 't-4229'",
            &record
        ));
        let first = crate::agent_notice::current().unwrap_or_default();
        assert!(
            first.contains("task 't-4229'"),
            "the first process notices: {first}"
        );
        // A new process has an empty in-process list. The marker is what it sees.
        crate::agent_notice::forget_containing("task 't-4229'");
        let mut again = "yesterday".to_string();
        assert!(heal_stored_field(
            &mut again,
            "created_at",
            "task 't-4229'",
            &record
        ));
        assert_ne!(again, "yesterday", "the value still heals");
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(
            !notices.contains("task 't-4229'"),
            "no second notice: {notices}"
        );
    }
}
