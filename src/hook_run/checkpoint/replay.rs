//! Replay the background jobs that used all their attempts (#4266).

use std::path::{Path, PathBuf};

use super::{Entry, MAX_ATTEMPTS, dir, list, update};
use crate::hook_run::session_state::lock_state_file;

/// What a replay did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ReplayReport {
    /// The jobs whose attempt count is back at zero. The next session starts resume them.
    pub(crate) reset: usize,
    /// The checkpoints that could not be saved, each with the cause.
    pub(crate) failed: Vec<(PathBuf, String)>,
}

/// Set the attempt count of every resumable job that gave up back to zero. A session start then
/// resumes the job as a new job, up to [`MAX_ATTEMPTS`] runs, and the new write of the file
/// restarts its prune age. A job that is still under its limit is left alone.
///
/// # Errors
/// A session start holds the resume lock, so the reset would race with it. Run the replay again.
pub(crate) fn replay_gave_up(state_dir: &Path) -> anyhow::Result<ReplayReport> {
    let Some(_lock) = lock_state_file(&dir(state_dir), "resume", "checkpoint resume") else {
        anyhow::bail!(
            "a session start is resuming background jobs now, so llmenv cannot reset them. Fix: \
             run `llmenv doctor --replay-jobs` again in a minute"
        );
    };
    let mut report = ReplayReport::default();
    for entry in list(state_dir) {
        let Entry::Ready(path, checkpoint) = entry else {
            continue;
        };
        if !checkpoint.kind.resumable() || checkpoint.attempts < MAX_ATTEMPTS {
            continue;
        }
        match update(&path, |c| c.attempts = 0) {
            Ok(()) => report.reset += 1,
            Err(e) => report.failed.push((path, format!("{e:#}"))),
        }
    }
    Ok(report)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::hook_run::checkpoint::{Checkpoint, JobKind, load, write};

    fn job(state: &Path, attempts: u32, tag: &str) -> PathBuf {
        let mut c = Checkpoint::new(JobKind::IcmStore, serde_json::json!({ "tag": tag }), None);
        c.attempts = attempts;
        write(state, &c).unwrap().unwrap()
    }

    #[test]
    fn a_job_that_gave_up_gets_its_attempts_back_and_the_others_stay() {
        let state = tempfile::tempdir().unwrap();
        let gave_up = job(state.path(), MAX_ATTEMPTS, "a");
        let running = job(state.path(), MAX_ATTEMPTS - 1, "b");

        let report = replay_gave_up(state.path()).unwrap();

        assert_eq!(report.reset, 1);
        assert!(report.failed.is_empty());
        assert_eq!(load(&gave_up).unwrap().attempts, 0);
        assert_eq!(load(&running).unwrap().attempts, MAX_ATTEMPTS - 1);
    }

    #[test]
    fn an_empty_checkpoint_folder_resets_nothing() {
        let state = tempfile::tempdir().unwrap();
        assert_eq!(
            replay_gave_up(state.path()).unwrap(),
            ReplayReport::default()
        );
    }
}
