//! Giving a resume attempt back to a job that did not run, or that a slow server stopped.

use std::path::Path;

/// Undo the attempt that a resume counted for a job that stopped on a held lock. The job did not
/// run, so it must not move toward the limit of attempts. A checkpoint that cannot be changed is
/// logged, and the job keeps the attempt.
pub(super) fn give_back_attempt(checkpoint: &Path) {
    give_back_to(checkpoint, 0);
}

/// [`give_back_attempt`] for a job that stopped on a slow server. The first run is attempt 1, and
/// no resume counted it, so the count never goes below 1 (#4338).
pub(crate) fn give_back_resume_attempt(checkpoint: &Path) {
    give_back_to(checkpoint, 1);
}

fn give_back_to(checkpoint: &Path, floor: u32) {
    // The holder of the lock can finish the job first. There is no attempt to give back then.
    if super::finished(checkpoint) {
        return;
    }
    let result = crate::hook_run::checkpoint::update(checkpoint, |cp| {
        cp.attempts = cp.attempts.saturating_sub(1).max(floor);
    });
    // The holder can finish the job between the check above and the change.
    if let Err(e) = result
        && !super::finished(checkpoint)
    {
        tracing::error!(
            "cannot give back the resume attempt of {}: {e:#}",
            checkpoint.display()
        );
    }
}
