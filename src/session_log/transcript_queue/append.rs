//! The hook side of the queue: append one line under the folder lock.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context as _;

use super::line::Line;
use super::{QUEUE_EXTENSION, folder, lock_path};
use crate::hook_run::checkpoint::run_tag;

/// A hook waits this long for the lock. After that the queue counts as one that cannot be
/// written.
const LOCK_WAIT: Duration = Duration::from_secs(1);
const LOCK_RETRY: Duration = Duration::from_millis(5);
/// About nine days of events at the rate that the design measured.
pub(crate) const MAX_QUEUE_BYTES: u64 = 1024 * 1024 * 1024;

/// What an append did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Appended {
    Written,
    /// The queue folder is full, so a tool event is dropped.
    Full,
}

/// Append `line` to the queue file `stem`. `limit` is the size at which tool events are dropped.
///
/// # Errors
/// The folder, the lock, or the file cannot be made, locked, or written.
pub(crate) fn append(
    state_dir: &Path,
    stem: &str,
    line: Line,
    limit: u64,
) -> anyhow::Result<Appended> {
    let dir = folder(state_dir);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .with_context(|| format!("cannot create {}", dir.display()))?;
    let is_tool = line.event.role == "tool";
    let mut text = line.encode().context("cannot serialize the event")?;
    let _lock = lock_folder(state_dir, LOCK_WAIT)?;
    if is_tool && folder_bytes(&dir) >= limit {
        return Ok(Appended::Full);
    }
    let path = dir.join(format!("{stem}.{QUEUE_EXTENSION}"));
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    let len = file.metadata().context("cannot read the queue file")?.len();
    text.push('\n');
    if len == 0 {
        // The first line is the queue id, so a cursor of an older file is not used on this one.
        text.insert_str(0, &format!("{}\n", run_tag()));
    } else if last_byte(&mut file)? != b'\n' {
        // A crash left a cut line. The new event starts on a line of its own.
        text.insert(0, '\n');
    }
    file.write_all(text.as_bytes())
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(Appended::Written)
}

fn last_byte(file: &mut File) -> anyhow::Result<u8> {
    let mut byte = [0u8];
    file.seek(SeekFrom::End(-1))
        .and_then(|_| file.read_exact(&mut byte))
        .context("cannot read the end of the queue file")?;
    Ok(byte[0])
}

/// The lock that the appends and the delete of a sent file share.
///
/// # Errors
/// The lock file cannot be opened, or another process holds it for all of `wait`.
pub(crate) fn lock_folder(state_dir: &Path, wait: Duration) -> anyhow::Result<File> {
    let path = lock_path(state_dir);
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < wait => {
                std::thread::sleep(LOCK_RETRY);
            }
            Err(e) => anyhow::bail!("cannot lock {}: {e}", path.display()),
        }
    }
    // The age prune of the state folder must not remove a lock in use.
    if let Err(e) = file.set_modified(SystemTime::now()) {
        tracing::debug!("cannot set the age of {}: {e}", path.display());
    }
    Ok(file)
}

fn folder_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::session_log::transcript_queue::line::tests::line;

    fn read(state: &Path) -> Vec<String> {
        let path = folder(state).join("s-k.jsonl");
        let text = std::fs::read_to_string(path).unwrap();
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn the_first_append_writes_a_queue_id_and_an_owner_only_file() {
        let state = tempfile::tempdir().unwrap();
        for content in ["one", "two"] {
            append(state.path(), "s-k", line(content), MAX_QUEUE_BYTES).unwrap();
        }
        let lines = read(state.path());
        assert_eq!(lines.len(), 3);
        assert!(serde_json::from_str::<Line>(&lines[0]).is_err());
        assert_eq!(
            serde_json::from_str::<Line>(&lines[2]).unwrap(),
            line("two")
        );
        let mode = |p: std::path::PathBuf| std::fs::metadata(p).unwrap().permissions().mode();
        assert_eq!(mode(folder(state.path())) & 0o777, 0o700);
        assert_eq!(mode(folder(state.path()).join("s-k.jsonl")) & 0o777, 0o600);
    }

    #[test]
    fn an_append_after_a_cut_line_starts_on_a_new_line() {
        let state = tempfile::tempdir().unwrap();
        append(state.path(), "s-k", line("one"), MAX_QUEUE_BYTES).unwrap();
        let path = folder(state.path()).join("s-k.jsonl");
        let mut file = OpenOptions::new().append(true).open(path).unwrap();
        file.write_all(b"{\"cut").unwrap();
        append(state.path(), "s-k", line("two"), MAX_QUEUE_BYTES).unwrap();
        let lines = read(state.path());
        assert_eq!(
            serde_json::from_str::<Line>(&lines[3]).unwrap(),
            line("two")
        );
    }

    #[test]
    fn parallel_appends_keep_each_line_whole() {
        let state = tempfile::tempdir().unwrap();
        std::thread::scope(|s| {
            for n in 0..20 {
                let path = state.path();
                s.spawn(move || {
                    let content = n.to_string().repeat(3000);
                    append(path, "s-k", line(&content), MAX_QUEUE_BYTES).unwrap();
                });
            }
        });
        let lines = read(state.path());
        assert_eq!(lines.len(), 21);
        assert!(
            lines[1..]
                .iter()
                .all(|l| serde_json::from_str::<Line>(l).is_ok())
        );
    }

    #[test]
    fn a_full_queue_drops_tool_events_only() {
        let state = tempfile::tempdir().unwrap();
        append(state.path(), "s-k", line("one"), MAX_QUEUE_BYTES).unwrap();
        assert_eq!(
            append(state.path(), "s-k", line("two"), 1).unwrap(),
            Appended::Full
        );
        let mut prompt = line("prompt");
        prompt.event.role = "user".to_string();
        assert_eq!(
            append(state.path(), "s-k", prompt, 1).unwrap(),
            Appended::Written
        );
        assert_eq!(read(state.path()).len(), 3);
    }

    #[test]
    fn a_busy_lock_fails_after_the_wait() {
        let state = tempfile::tempdir().unwrap();
        let _held = lock_folder(state.path(), LOCK_WAIT).unwrap();
        let err = lock_folder(state.path(), Duration::from_millis(20)).unwrap_err();
        assert!(err.to_string().contains("cannot lock"), "{err}");
    }
}
