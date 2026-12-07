//! Size rotation of the session-log file, and the prune of its rotated files (#2816).
//!
//! The active file rotates when it reaches [`MAX_BYTES`]. A rotation shifts the older files up
//! one generation, so `<name>.1` holds the newest rotated lines.

use std::path::{Path, PathBuf};

use crate::util::bounded_lock::{LockWaitError, lock_exclusive_within};

/// Size at which the active file rotates. Each line is one hook event, so the cap bounds how
/// much busy hooks add to one file (#2816).
pub(crate) const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Rotated generations kept beside the active file. A rotation drops the oldest one.
pub(crate) const KEPT_ROTATIONS: u32 = 3;

/// Rotate `path` when it holds at least `max_bytes`. Returns the name of the first rotation,
/// or `None` when nothing rotated.
///
/// The rotation holds an advisory lock on a sibling lock file, and checks the length again
/// under it. Two processes can both see a full file. Without the lock, the second would move
/// the first one's new active file into generation 1 (#2831).
pub(crate) fn rotate_if_full(path: &Path, max_bytes: u64) -> std::io::Result<Option<String>> {
    if !is_full(path, max_bytes)? {
        return Ok(None);
    }
    let _lock = rotation_lock(path)?;
    if !is_full(path, max_bytes)? {
        return Ok(None);
    }
    ignore_missing(std::fs::remove_file(rotation_path(path, KEPT_ROTATIONS)))?;
    for n in (1..KEPT_ROTATIONS).rev() {
        ignore_missing(std::fs::rename(
            rotation_path(path, n),
            rotation_path(path, n + 1),
        ))?;
    }
    let first = rotation_path(path, 1);
    std::fs::rename(path, &first)?;
    Ok(first
        .file_name()
        .map(|name| name.to_string_lossy().into_owned()))
}

/// Whether the regular file at path holds at least max_bytes. A missing file is not full.
fn is_full(path: &Path, max_bytes: u64) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(symlink_path_error(path)),
        Ok(meta) if !meta.file_type().is_file() => Err(non_regular_path_error(path)),
        Ok(meta) => Ok(meta.len() >= max_bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(std::io::Error::new(
            e.kind(),
            format!("cannot inspect session log path {}: {e}", path.display()),
        )),
    }
}

fn symlink_path_error(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!(
            "session log path {} is a symbolic link. Fix: set session_log.file.path to a regular file path or remove this link; when unset, the default is <state_dir>/session-log.jsonl",
            path.display()
        ),
    )
}

pub(crate) fn non_regular_path_error(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!(
            "session log path {} is not a regular file. Fix: set session_log.file.path to a regular file path or remove this entry",
            path.display()
        ),
    )
}

/// The suffix of the rotation lock file beside the active log.
const LOCK_SUFFIX: &str = ".rotate.lock";

/// A hook must not stall on a stuck rotation, so the lock gives up after about 500 ms. The
/// append then goes to the active file, and the next append tries the rotation again.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(500);
const LOCK_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// Take the rotation lock beside `path`. A rotation holds it only for a few renames, so a short
/// bounded wait is enough.
///
/// # Errors
/// The lock file cannot be opened, or the lock stays busy for the whole wait.
pub(super) fn rotation_lock(path: &Path) -> std::io::Result<std::fs::File> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(LOCK_SUFFIX);
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = crate::paths::refuse_symlink(&mut opts).open(path.with_file_name(name))?;
    match lock_exclusive_within(&file, LOCK_WAIT, LOCK_POLL).1 {
        Ok(()) => Ok(file),
        Err(LockWaitError::Io(e)) => Err(e),
        Err(LockWaitError::StillHeld) => Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            format!(
                "the session log rotation lock beside {} stays busy",
                path.display()
            ),
        )),
    }
}

/// The first line of a file that follows a rotation. It names the file the old lines moved to.
pub(crate) fn rotation_marker(rotated_to: &str) -> String {
    serde_json::json!({"llmenv_log": "rotated", "rotated_to": rotated_to}).to_string()
}

/// The line that records a failed rotation in the active file. The event follows it there.
pub(crate) fn rotation_failed_marker(error: &std::io::Error) -> String {
    serde_json::json!({"llmenv_log": "rotation_failed", "error": error.to_string()}).to_string()
}

/// The path of rotation `n` of `path`, such as `session-log.jsonl.1`.
pub(crate) fn rotation_path(path: &Path, n: u32) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{n}"));
    PathBuf::from(name)
}

