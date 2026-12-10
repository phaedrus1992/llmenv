//! Replay the background jobs that used all their attempts (#4266).

use std::path::{Path, PathBuf};

use super::{Entry, MAX_ATTEMPTS, dir, list, update};
use crate::hook_run::session_state::lock_state_file_why;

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
/// The resume lock cannot be taken: a session start holds it, or the checkpoint folder cannot be
/// used. The error names the cause.
pub(crate) fn replay_gave_up(state_dir: &Path) -> anyhow::Result<ReplayReport> {
    let _lock =
        lock_state_file_why(&dir(state_dir), "resume", "checkpoint resume").map_err(|why| {
            anyhow::anyhow!("cannot reset the background jobs: {why}. Fix: run the command again")
        })?;
    let mut report = ReplayReport::default();
    for entry in list(state_dir) {
        let (path, checkpoint) = match entry {
            Entry::Ready(path, checkpoint) => (path, checkpoint),
            // A file that cannot be read may hold a job that gave up, so it is a failure of the
            // replay and not a job to skip.
            Entry::Unreadable(path, reason) => {
                report.failed.push((path, reason));
                continue;
            }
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
    fn an_unreadable_checkpoint_is_a_failure_and_not_skipped() {
        let state = tempfile::tempdir().unwrap();
        let folder = dir(state.path());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("broken.json"), "{ not json").unwrap();

        let report = replay_gave_up(state.path()).unwrap();

        assert_eq!(report.reset, 0);
        assert_eq!(report.failed.len(), 1, "{report:?}");
    }

    #[test]
    fn a_busy_resume_lock_names_the_cause() {
        let state = tempfile::tempdir().unwrap();
        let _held = lock_state_file_why(&dir(state.path()), "resume", "checkpoint resume").unwrap();
        let err = replay_gave_up(state.path()).unwrap_err();
        assert!(
            format!("{err:#}").contains("cannot reset the background jobs"),
            "{err:#}"
        );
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
