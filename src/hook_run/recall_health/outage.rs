//! One agent notice for a memory server outage in a session, and one when it ends (#4648).
//!
//! Each hook is a new process, so a flag file per session says that the agent already heard.

use std::path::{Path, PathBuf};

const DIR: &str = "recall_outage";
const STALE_DAYS: u64 = 7;

/// The flag while the outage that the agent heard goes on.
const DOWN: &[u8] = b"\"down\"";
/// The flag after the recovery. The agent then heard both notices of its session.
const OVER: &[u8] = b"\"over\"";

/// The flag of one agent of `session_id`, or `None` for a session id that cannot be a file name.
/// A subagent has its own flag, because its notice reaches its own context only.
fn flag(state_dir: &Path, session_id: &str, agent: &str) -> Option<PathBuf> {
    let agent = crate::hook_run::session_ledger::hash_prefix(agent.as_bytes());
    crate::paths::is_valid_short_name(session_id).then(|| {
        state_dir
            .join(DIR)
            .join(format!("{session_id}-{agent}.json"))
    })
}

/// Tell the agent that recall fails or is slow, one time in a session. `cause` is the first
/// error, or `None` when no call gave one.
pub(crate) fn failed(state_dir: &Path, session_id: &str, agent: &str, cause: Option<&str>) {
    let cause = cause.map_or_else(String::new, |cause| format!(" The first error: {cause}."));
    let notice = format!(
        "llmenv: the memory server fails or is slow, so memory recall is incomplete until it \
         answers again.{cause} Fix: run `llmenv doctor` to check the memory server."
    );
    let Some(flag) = flag(state_dir, session_id, agent) else {
        crate::agent_notice::record_logged(notice);
        return;
    };
    if flag.exists() {
        tracing::warn!("{notice}");
        return;
    }
    crate::agent_notice::record_logged(notice);
    save(state_dir, &flag, DOWN);
}

/// Tell the agent that the server is slow, one time in a session. It has a flag of its own, so a
/// slow turn does not use up the notice of a later failure.
pub(crate) fn slow(state_dir: &Path, session_id: &str, agent: &str) {
    let notice = "llmenv: the memory server is slow, so some memory recalls are skipped. Fix: run \
                  `llmenv doctor` to check the memory server.";
    let Some(flag) = flag(state_dir, session_id, agent) else {
        crate::agent_notice::record_logged(notice);
        return;
    };
    let flag = flag.with_extension("slow.json");
    if flag.exists() {
        tracing::warn!("{notice}");
        return;
    }
    crate::agent_notice::record_logged(notice);
    save(state_dir, &flag, DOWN);
}

fn save(state_dir: &Path, flag: &Path, state: &[u8]) {
    let dir = state_dir.join(DIR);
    let saved = crate::paths::create_dir_owner_only(&dir)
        .and_then(|()| crate::paths::write_owner_only_atomic_unsynced(flag, state));
    if let Err(e) = saved {
        // Without the flag the next hook tells the agent again, which is the safe side.
        tracing::error!("cannot save the outage flag {}: {e}", flag.display());
    }
    crate::hook_run::session_state::prune_stale_json_files(&dir, STALE_DAYS);
}

/// Tell the agent that recall works again, when it heard that it failed.
pub(crate) fn recovered(state_dir: &Path, session_id: &str, agent: &str) {
    let Some(flag) = flag(state_dir, session_id, agent) else {
        return;
    };
    match crate::paths::bounded::state_text_io(&flag) {
        Ok(text) if text.as_bytes() == DOWN => {}
        Ok(_) => return,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            tracing::error!("cannot read the outage flag {}: {e}", flag.display());
            return;
        }
    }
    if let Err(e) = crate::paths::write_owner_only_atomic_unsynced(&flag, OVER) {
        tracing::error!("cannot save the outage flag {}: {e}", flag.display());
    }
    crate::agent_notice::record_logged(
        "llmenv: the memory server answers again. This session gets no later outage notice, so \
         run `llmenv doctor` when recall seems incomplete.",
    );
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

        recovered(state.path(), "s1", "main");
        assert_eq!(notices(), "", "no failure, so no recovery");

        failed(state.path(), "s1", "main", Some("503 first"));
        failed(state.path(), "s1", "main", Some("503 second"));
        assert!(notices().contains("503 first"), "{}", notices());
        assert!(!notices().contains("503 second"), "{}", notices());

        recovered(state.path(), "s1", "main");
        assert!(
            notices().contains("memory server answers again"),
            "{}",
            notices()
        );
        failed(state.path(), "s1", "main", Some("503 third"));
        assert!(!notices().contains("503 third"), "one time in a session");
        failed(state.path(), "s1", "sub", Some("503 fourth"));
        assert!(notices().contains("503 fourth"), "a subagent hears it too");
    }

    #[test]
    fn a_recovery_that_was_told_is_not_told_again() {
        let state = tempfile::tempdir().unwrap();
        let flag = flag(state.path(), "s1", "main").unwrap();
        std::fs::create_dir_all(flag.parent().unwrap()).unwrap();
        std::fs::write(&flag, OVER).unwrap();

        recovered(state.path(), "s1", "main");

        assert!(!notices().contains("answers again"), "{}", notices());
    }

    #[test]
    fn another_session_hears_the_outage_too() {
        let state = tempfile::tempdir().unwrap();
        failed(state.path(), "s1", "main", Some("one"));
        failed(state.path(), "s2", "main", Some("two"));
        assert!(notices().contains("two"), "{}", notices());
    }

    #[test]
    fn an_unsafe_session_id_is_told_and_writes_no_file() {
        let state = tempfile::tempdir().unwrap();
        failed(state.path(), "../x", "main", None);
        assert!(notices().contains("memory server"), "{}", notices());
        assert!(!state.path().join(DIR).exists());
    }
}
