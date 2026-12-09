//! Notices for the agent, carried by hook output. The list lives in `llmenv_util`, so the
//! task crate and the hook code share one list.

#[cfg(test)]
pub(crate) use llmenv_util::agent_notice::DETACHED_JOB_NOTICE;
#[cfg(test)]
pub(crate) use llmenv_util::agent_notice::forget_containing;
pub(crate) use llmenv_util::agent_notice::start_spool;
pub(crate) use llmenv_util::agent_notice::{
    Batch, current, mark_delivering, record, record_fixed_with_cause, record_job_notice_with_cause,
};

/// Log `notice` at error level, which the default filter shows, and add it for the agent. The
/// engine drops a hook's stderr, so the log alone reaches no one. A notice that the process raised
/// before is not logged again, so a check that runs on every pass logs once (#3226).
pub(crate) fn record_logged(notice: impl Into<String>) {
    let notice = notice.into();
    if record(notice.clone()) {
        tracing::error!("{notice}");
    } else {
        // The repeat is not an error line again, but it stays in the debug log.
        tracing::debug!("repeat of a notice: {notice}");
    }
}

/// Test helper: every part is in the notices of this process, and the notices name a fix.
#[cfg(test)]
pub(crate) fn assert_noticed(parts: &[&str]) {
    let notices = current().unwrap_or_default();
    for part in parts.iter().chain(&["Fix:"]) {
        assert!(notices.contains(part), "{part:?} is missing from {notices}");
    }
}

/// [`current`] after the notices that detached children spooled under the state folder are read
/// in, for the hook output (#3398). A state folder that cannot be found leaves the spool unread.
pub(crate) fn current_with_children() -> Option<String> {
    match crate::paths::state_dir() {
        Ok(state_dir) => llmenv_util::agent_notice::collect_spool(&state_dir),
        Err(e) => no_state_folder("the notices of detached jobs are not read", &e),
    }
    current()
}

/// Tell the agent that `skipped` did not happen because the state folder is missing or not
/// valid. The error says which.
pub(crate) fn no_state_folder(skipped: &str, error: &anyhow::Error) {
    let fix = "Fix: set HOME, or set LLMENV_STATE_DIR to a valid absolute path.";
    if llmenv_util::agent_notice::spool_active() {
        // A spooled notice is read by another project, so the cause stays in the log (#3507).
        record_fixed_with_cause(
            &format!(
                "llmenv: {skipped}, because the state folder is not usable. {fix} The cause is in \
                 the llmenv log."
            ),
            error,
        );
    } else {
        // A hook process shows its own notices to its own session, so the cause is safe here.
        record_logged(format!(
            "llmenv: {skipped}, because the state folder is not usable: {error:#}. {fix}"
        ));
    }
}

/// Record the top-level error of a detached child, so the next hook run shows it (#3398). Does
/// nothing in a process that does not spool, where `main` prints the error itself.
pub fn record_detached_job_failure(error: &anyhow::Error) {
    llmenv_util::agent_notice::record_detached_job_failure(error);
}
