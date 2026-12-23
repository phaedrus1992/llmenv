//! Limits the `auto_prune` pass to one run each day for a project on one memory server. A changed
//! memory entry is due at once, so a user who follows a warning sees the result.
//!
//! `llmenv export` runs at each shell prompt, and a prune reads every topic of the project, so a
//! pass at each prompt would slow the shell.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

use crate::hook_run::session_state::try_lock_state_file;

/// The folder of the stamp files, in the state folder.
const DIR: &str = "auto-prune";
/// The lock that is held while a stamp is read and written.
const LOCK: &str = "claim";
const DAY_SECS: i64 = 24 * 60 * 60;

/// `key` holds the project, the server, and the memory entry.
fn stamp_path(state_dir: &Path, key: &[&str]) -> PathBuf {
    let id = crate::hook_run::idempotency::request_id(key);
    state_dir.join(DIR).join(id)
}

/// Whether a pass is due for `key` at `now` (Unix seconds). When it is, the time is saved
/// first, so a server that fails is tried again on the next day and not at the next prompt.
/// Two shells can start at the same moment, so only the one that gets the lock can claim.
///
/// # Errors
/// The stamp file or the lock file cannot be read or written.
pub(super) fn claim(state_dir: &Path, key: &[&str], now: i64) -> anyhow::Result<bool> {
    let lock = try_lock_state_file(&state_dir.join(DIR), LOCK, "auto_prune");
    let Some(_lock) = lock.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    let path = stamp_path(state_dir, key);
    let last = match crate::paths::bounded::state_text_io(&path) {
        // A stamp that is not a number counts as absent, and the write below repairs it.
        Ok(text) => text.trim().parse::<i64>().ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    if last.is_some_and(|last| crate::util::ttl::is_within(last, now, DAY_SECS)) {
        return Ok(false);
    }
    let write = || -> std::io::Result<()> {
        crate::paths::create_dir_owner_only(&state_dir.join(DIR))?;
        crate::paths::write_owner_only_atomic(&path, now.to_string().as_bytes())
    };
    write().with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    #[test]
    fn a_project_is_due_one_time_each_day() {
        let state = tempfile::tempdir().unwrap();
        let due = |project: &str, now: i64| claim(state.path(), &[project, "s"], now).unwrap();
        assert!(due("p", NOW));
        assert!(!due("p", NOW + 1));
        assert!(!due("p", NOW + DAY_SECS - 1));
        assert!(due("q", NOW + 1), "another project has its own stamp");
        assert!(due("p", NOW + DAY_SECS + 1));
        assert!(!due("p", NOW + DAY_SECS + 2));
        assert!(
            claim(state.path(), &["p", "other"], NOW + DAY_SECS + 2).unwrap(),
            "another server has its own stamp"
        );
    }

    #[test]
    fn a_claim_that_another_shell_makes_now_is_not_made_two_times() {
        let state = tempfile::tempdir().unwrap();
        let held = try_lock_state_file(&state.path().join(DIR), LOCK, "test").unwrap();
        assert!(held.is_some());
        assert!(!claim(state.path(), &["p", "s"], NOW).unwrap());
        drop(held);
        assert!(claim(state.path(), &["p", "s"], NOW).unwrap());
    }

    #[test]
    fn a_damaged_stamp_is_repaired() {
        let state = tempfile::tempdir().unwrap();
        assert!(claim(state.path(), &["p", "s"], NOW).unwrap());
        std::fs::write(stamp_path(state.path(), &["p", "s"]), "x").unwrap();
        assert!(claim(state.path(), &["p", "s"], NOW).unwrap());
        assert!(!claim(state.path(), &["p", "s"], NOW).unwrap());
    }

    #[test]
    fn a_stamp_that_cannot_be_read_is_an_error() {
        let state = tempfile::tempdir().unwrap();
        let path = stamp_path(state.path(), &["p", "s"]);
        std::fs::create_dir_all(path).unwrap();
        let err = claim(state.path(), &["p", "s"], NOW).unwrap_err();
        assert!(err.to_string().starts_with("cannot read"), "{err:#}");
    }

    #[test]
    fn a_stamp_that_cannot_be_written_is_an_error() {
        let state = tempfile::tempdir().unwrap();
        std::fs::write(state.path().join(DIR), "a file, not a folder").unwrap();
        assert!(claim(state.path(), &["p", "s"], NOW).is_err());
    }
}
