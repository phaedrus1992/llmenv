//! One agent notice for a memory server outage in a session, and one when it ends (#4648).
//!
//! Each hook is a new process, so a flag file per session says that the agent already heard.

use std::path::{Path, PathBuf};

const DIR: &str = "recall_outage";
const STALE_DAYS: u64 = 7;

/// The flag of `session_id`, or `None` for an id that cannot be a file name.
fn flag(state_dir: &Path, session_id: &str) -> Option<PathBuf> {
    crate::paths::is_valid_short_name(session_id)
        .then(|| state_dir.join(DIR).join(format!("{session_id}.json")))
}

/// Tell the agent that recall fails, when this session has not heard it yet. `cause` is the first
/// error, or `None` when the open breaker skipped the calls.
pub(crate) fn failed(state_dir: &Path, session_id: &str, cause: Option<&str>) {
    let cause = cause.map_or_else(String::new, |cause| format!(" The first error: {cause}."));
    let notice = format!(
        "llmenv: the memory server fails or is slow, so memory recall is incomplete until it \
         answers again.{cause} Fix: run `llmenv doctor` to check the memory server."
    );
    let Some(flag) = flag(state_dir, session_id) else {
        crate::agent_notice::record_logged(notice);
        return;
    };
    if flag.exists() {
        tracing::warn!("{notice}");
        return;
    }
    crate::agent_notice::record_logged(notice);
    let dir = state_dir.join(DIR);
    let saved = crate::paths::create_dir_owner_only(&dir)
        .and_then(|()| crate::paths::write_owner_only_atomic_unsynced(&flag, b"{}"));
    if let Err(e) = saved {
        // Without the flag the next hook tells the agent again, which is the safe side.
        tracing::error!("cannot save the outage flag {}: {e}", flag.display());
    }
    crate::hook_run::session_state::prune_stale_json_files(&dir, STALE_DAYS);
}

/// Tell the agent that recall works again, when this session heard that it failed.
pub(crate) fn recovered(state_dir: &Path, session_id: &str) {
    let Some(flag) = flag(state_dir, session_id) else {
        return;
    };
    match std::fs::remove_file(&flag) {
        Ok(()) => {
            crate::agent_notice::record_logged("llmenv: the memory server answers again.");
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::error!("cannot remove the outage flag {}: {e}", flag.display()),
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    fn notices() -> String {
        crate::agent_notice::current().unwrap_or_default()
    }

    #[test]
    fn a_session_hears_one_failure_and_one_recovery() {
        let state = tempfile::tempdir().unwrap();

        recovered(state.path(), "s1");
        assert_eq!(notices(), "", "no failure, so no recovery");

        failed(state.path(), "s1", Some("503 first"));
        failed(state.path(), "s1", Some("503 second"));
        assert!(notices().contains("503 first"), "{}", notices());
        assert!(!notices().contains("503 second"), "{}", notices());

        recovered(state.path(), "s1");
        assert!(
            notices().contains("memory server answers again"),
            "{}",
            notices()
        );
        failed(state.path(), "s1", Some("503 third"));
        assert!(notices().contains("503 third"), "a new outage is told");
    }

    #[test]
    fn another_session_hears_the_outage_too() {
        let state = tempfile::tempdir().unwrap();
        failed(state.path(), "s1", Some("one"));
        failed(state.path(), "s2", Some("two"));
        assert!(notices().contains("two"), "{}", notices());
    }

    #[test]
    fn an_unsafe_session_id_is_told_and_writes_no_file() {
        let state = tempfile::tempdir().unwrap();
        failed(state.path(), "../x", None);
        assert!(notices().contains("memory server"), "{}", notices());
        assert!(!state.path().join(DIR).exists());
    }
}