/// Treat a file that is already gone as done. Any other failure is returned.
fn ignore_missing(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    use crate::session_log::prune::is_rotation_of;

    fn write_bytes(path: &Path, len: u64) {
        std::fs::write(path, vec![b'x'; usize::try_from(len).unwrap()]).unwrap();
    }

    #[test]
    fn a_rotation_that_waits_on_the_lock_checks_the_length_again() {
        // Another process rotated while this one waited, so the active file is small again.
        // A second rotation would move that new file into generation 1 (#2831).
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-log.jsonl");
        std::fs::write(&path, "x".repeat(20)).unwrap();
        let held = rotation_lock(&path).unwrap();
        let waiter = {
            let path = path.clone();
            std::thread::spawn(move || rotate_if_full(&path, 10))
        };
        // Give the waiter time to pass its first length check and block on the lock.
        std::thread::sleep(std::time::Duration::from_millis(200));
        std::fs::rename(&path, rotation_path(&path, 1)).unwrap();
        std::fs::write(&path, "new").unwrap();
        drop(held);

        assert_eq!(waiter.join().unwrap().unwrap(), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!rotation_path(&path, 2).exists());
    }

    #[test]
    fn a_file_under_the_cap_is_not_rotated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-log.jsonl");
        write_bytes(&path, 9);
        assert_eq!(rotate_if_full(&path, 10).unwrap(), None);
        assert!(path.exists());
        assert!(!rotation_path(&path, 1).exists());
    }

    #[test]
    fn an_inspection_error_names_the_session_log_path() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("not-a-directory");
        write_bytes(&parent, 1);
        let path = parent.join("session-log.jsonl");

        let error = rotate_if_full(&path, 10).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("cannot inspect session log path")
        );
        assert!(error.to_string().contains(&path.display().to_string()));
    }

    #[test]
    fn a_file_at_the_cap_rotates_to_generation_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-log.jsonl");
        write_bytes(&path, 10);
        let rotated = rotate_if_full(&path, 10).unwrap();
        assert_eq!(rotated.as_deref(), Some("session-log.jsonl.1"));
        assert!(!path.exists(), "the active file must move away");
        assert_eq!(
            std::fs::metadata(rotation_path(&path, 1)).unwrap().len(),
            10
        );
    }

    #[test]
    fn rotations_keep_only_the_last_kept_generations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-log.jsonl");
        let rounds = KEPT_ROTATIONS + 2;
        for round in 0..rounds {
            // Each round writes a distinct size, so the generations can be told apart.
            write_bytes(&path, 10 + u64::from(round));
            rotate_if_full(&path, 10).unwrap();
        }
        for n in 1..=KEPT_ROTATIONS {
            assert!(
                rotation_path(&path, n).exists(),
                "generation {n} is missing"
            );
        }
        assert!(!rotation_path(&path, KEPT_ROTATIONS + 1).exists());
        // Generation 1 holds the newest rotated file, the last round's.
        let last = 10 + u64::from(rounds - 1);
        assert_eq!(
            std::fs::metadata(rotation_path(&path, 1)).unwrap().len(),
            last
        );
    }

    #[test]
    fn a_missing_active_file_is_not_a_rotation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-log.jsonl");
        assert_eq!(rotate_if_full(&path, 10).unwrap(), None);
    }

    #[test]
    fn the_rotation_marker_names_the_file_the_old_lines_moved_to() {
        let marker = rotation_marker("session-log.jsonl.1");
        let value: serde_json::Value = serde_json::from_str(&marker).unwrap();
        assert_eq!(value["llmenv_log"], "rotated");
        assert_eq!(value["rotated_to"], "session-log.jsonl.1");
    }

    #[test]
    fn the_rotation_marker_is_one_json_line_that_names_its_file() {
        use proptest::prelude::*;
        proptest!(|(name in "(?s).{0,40}")| {
            let marker = rotation_marker(&name);
            prop_assert!(!marker.contains('\n'), "marker spans lines: {marker}");
            let value: serde_json::Value = serde_json::from_str(&marker).unwrap();
            prop_assert_eq!(value["rotated_to"].as_str(), Some(name.as_str()));
        });
    }

    #[test]
    fn a_rotated_name_is_the_base_then_a_dot_then_digits() {
        use proptest::prelude::*;
        use std::ffi::OsStr;
        proptest!(|(digits in "[0-9]{1,6}", letter in "[a-z]{1,4}")| {
            let base = OsStr::new("session-log.jsonl");
            let rotated = format!("session-log.jsonl.{digits}");
            prop_assert!(is_rotation_of(OsStr::new(&rotated), base));
            let with_letters = format!("session-log.jsonl.{letter}{digits}");
            prop_assert!(!is_rotation_of(OsStr::new(&with_letters), base));
            let other_base = format!("other.jsonl.{digits}");
            prop_assert!(!is_rotation_of(OsStr::new(&other_base), base));
        });
    }

    #[test]
    fn the_rotation_lock_is_never_read_as_a_rotated_file() {
        use proptest::prelude::*;
        use std::ffi::OsStr;
        proptest!(|(base in "[a-z.-]{1,12}(\\.[0-9]{1,3})?")| {
            let lock = format!("{base}{LOCK_SUFFIX}");
            prop_assert!(!is_rotation_of(OsStr::new(&lock), OsStr::new(&base)));
        });
    }

    #[test]
    fn a_lock_held_past_the_wait_is_an_error_not_a_hang() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-log.jsonl");
        let _held = rotation_lock(&path).unwrap();
        let err = rotation_lock(&path).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock, "{err}");
    }
}
