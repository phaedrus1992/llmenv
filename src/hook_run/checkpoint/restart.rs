//! The restart of one stale checkpoint for `resume_pending`.

use std::path::Path;

use super::{Checkpoint, MAX_ATTEMPTS, describe, load, save};

/// The jobs that could not be resumed, in two batches that each give one notice (#4197).
pub(super) struct RestartFailures {
    not_saved: crate::agent_notice::Batch,
    not_started: crate::agent_notice::Batch,
}

impl RestartFailures {
    pub(super) fn new() -> Self {
        Self {
            not_saved: crate::agent_notice::Batch::new(describe::not_saved_notice),
            not_started: crate::agent_notice::Batch::new(describe::not_started_notice),
        }
    }
}

/// Save the bumped checkpoint and start the job. A failed start keeps the bumped count: a restore
/// would also reset the age of the file, so a start that always fails would run at every session
/// start, never reach [`MAX_ATTEMPTS`], and never be pruned (#2912, #2720). A failure is counted in
/// `failed`, which gives one notice for the pass.
pub(super) fn restart(
    path: &Path,
    checkpoint: &Checkpoint,
    now: u64,
    spawn: &mut impl FnMut(&Checkpoint, &Path) -> anyhow::Result<()>,
    failed: &mut RestartFailures,
) -> bool {
    let mut bumped = checkpoint.clone();
    bumped.attempts += 1;
    bumped.started_at = now;
    if !save_if_unfinished(path, &bumped, failed) {
        return false;
    }
    if let Err(e) = spawn(&bumped, path) {
        failed.not_started.add(
            format!(
                "background job {} not resumed (attempt {}/{MAX_ATTEMPTS}): {e:#}",
                path.display(),
                bumped.attempts
            ),
            path.display().to_string(),
        );
        return false;
    }
    true
}

/// Save `bumped` over the checkpoint at `path`, unless the job finished or is running. The job
/// holds its lock while it runs and removes its checkpoint before it lets go, so under the lock a
/// missing file means the job finished since the pass listed it, and a save would write the
/// finished job back for a later session to run again (#4232). A job that holds the lock is alive,
/// so it is left alone. The lock is released before the job starts, because the job takes it.
fn save_if_unfinished(path: &Path, bumped: &Checkpoint, failed: &mut RestartFailures) -> bool {
    use crate::hook_run::job_lock;
    let not_resumed = |failed: &mut RestartFailures, what: &str, e: &anyhow::Error| {
        failed.not_saved.add(
            format!(
                "background job {} not resumed, {what}: {e:#}",
                path.display()
            ),
            path.display().to_string(),
        );
    };
    let lock = match job_lock::of_checkpoint(path, bumped) {
        Ok(lock) => lock,
        Err(e) => {
            not_resumed(failed, "its lock has no place", &e);
            return false;
        }
    };
    let held = match job_lock::take(&lock, bumped.kind) {
        Ok(Some(held)) => held,
        Ok(None) => {
            job_lock::note_busy(&lock, bumped.kind);
            return false;
        }
        Err(e) => {
            not_resumed(failed, "its lock cannot be taken", &e);
            return false;
        }
    };
    match path.try_exists() {
        Ok(true) => {}
        Ok(false) => {
            tracing::info!(checkpoint = %path.display(), "the job finished while the resume ran");
            // The job removed its lock file with its checkpoint, and the lock above made it again.
            if lock == job_lock::beside(path) {
                job_lock::remove_if_finished(path);
            }
            drop(held);
            return false;
        }
        Err(e) => {
            not_resumed(
                failed,
                "its checkpoint cannot be checked",
                &anyhow::Error::from(e),
            );
            return false;
        }
    }
    // The job can change its file between the listing and this lock, so the new try goes onto
    // the file as it is now.
    let saved = load(path).and_then(|mut current| {
        current.attempts = bumped.attempts;
        current.started_at = bumped.started_at;
        save(path, &current)
    });
    drop(held);
    if let Err(e) = saved {
        not_resumed(failed, "its checkpoint cannot be saved", &e);
        return false;
    }
    true
}
