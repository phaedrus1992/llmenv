//! The pass that runs the jobs again that did not finish.

use super::*;

/// The least time between two runs that the sender starts for one job, in seconds.
const SENDER_WAIT: u64 = 3600;

const DRAINER_NOT_STARTED: &str = "llmenv: the queue drainer did not start, so the queued \
     session log records wait. Fix: run `llmenv drain`. The cause is in the llmenv log.";

/// Run every stale checkpoint again: bump its attempt count, restart its clock, and hand it to
/// `spawn`. A checkpoint at [`MAX_ATTEMPTS`] stays for doctor, a fresh one is left alone because
/// its child may still be running, a kind that is not resumable is skipped, and one that can never
/// run again is deleted with a notice. At most
/// [`MAX_RESUMED_PER_START`] jobs start. A lock keeps two sessions that start together from
/// running the same job twice. A failure to start uses up an attempt. Old files are pruned first. Returns the number
/// of jobs handed to `spawn`.
pub(crate) fn resume_pending(
    state_dir: &Path,
    now: u64,
    spawn: impl FnMut(&Checkpoint, &Path) -> anyhow::Result<()>,
) -> usize {
    resume(state_dir, now, None, spawn)
}

/// [`resume_pending`] for the memory store jobs only. The transcript sender calls it after each
/// run that reaches the server, so it gives no notice about the jobs that stay (#2804).
pub(crate) fn resume_saved_stores(
    state_dir: &Path,
    now: u64,
    spawn: impl FnMut(&Checkpoint, &Path) -> anyhow::Result<()>,
) -> usize {
    resume(state_dir, now, Some(JobKind::IcmStore), spawn)
}

fn resume(
    state_dir: &Path,
    now: u64,
    only: Option<JobKind>,
    mut spawn: impl FnMut(&Checkpoint, &Path) -> anyhow::Result<()>,
) -> usize {
    prune_stale_json_files(&dir(state_dir), PRUNE_DAYS);
    crate::hook_run::job_lock::prune(&dir(state_dir), PRUNE_DAYS);
    let Some(_lock) = lock_state_file(&dir(state_dir), "resume", "checkpoint resume") else {
        return 0;
    };
    let mut resumed = 0;
    let mut drain_started = false;
    let (mut gave_up, mut waiting) = (Vec::new(), 0);
    let mut dropped = DroppedJobs::new();
    let mut failed = RestartFailures::new();
    for entry in list(state_dir) {
        let Entry::Ready(path, checkpoint) = entry else {
            continue;
        };
        let wanted = only.is_none_or(|kind| checkpoint.kind == kind);
        if !wanted || !checkpoint.kind.resumable() || !checkpoint.is_stale(now) {
            continue;
        }
        // The sender runs often, so a job that ran already waits an hour for its next run.
        if only.is_some()
            && checkpoint.attempts > 0
            && now.saturating_sub(checkpoint.started_at) < SENDER_WAIT
        {
            continue;
        }
        if let Some(reason) = unrunnable_reason(&checkpoint) {
            // The notice of the pass reports the removal, so this caller keeps no count.
            dropped.drop_unless_held(&path, &checkpoint, &reason);
            continue;
        }
        if checkpoint.kind == JobKind::SessionLogRecord {
            // The transcript drainer owns these jobs: it paces them, counts their failures, and
            // keeps a job whose failure is a slow server, so a resume neither starts nor counts
            // them (#4338). One start serves the whole queue, and a second drainer exits at once
            // on the lock.
            if !drain_started {
                drain_started = spawn(&checkpoint, &path)
                    .inspect_err(|e| {
                        crate::agent_notice::record_fixed_with_cause(DRAINER_NOT_STARTED, e);
                    })
                    .is_ok();
            }
            continue;
        }
        if checkpoint.is_exhausted() {
            gave_up.push(checkpoint.kind);
            continue;
        }
        // The loop goes on after the cap, so a job that gave up later in the list is counted too.
        if resumed >= MAX_RESUMED_PER_START {
            waiting += 1;
            continue;
        }
        if restart(&path, &checkpoint, now, &mut spawn, &mut failed) {
            resumed += 1;
        }
    }
    if only.is_none() {
        record_unrun_notices(&gave_up, waiting, &dir(state_dir));
    }
    resumed + usize::from(drain_started)
}
