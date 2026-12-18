//! One drain run over the transcript queue (#4035, #4495).

use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};

use super::{
    JOB_FILE_STUCK_NOTICE, Settled, Stopped, pending_records, settle_failure, state_failure,
};
use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
use crate::hook_run::job_lock;
use crate::session_log::Failure;
use crate::session_log::detached::RecordPayload;

/// What one drain run did with the jobs it met.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Drained {
    /// Records the memory server accepted, and whose job file was removed.
    pub(super) recorded: usize,
    /// Jobs removed with no write: they cannot run, their payload cannot be read, or they used
    /// all their attempts.
    pub(super) removed: usize,
    /// Jobs left alone because a record process of the same job holds the lock.
    pub(super) held: usize,
    /// Jobs whose record the memory server accepted, but whose job file cannot be removed.
    pub(super) stuck: usize,
    /// The open write breaker ended the run.
    pub(super) paused: bool,
}

/// What one step of a run did.
enum Step {
    /// A job was settled with no record, so the run goes on.
    Next,
    /// A job was recorded.
    Recorded,
    /// The queue holds no job that this run has not met, or the write breaker is open.
    End,
}

/// A run in progress: the jobs it met, and the notices it owes.
struct Run<'a> {
    state_dir: &'a Path,
    record: &'a mut dyn FnMut(&Checkpoint, RecordPayload) -> Result<(), Failure>,
    seen: HashSet<PathBuf>,
    /// The jobs that this run removes give one notice when it ends, not one for each job (#4197).
    dropped: checkpoint::DroppedJobs,
    done: Drained,
}

/// Record the queued jobs in event order. It stops after `max` records, calls `progress` with the
/// running count after each record, and calls `pause` between two records.
///
/// # Errors
/// The first failure that the run cannot settle, with what the run did before it.
pub(super) fn drain_reporting(
    state_dir: &Path,
    max: usize,
    record: &mut dyn FnMut(&Checkpoint, RecordPayload) -> Result<(), Failure>,
    pause: &mut dyn FnMut(),
    progress: &mut dyn FnMut(usize),
) -> Result<Drained, Stopped> {
    let mut run = Run {
        state_dir,
        record,
        seen: HashSet::new(),
        dropped: checkpoint::DroppedJobs::new(),
        done: Drained::default(),
    };
    while run.done.recorded < max {
        match run.step() {
            Ok(Step::End) => break,
            Ok(Step::Next) => {}
            Ok(Step::Recorded) => {
                progress(run.done.recorded);
                if run.done.recorded < max {
                    pause();
                }
            }
            Err(failure) => {
                return Err(Stopped {
                    done: run.done,
                    failure,
                });
            }
        }
    }
    Ok(run.done)
}

impl Run<'_> {
    /// Settle the next job that this run has not met.
    fn step(&mut self) -> Result<Step, Failure> {
        // List again on each turn: an event that arrives while the drain runs is sent out by
        // this run, not left for the next one.
        let Some((path, checkpoint)) = pending_records(self.state_dir)
            .map_err(state_failure)?
            .into_iter()
            .find(|(path, _)| !self.seen.contains(path))
        else {
            return Ok(Step::End);
        };
        self.seen.insert(path.clone());
        if let Some(reason) = checkpoint::unrunnable_reason(&checkpoint) {
            self.dropped.drop_job(&path, &checkpoint, &reason);
            self.done.removed += 1;
            return Ok(Step::Next);
        }
        // A record child of this checkpoint can run now. It holds the same lock, so this drain
        // leaves the job to it (#4231).
        let Some(held) =
            job_lock::take_unfinished(&path, JobKind::SessionLogRecord).map_err(state_failure)?
        else {
            self.done.held += 1;
            return Ok(Step::Next);
        };
        self.send(&path, &checkpoint, held)
    }

    /// Record one job that this run holds the lock of.
    fn send(&mut self, path: &Path, checkpoint: &Checkpoint, held: File) -> Result<Step, Failure> {
        let payload = match serde_json::from_value::<RecordPayload>(checkpoint.inputs.clone()) {
            Ok(payload) => payload,
            Err(e) => {
                // A payload that does not parse cannot succeed on a retry. It is named and
                // removed, so it does not block the queue behind it.
                // The parse error can quote the queued text, so the reason is fixed and the error
                // goes to the log (#3507).
                tracing::error!(error = %e, "a queued record has a payload that cannot be read");
                self.dropped
                    .drop_failed_job(path, checkpoint, "its payload cannot be read");
                self.done.removed += 1;
                release(held, path);
                return Ok(Step::Next);
            }
        };
        if let Err(failure) = (self.record)(checkpoint, payload) {
            return match settle_failure(path, checkpoint, failure, &mut self.dropped)? {
                Settled::Dropped => {
                    self.done.removed += 1;
                    release(held, path);
                    Ok(Step::Next)
                }
                Settled::Quiet => {
                    self.done.paused = true;
                    Ok(Step::End)
                }
            };
        }
        if let Err(e) = checkpoint::complete(path) {
            // The record is safe. The job file stays, and the request id stops a second record.
            crate::agent_notice::record_fixed_with_cause(
                &format!("{JOB_FILE_STUCK_NOTICE} The file is {}.", path.display()),
                &e,
            );
            self.done.stuck += 1;
            return Ok(Step::Next);
        }
        release(held, path);
        self.done.recorded += 1;
        Ok(Step::Recorded)
    }
}

/// Free the lock of a settled job, and remove its lock file when the job file is gone.
fn release(held: File, path: &Path) {
    drop(held);
    job_lock::remove_if_finished(path);
}
