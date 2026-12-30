//! A detached job reports through the notice spool. When that folder cannot be written, the job
//! cannot say so, and a hook does it (#3634).

use std::path::Path;

use crate::hook_run::record_hash::hash_prefix;

/// Tell the agent that `spool` cannot be written: one time for each engine session when a marker
/// can be written in `state_dir`, and else at each call.
pub(crate) fn report_unwritable(state_dir: &Path, spool: &Path, session: Option<&str>) {
    let Err(e) = probe(spool) else {
        return;
    };
    let marker = state_dir.join(format!(
        "spool-unwritable-{}.notice",
        hash_prefix(session.unwrap_or_default().as_bytes())
    ));
    let made = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker);
    if made.is_err_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) {
        return;
    }
    super::record_logged(format!(
        "llmenv: background jobs cannot report a failure, because {} cannot be written: {e}. \
         Fix: make that path a folder that your user can write.",
        spool.display()
    ));
}

/// Create and remove one file in `spool`.
fn probe(spool: &Path) -> std::io::Result<()> {
    crate::paths::create_dir_owner_only(spool)?;
    let file = spool.join(format!("probe-{}", std::process::id()));
    std::fs::write(&file, b"")?;
    std::fs::remove_file(file)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn a_spool_that_cannot_be_written_gives_one_notice() {
        let state = tempfile::tempdir().unwrap();
        let spool = state.path().join("notice_spool");
        report_unwritable(state.path(), &spool, Some("s"));
        assert!(spool.is_dir());
        std::fs::remove_dir(&spool).unwrap();
        std::fs::write(&spool, "a file").unwrap();
        report_unwritable(state.path(), &spool, Some("s"));
        report_unwritable(state.path(), &spool, Some("s"));
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert_eq!(notices.matches("cannot report a failure").count(), 1);
    }
}
