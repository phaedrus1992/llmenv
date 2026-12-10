//! The checkpoint steps of a consolidation run, and its notice for the agent.

use crate::hook_run::checkpoint;

/// The notices of the steps that touch only the checkpoint file. None of them reaches the memory
/// server, so the fix names the state folder. Each holds no error text, because the spool is read
/// by whichever project runs the next hook, and the cause is in the log (#4217, #3507).
const CHECKPOINT_WRITE_NOTICE: &str = "llmenv: consolidation cannot update its checkpoint. Fix: check \
     that the state folder is writable. The cause is in the llmenv log.";
const SUMMARY_READ_NOTICE: &str = "llmenv: consolidation cannot read its saved summary, so the run \
     asks the model again. Fix: check that the state folder is readable, or remove the checkpoint \
     file. The cause is in the llmenv log.";
const CHECKPOINT_REMOVE_NOTICE: &str = "llmenv: consolidation cannot remove its finished \
     checkpoint. Fix: check that the state folder is writable. The cause is in the llmenv log.";
/// The notice for a run tag that cannot be read (#4217).
pub(super) const RUN_TAG_NOTICE: &str = "llmenv: consolidation cannot read its run tag, so a \
     repeated rule can be stored again. Fix: check that the state folder is readable. The cause is \
     in the llmenv log.";

/// Record the phase (and the model summary, once there is one) in the checkpoint. Fail-soft.
pub(super) fn note_phase(checkpoint: Option<&std::path::Path>, phase: &str, summary: Option<&str>) {
    let Some(path) = checkpoint else {
        return;
    };
    let result = checkpoint::update(path, |c| {
        c.phase = phase.to_string();
        if let Some(summary) = summary {
            c.inputs["summary"] = serde_json::json!(summary);
        }
    });
    if let Err(e) = result {
        record_fixed_with_cause(CHECKPOINT_WRITE_NOTICE, &e);
    }
}

/// The model summary a previous run saved, when this run resumes after the model step.
pub(super) fn saved_summary(checkpoint: Option<&std::path::Path>) -> Option<String> {
    let loaded = checkpoint::load(checkpoint?)
        .inspect_err(|e| record_fixed_with_cause(SUMMARY_READ_NOTICE, e))
        .ok()?;
    if loaded.phase != "summarized" {
        return None;
    }
    loaded.inputs["summary"].as_str().map(str::to_string)
}

/// Delete the checkpoint of a run with nothing left to retry. Fail-soft.
pub(super) fn settle(checkpoint: Option<&std::path::Path>) {
    if let Some(path) = checkpoint
        && let Err(e) = checkpoint::complete(path)
    {
        record_fixed_with_cause(CHECKPOINT_REMOVE_NOTICE, &e);
    }
}

/// Record a consolidation failure for the agent. The job runs as a detached child, so the
/// notice reaches the agent through the notice spool (#3398).
pub(super) fn notice(msg: &str) {
    crate::agent_notice::record_logged(format!(
        "llmenv: {msg}. Fix: run `llmenv doctor` to check the memory server and the consolidation \
         backend."
    ));
}

/// The notice for a recall call that failed. The error can quote project memory, so it is in the
/// log only (#4233).
pub(super) const RECALL_NOTICE: &str = "llmenv: consolidation could not recall the memories from the \
     memory server. Fix: run `llmenv doctor` to check the memory server. The cause is in the llmenv \
     log.";

/// The notice for a recall reply that is not a list of records (#4233).
pub(super) const RECALL_REPLY_NOTICE: &str = "llmenv: consolidation could not read the reply of the \
     memory server. Fix: upgrade icm to 0.11.5 or later, then run `llmenv doctor`. The cause is \
     in the llmenv log.";

/// The notice for a model call that failed. The error can quote a model reply, so it is in the
/// log only (#4233).
pub(super) const LLM_NOTICE: &str = "llmenv: consolidation could not get a reply from the model. \
     Fix: run `llmenv doctor` to check the consolidation backend. The cause is in the llmenv log.";

/// Record a fixed notice for a failure whose chain stays in the log (#4217).
pub(super) fn record_fixed_with_cause(text: &str, cause: &dyn std::fmt::Display) {
    crate::agent_notice::record_fixed_with_cause(text, cause);
}

/// [`notice`] for a message whose caller has its own fix. The caller passes the whole text, so
/// the default fix is never added to it (#3507).
pub(super) fn notice_with_fix(text: &str) {
    crate::agent_notice::record_logged(format!("llmenv: {text}"));
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    /// #4217: a step that only touches the checkpoint file names the state folder, not the memory
    /// server, and holds no part of the error.
    #[test]
    fn a_checkpoint_step_names_the_state_folder_and_holds_no_error_text() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("phase-4217-write.json");
        note_phase(Some(&missing), "summarized", None);
        let unreadable = dir.path().join("phase-4217-read.json");
        assert!(saved_summary(Some(&unreadable)).is_none());
        let stuck = dir.path().join("phase-4217-stuck");
        std::fs::create_dir_all(stuck.join("inner")).unwrap();
        settle(Some(&stuck));

        let notices = crate::agent_notice::current().unwrap_or_default();
        for part in [
            "cannot update its checkpoint",
            "cannot read its saved summary",
            "consolidation cannot remove its finished",
        ] {
            let found = notices.lines().find(|line| line.contains(part));
            assert!(found.is_some(), "no notice for {part}: {notices}");
            let line = found.unwrap();
            assert!(line.contains("state folder"), "{line}");
            assert!(!line.contains("memory server"), "{line}");
            for leak in ["phase-4217", "No such file", "os error", "Is a directory"] {
                assert!(
                    !line.contains(leak),
                    "no part of the error ({leak}): {line}"
                );
            }
        }
    }

    #[test]
    fn a_notice_gets_the_default_fix() {
        notice("consolidation: probe-3629a");
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(
            notices.contains("probe-3629a. Fix: run `llmenv doctor`"),
            "{notices}"
        );
    }

    #[test]
    fn a_notice_with_its_own_fix_gets_no_second_one() {
        notice_with_fix("consolidation: probe-3629b. Fix: check the model.");
        let notices = crate::agent_notice::current().unwrap_or_default();
        let line = notices
            .lines()
            .find(|line| line.contains("probe-3629b"))
            .unwrap_or_default();
        assert!(line.contains("Fix: check the model."), "{line}");
        assert_eq!(line.matches("Fix:").count(), 1, "{line}");
    }
}
