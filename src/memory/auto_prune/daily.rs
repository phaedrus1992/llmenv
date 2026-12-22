//! Limits the `auto_prune` pass to one run each day for a project.
//!
//! `llmenv export` runs at each shell prompt, and a prune reads every topic of the project, so a
//! pass at each prompt would slow the shell.

use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// The folder of the stamp files, in the state folder.
const DIR: &str = "auto-prune";
const DAY_SECS: i64 = 24 * 60 * 60;

fn stamp_path(state_dir: &Path, project: &str) -> PathBuf {
    let id = crate::hook_run::idempotency::request_id(&[project]);
    state_dir.join(DIR).join(id)
}

/// Whether a pass is due for `project` at `now` (Unix seconds). When it is, the time is saved
/// first, so a server that fails is tried again on the next day and not at the next prompt.
///
/// # Errors
/// The stamp file cannot be read or written.
pub(super) fn claim(state_dir: &Path, project: &str, now: i64) -> anyhow::Result<bool> {
    let path = stamp_path(state_dir, project);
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
        let due = |project: &str, now: i64| claim(state.path(), project, now).unwrap();
        assert!(due("p", NOW));
        assert!(!due("p", NOW + 1));
        assert!(!due("p", NOW + DAY_SECS - 1));
        assert!(due("q", NOW + 1), "another project has its own stamp");
        assert!(due("p", NOW + DAY_SECS + 1));
        assert!(!due("p", NOW + DAY_SECS + 2));
    }

    #[test]
    fn a_damaged_stamp_is_repaired() {
        let state = tempfile::tempdir().unwrap();
        assert!(claim(state.path(), "p", NOW).unwrap());
        std::fs::write(stamp_path(state.path(), "p"), "x").unwrap();
        assert!(claim(state.path(), "p", NOW).unwrap());
        assert!(!claim(state.path(), "p", NOW).unwrap());
    }

    #[test]
    fn a_stamp_that_cannot_be_written_is_an_error() {
        let state = tempfile::tempdir().unwrap();
        std::fs::write(state.path().join(DIR), "a file, not a folder").unwrap();
        assert!(claim(state.path(), "p", NOW).is_err());
    }
}
