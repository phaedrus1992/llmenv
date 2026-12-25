//! Checkpoints that can never run again, because the working directory of the first run is gone
//! (#2912), and the age after which a slow server no longer holds a job's attempts (#4446).

use std::path::Path;

use super::{Checkpoint, complete};

/// Seconds that a slow memory server may hold a queued job without cost. After this age, a failed
/// record counts an attempt, so the job ends when its 3 attempts are used and does not sit in
/// `started` until the prune age (#4446).
const OUTAGE_GRACE_SECS: u64 = 86_400;

/// The least seconds between two counted attempts of an aged job. A laptop that returns from a
/// long absence makes several drain calls in a few minutes, and those must not use up the
/// attempts of a record that the server could take an hour later.
const AGED_ATTEMPT_SPACING_SECS: u64 = 3_600;

impl Checkpoint {
    /// Whether a failed record of this job counts an attempt although a slow server caused it: the
    /// job is older than [`OUTAGE_GRACE_SECS`], and its last counted attempt (or its start) is
    /// more than [`AGED_ATTEMPT_SPACING_SECS`] ago. A zero `created_at` means a file from a build
    /// that did not write it, so that job is not aged.
    pub(crate) fn owes_aged_attempt(&self, now: u64) -> bool {
        self.outlasted_outage_grace(now)
            && now.saturating_sub(self.started_at) > AGED_ATTEMPT_SPACING_SECS
    }

    /// Whether the job is older than [`OUTAGE_GRACE_SECS`].
    pub(crate) fn outlasted_outage_grace(&self, now: u64) -> bool {
        self.created_at != 0 && now.saturating_sub(self.created_at) > OUTAGE_GRACE_SECS
    }
}

