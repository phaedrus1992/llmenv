//! What a failed record costs a queued job (#4338).

use std::path::Path;

use anyhow::Context as _;

use crate::hook_run::checkpoint::{self, Checkpoint};
use crate::hook_run::recall_breaker::Skipped;
use crate::session_log::Failure;

use super::state_failure;

/// What a failed record means for the drain loop.
pub(super) enum Settled {
    /// The job used its attempts and was removed. The drain goes on with the next job.
    Dropped,
    /// The job used its attempts, but its job file cannot be removed. The drain goes on.
    Stuck,
    /// The open write breaker skipped the call. The drain ends with no notice, because the breaker
    /// already told the agent, and the job keeps its attempts (#4338).
    Quiet,
}

/// Decide what a failed record costs the job. A skipped call and a slow server are not a failure
/// of the job, so the job keeps its attempts: a long outage must not drop a queued record (#4338).
/// Any other failure uses an attempt, and a job that fails three times is dropped, so one job that
/// can never succeed does not hold every later record. `Checkpoint::is_exhausted` holds the rule.
///
/// # Errors
/// The failure that stops the drain, with the queued event named. Also the failure to count an
/// attempt in the job file.
pub(super) fn settle_failure(
    path: &Path,
    checkpoint: &Checkpoint,
    failure: Failure,
    dropped: &mut checkpoint::DroppedJobs,
) -> Result<Settled, Failure> {
    use crate::hook_run::recall_breaker::write::{is_server_slow, is_transient};
    if failure
        .error
        .chain()
        .any(<dyn std::error::Error>::is::<Skipped>)
    {
        return Ok(Settled::Quiet);
    }
    let cause = format!("{:#}", failure.error);
    // A slow server holds the attempts of a fresh job. A job that waited past the grace period
    // counts one failed record in each hour, so it ends and does not stay in `started` (#4446).
    let now = checkpoint::now_secs();
    let aged = is_server_slow(&failure.error) && checkpoint.owes_aged_attempt(now);
    if aged {
        checkpoint::update(path, |c| c.started_at = now)
            .with_context(|| format!("after the queued record failed: {cause}"))
            .map_err(state_failure)?;
    }
    // A fault of the state folder or the config says nothing about the record, so it does not
    // use an attempt. The drain stops, and the job stays queued until the fault is fixed.
    let local = failure.notice == super::DRAIN_STATE_NOTICE;
    if ((!is_transient(&failure.error) && !local) || aged)
        && checkpoint::note_failure(path)
            .with_context(|| format!("after the queued record failed: {cause}"))
            .map_err(state_failure)?
    {
        // The drop notice spools to whichever project runs the next hook, so it carries a fixed
        // reason and the chain stays in the log (#3507).
        tracing::error!(error = %cause, "the queued record used all its attempts");
        let removed = dropped.drop_failed_job(
            path,
            checkpoint,
            &format!(
                "its record used all {} attempts",
                crate::hook_run::checkpoint::MAX_ATTEMPTS
            ),
        );
        return Ok(if removed {
            Settled::Dropped
        } else {
            Settled::Stuck
        });
    }
    if is_server_slow(&failure.error) {
        tracing::warn!(error = %cause, "the memory server is slow, so the queued record waits");
    }
    Err(Failure {
        notice: failure.notice,
        error: failure
            .error
            .context(format!("recording the queued event {}", path.display())),
    })
}
