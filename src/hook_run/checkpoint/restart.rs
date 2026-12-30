//! The restart of one stale checkpoint for `resume_pending`.

use std::path::Path;

use super::{Checkpoint, MAX_ATTEMPTS, describe, update};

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
    let Some(bumped) = bump_if_unfinished(path, checkpoint, now, failed) else {
        return false;
    };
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

/// Count one more try on the checkpoint at `path` and restart its clock, unless the job finished or is running. The job
/// holds its lock while it runs and removes its checkpoint before it lets go, so under the lock a
/// missing file means the job finished since the pass listed it, and a save would write the
/// finished job back for a later session to run again (#4232). A job that holds the lock is alive,
/// so it is left alone. The lock is released before the job starts, because the job takes it.
fn bump_if_unfinished(
    path: &Path,
    listed: &Checkpoint,
    now: u64,
    failed: &mut RestartFailures,
) -> Option<Checkpoint> {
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
    let lock = match job_lock::of_checkpoint(path, listed) {
        Ok(lock) => lock,
        Err(e) => {
            not_resumed(failed, "its lock has no place", &e);
            return None;
        }
    };
    let held = match job_lock::take(&lock, listed.kind) {
        Ok(Some(held)) => held,
        Ok(None) => {
            job_lock::note_busy(&lock, listed.kind);
            return None;
        }
        Err(e) => {
            not_resumed(failed, "its lock cannot be taken", &e);
            return None;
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
            return None;
        }
        Err(e) => {
            not_resumed(
                failed,
                "its checkpoint cannot be checked",
                &anyhow::Error::from(e),
            );
            return None;
        }
    }
    // The file can change between the listing and this lock, so the try is counted on the file
    // as it is now.
    let mut stored = None;
    let saved = update(path, |current| {
        current.attempts = current.attempts.saturating_add(1);
        current.started_at = now;
        stored = Some(current.clone());
    });
    drop(held);
    if let Err(e) = saved {
        not_resumed(failed, "its checkpoint cannot be saved", &e);
        return None;
    }
    stored
}