/// Why `checkpoint` can never run again, or `None` when it can. A job runs in the working directory
/// of its first run, so a job whose directory is gone fails on every start and is never pruned,
/// because each failed start restores its file (#2912). A directory that cannot be read for another
/// reason is kept, because the cause can be temporary.
pub(crate) fn unrunnable_reason(checkpoint: &Checkpoint) -> Option<String> {
    if checkpoint.is_expired(super::now_secs()) {
        return Some(format!("it is older than {} days", super::PRUNE_DAYS));
    }
    let Some(cwd) = checkpoint.cwd.as_deref() else {
        return Some("it has no recorded working directory".to_string());
    };
    match std::fs::metadata(cwd) {
        Ok(meta) if meta.is_dir() => None,
        Ok(_) => Some(format!("its working directory {cwd} is not a directory")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Some(format!("its working directory {cwd} is gone"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => Some(format!(
            "a parent of its working directory {cwd} is not a directory"
        )),
        Err(e) => {
            // A read error can be temporary, so the job is kept.
            crate::agent_notice::record_logged(format!(
                "llmenv: cannot check the working directory {cwd} of a background job ({e}), so \
                 the job is kept. Fix: check the permissions of {cwd}, or remove the job's \
                 checkpoint file."
            ));
            None
        }
    }
}

/// The checkpoints that a pass deleted because they can never run, or could not delete. A pass
/// gives one notice for each kind when the value is dropped, with the count and the first reason,
/// instead of one notice for each job (#4197). The log keeps every job.
pub(crate) struct DroppedJobs {
    removed: crate::agent_notice::Batch,
    failed: crate::agent_notice::Batch,
    stuck: crate::agent_notice::Batch,
}

impl DroppedJobs {
    pub(crate) fn new() -> Self {
        Self {
            removed: crate::agent_notice::Batch::new(super::describe::removed_notice),
            failed: crate::agent_notice::Batch::new(super::describe::failed_notice),
            stuck: crate::agent_notice::Batch::new(super::describe::stuck_notice),
        }
    }

    /// Delete a checkpoint that can never run, and count it for the notice of the pass. The
    /// reason is a fixed text, so the notice holds no error chain (#3507). Returns whether the
    /// file was removed.
    #[must_use]
    pub(crate) fn drop_job(&mut self, path: &Path, checkpoint: &Checkpoint, reason: &str) -> bool {
        self.drop_into(path, checkpoint, reason, false)
    }

    /// [`Self::drop_job`] under the job lock. A job that a child holds stays. The notice of this
    /// value reports the removal, so the caller keeps no count. A consolidation job whose folder is
    /// gone gives a different lock name than its child took (#4699).
    pub(crate) fn drop_unless_held(&mut self, path: &Path, checkpoint: &Checkpoint, reason: &str) {
        use crate::hook_run::job_lock;
        let lock = match job_lock::of_checkpoint(path, checkpoint) {
            Ok(lock) => lock,
            Err(e) => {
                tracing::error!("job {} stays, its lock has no place: {e:#}", path.display());
                return;
            }
        };
        let _held = match job_lock::take(&lock, checkpoint.kind) {
            Ok(Some(held)) => Some(held),
            Ok(None) => return job_lock::note_busy(&lock, checkpoint.kind),
            Err(_) if job_lock::no_holder(&lock) => None,
            Err(e) => {
                tracing::error!(
                    "job {} stays, its lock cannot be taken: {e:#}",
                    path.display()
                );
                // One fixed text, so a pass with many such jobs gives one notice (#3507).
                crate::agent_notice::record_logged(
                    "llmenv: a background job stays, because its lock cannot be taken. Fix: run \
                     `llmenv doctor` to check the state folder. The llmenv log names the job.",
                );
                return;
            }
        };
        // A child can finish the job between the listing and the lock.
        if job_lock::finished(path) {
            return job_lock::remove_if_finished(path);
        }
        let _removed = self.drop_job(path, checkpoint, reason);
    }

    /// [`Self::drop_job`] for a job that ran and failed until it used its attempts. Its work is
    /// lost, so its notice names a fix (#4217).
    #[must_use]
    pub(crate) fn drop_failed_job(
        &mut self,
        path: &Path,
        checkpoint: &Checkpoint,
        reason: &str,
    ) -> bool {
        self.drop_into(path, checkpoint, reason, true)
    }

    fn drop_into(
        &mut self,
        path: &Path,
        checkpoint: &Checkpoint,
        reason: &str,
        failed: bool,
    ) -> bool {
        let job = path
            .file_name()
            .map_or_else(|| checkpoint.kind.as_str().into(), |n| n.to_string_lossy());
        let example = format!("{job}, because {reason}");
        match complete(path) {
            Ok(()) => {
                let batch = if failed {
                    &mut self.failed
                } else {
                    &mut self.removed
                };
                batch.add(
                    format!("removed the unfinished background job {job}, because {reason}"),
                    example,
                );
                true
            }
            Err(e) => {
                self.stuck.add(
                    format!(
                        "the background job {job} cannot run again, because {reason}, but its \
                         checkpoint could not be removed: {e:#}"
                    ),
                    example,
                );
                false
            }
        }
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod notice_tests {
    use super::*;
    use crate::hook_run::checkpoint::JobKind;

    /// A working directory with a NUL byte makes `metadata` fail with an error that is neither
    /// "not found" nor "not a directory". The job is kept, and the agent is told why (#3217).
    #[test]
    fn unreadable_working_directory_is_recorded_for_the_agent() {
        let mut checkpoint = Checkpoint::new(JobKind::CbmIndex, serde_json::json!({}), None);
        checkpoint.cwd = Some("/llmenv-3217-cwd\0/x".to_string());
        assert_eq!(unrunnable_reason(&checkpoint), None);
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains("llmenv-3217-cwd"), "{notices}");
        assert!(notices.contains("Fix:"), "{notices}");
    }

    /// A checkpoint that cannot be deleted is named for the agent with its fix. A directory at
    /// the checkpoint path makes `remove_file` fail for a real reason.
    #[test]
    fn failed_unrunnable_removal_is_recorded_for_the_agent() {
        let dir = tempfile::tempdir().expect("test");
        let path = dir.path().join("job-3217-stuck.json");
        std::fs::create_dir(&path).expect("test");
        let checkpoint = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
        {
            let mut dropped = DroppedJobs::new();
            assert!(!dropped.drop_job(&path, &checkpoint, "its working directory is gone"));
        }
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains("job-3217-stuck"), "{notices}");
        assert!(notices.contains("Fix:"), "{notices}");
    }

    /// A removed checkpoint still states a fix, because every notice ends with one.
    #[test]
    fn removed_unrunnable_job_notice_ends_with_a_fix() {
        let dir = tempfile::tempdir().expect("test");
        let path = dir.path().join("job-3217-removed.json");
        std::fs::write(&path, b"{}").expect("test");
        let checkpoint = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
        {
            let mut dropped = DroppedJobs::new();
            assert!(dropped.drop_job(&path, &checkpoint, "its working directory is gone"));
        }
        assert!(!path.exists());
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains("job-3217-removed"), "{notices}");
        assert!(notices.contains("Fix: none is needed"), "{notices}");
    }

    /// #4217: a job that failed until it used its attempts lost its work, so its notice names a fix.
    /// A job whose folder is gone needs none.
    #[test]
    fn a_failed_job_notice_names_a_fix_and_a_gone_folder_notice_does_not() {
        let dir = tempfile::tempdir().expect("test");
        let path = dir.path().join("job-4217-failed.json");
        std::fs::write(&path, b"{}").expect("test");
        let checkpoint = Checkpoint::new(JobKind::SessionLogRecord, serde_json::json!({}), None);
        {
            let mut dropped = DroppedJobs::new();
            assert!(dropped.drop_failed_job(&path, &checkpoint, "its record failed three times"));
        }
        assert!(!path.exists());
        let notices = crate::agent_notice::current().unwrap_or_default();
        let ours: Vec<&str> = notices
            .lines()
            .filter(|line| line.contains("job-4217-failed"))
            .collect();
        assert_eq!(ours.len(), 1, "{notices}");
        assert!(ours[0].contains("check the memory server"), "{}", ours[0]);
        assert!(ours[0].contains("work is lost"), "{}", ours[0]);
        assert!(!ours[0].contains("none is needed"), "{}", ours[0]);
    }

    /// #4197: several jobs that cannot run give one notice with the count and the first reason.
    /// Each job stays in the log.
    #[test]
    fn several_removed_jobs_give_one_notice() {
        let dir = tempfile::tempdir().expect("test");
        crate::agent_notice::forget_containing("job-4197-batch-");
        {
            let mut dropped = DroppedJobs::new();
            for n in 0..4 {
                let path = dir.path().join(format!("job-4197-batch-{n}.json"));
                std::fs::write(&path, b"{}").expect("test");
                let checkpoint = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
                assert!(dropped.drop_job(&path, &checkpoint, "its working directory is gone"));
            }
        }
        let notices = crate::agent_notice::current().unwrap_or_default();
        let ours: Vec<&str> = notices
            .lines()
            .filter(|line| line.contains("job-4197-batch-"))
            .collect();
        assert_eq!(ours.len(), 1, "{notices}");
        assert!(
            ours[0].contains("removed 4 unfinished background jobs"),
            "{}",
            ours[0]
        );
        assert!(
            ours[0].contains("job-4197-batch-0"),
            "the first is the example: {}",
            ours[0]
        );
        assert!(!ours[0].contains("job-4197-batch-3"), "{}", ours[0]);
    }
}
