//! One drain run over the transcript queue (#4035, #4495).

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};

use super::corrupt::{CorruptJobs, Tally};
use super::{
    JOB_FILE_STUCK_NOTICE, Settled, Stopped, pending_counted, settle_failure, state_failure,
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
    /// Jobs that belong in the removed count, but whose job file cannot be removed.
    pub(super) unremovable: usize,
    /// The job files that `stuck` and `unremovable` count.
    pub(super) left_behind: Vec<PathBuf>,
    /// Jobs left alone because a record process of the same job holds the lock.
    pub(super) held: usize,
    /// Jobs whose record the memory server accepted, but whose job file cannot be removed.
    pub(super) stuck: usize,
    /// Job files that cannot be read. `removed` counts every listing and step of the run, and
    /// `stuck` and `kept` count the steps since the last listing.
    pub(super) unreadable: Tally,
    /// The counts of the last listing of the run. A later listing counts the same files again, so
    /// the last count replaces the earlier ones.
    pub(super) listed: Tally,
    /// Jobs left in the queue because their lock file cannot be opened or checked. The run goes on
    /// with the jobs behind them.
    pub(super) lock_faults: usize,
    /// Jobs left in the queue because their job file cannot be checked.
    pub(super) unchecked: usize,
    /// The open write breaker ended the run.
    pub(super) paused: bool,
    /// How many times the run listed the queue folder. Only a test reads it.
    #[cfg(test)]
    pub(super) listings: usize,
}

impl Drained {
    /// Records that the memory server accepted, whether or not the job file could be removed. The
    /// cap, the pauses, and the progress lines count these writes.
    pub(super) fn written(&self) -> usize {
        self.recorded + self.stuck
    }
}

/// What one step of a run did.
enum Step {
    /// A job was settled with no record, so the run goes on.
    Next,
    /// A record was written.
    Recorded,
    /// The queue holds no job that this run has not met, or the write breaker is open.
    End,
}

/// A run in progress: the jobs it met, and the notices it owes.
struct Run<'a> {
    state_dir: &'a Path,
    record: &'a mut dyn FnMut(&Checkpoint, RecordPayload) -> Result<(), Failure>,
    /// The check for the job file after its lock was not taken. A test makes it fail.
    exists: fn(&Path) -> std::io::Result<bool>,
    /// The job files of the last listing that the run has not met, in event order. The run lists
    /// the folder again only when this is empty, so a queue of thousands is listed twice, not
    /// once for each job.
    queue: VecDeque<PathBuf>,
    seen: HashSet<PathBuf>,
    /// The jobs that this run removes give one notice when it ends, not one for each job (#4197).
    dropped: checkpoint::DroppedJobs,
    /// The job files that this run removed because their content is bad. They give one notice
    /// when the run ends, as the listing does.
    corrupt: CorruptJobs,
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
        exists: |path| path.try_exists(),
        queue: VecDeque::new(),
        seen: HashSet::new(),
        dropped: checkpoint::DroppedJobs::new(),
        corrupt: CorruptJobs::new(),
        done: Drained::default(),
    };
    while run.done.written() < max {
        match run.step() {
            Ok(Step::End) => break,
            Ok(Step::Next) => {}
            Ok(Step::Recorded) => {
                progress(run.done.written());
                if run.done.written() < max {
                    pause();
                }
            }
            Err(failure) => {
                return Err(Stopped {
                    done: Box::new(run.done),
                    failure,
                });
            }
        }
    }
    if run.done.lock_faults > 0 {
        crate::agent_notice::record_logged(LOCK_FAULT_NOTICE);
    }
    Ok(run.done)
}

/// The notice for jobs that stay queued because their lock file cannot be opened or checked. The
/// log names each lock file. Without the notice, the background drain would end with status 0.
const LOCK_FAULT_NOTICE: &str = "llmenv: a queued session log record stays queued, because its \
     lock file cannot be checked. Fix: run `llmenv doctor` to check the state folder. The cause \
     is in the llmenv log.";

impl Run<'_> {
    /// The next job file that this run has not met. A new listing also picks up the events that
    /// arrived during the run, so this run sends them and does not leave them for the next one.
    fn next_path(&mut self) -> Result<Option<PathBuf>, Failure> {
        loop {
            while let Some(path) = self.queue.pop_front() {
                if self.seen.insert(path.clone()) {
                    return Ok(Some(path));
                }
            }
            let scan = pending_counted(self.state_dir).map_err(state_failure)?;
            #[cfg(test)]
            {
                self.done.listings += 1;
            }
            self.done.unreadable.removed += scan.files.removed;
            // This listing holds each stuck and kept file that a step met, so it replaces them.
            self.done.unreadable.stuck = 0;
            self.done.unreadable.kept = 0;
            self.done.listed = Tally {
                removed: 0,
                ..scan.files
            };
            self.queue = scan
                .jobs
                .into_iter()
                .map(|(path, _checkpoint)| path)
                .filter(|path| !self.seen.contains(path))
                .collect();
            if self.queue.is_empty() {
                return Ok(None);
            }
        }
    }

    /// Settle the next job that this run has not met.
    fn step(&mut self) -> Result<Step, Failure> {
        let Some(path) = self.next_path()? else {
            return Ok(Step::End);
        };
        let listed = match checkpoint::load(&path) {
            Ok(checkpoint) => checkpoint,
            // Another process finished the job after the listing.
            Err(_) if job_lock::finished(&path) => return Ok(Step::Next),
            Err(_) => return Ok(self.unreadable(&path)),
        };
        // A record child of this checkpoint can run now. It holds the same lock, so this drain
        // leaves the job to it (#4231).
        let held = match job_lock::take_unfinished(&path, JobKind::SessionLogRecord) {
            Ok(held) => held,
            // The fault belongs to this job. The jobs behind it can still run, and this one stays
            // queued, so the run ends with an error that counts it.
            Err(e) => {
                // With no lock file there is no holder, so a job that cannot run goes.
                if job_lock::no_holder(&job_lock::beside(&path))
                    && self.drop_unrunnable(&path, &listed)
                {
                    return Ok(Step::Next);
                }
                tracing::error!(
                    file = %path.display(),
                    error = %format!("{e:#}"),
                    "cannot take the lock of the job, so the job stays queued"
                );
                self.done.lock_faults += 1;
                return Ok(Step::Next);
            }
        };
        let Some(held) = held else {
            // The same answer means a held lock, or a job that a record child finished since the
            // listing. Only the first is a held job.
            match why_not_locked((self.exists)(&path)) {
                NotLocked::Finished => {}
                NotLocked::Held => self.done.held += 1,
                // The job file stays, so the read of the queue after the run counts it as queued.
                NotLocked::Unknown(e) => {
                    self.done.unchecked += 1;
                    tracing::error!(
                        file = %path.display(),
                        error = %e,
                        "cannot tell if a record process holds the job, so the job stays queued"
                    );
                }
            }
            return Ok(Step::Next);
        };
        self.send(&path, held)
    }

    /// Removes a job that cannot run, and counts it. Returns whether the job was such a job.
    fn drop_unrunnable(&mut self, path: &Path, checkpoint: &Checkpoint) -> bool {
        let Some(reason) = checkpoint::unrunnable_reason(checkpoint) else {
            return false;
        };
        let removed = self.dropped.drop_job(path, checkpoint, &reason);
        self.count_removal(path, removed);
        true
    }

    /// A job file that the run cannot load. A file with bad content is removed, with a notice. A
    /// failed read leaves the file queued and counted, and the run goes on with the jobs behind
    /// it, as the listing does. A file that cannot be removed is also counted by the read of the
    /// queue after the run.
    fn unreadable(&mut self, path: &Path) -> Step {
        // The settle logs its own cause, because it reads the file again and decides on that
        // read, not on the first error.
        self.done.unreadable.add(self.corrupt.settle(path));
        Step::Next
    }

    /// Count a job that the run removed with no write, or could not remove.
    fn count_removal(&mut self, path: &Path, removed: bool) {
        if removed {
            self.done.removed += 1;
        } else {
            self.done.unremovable += 1;
            self.done.left_behind.push(path.to_path_buf());
        }
    }

    /// Record one job that this run holds the lock of. A record child of the same job can fail
    /// between the first read and the lock, so the job is read again under the lock.
    fn send(&mut self, path: &Path, held: job_lock::Held) -> Result<Step, Failure> {
        let Ok(checkpoint) = checkpoint::load(path) else {
            let step = self.unreadable(path);
            drop(held);
            return Ok(step);
        };
        let checkpoint = &checkpoint;
        // The check runs under the lock, so a record child never loses the file that it holds.
        if self.drop_unrunnable(path, checkpoint) {
            drop(held);
            return Ok(Step::Next);
        }
        let payload = match serde_json::from_value::<RecordPayload>(checkpoint.inputs.clone()) {
            Ok(payload) => payload,
            Err(e) => {
                // A payload that does not parse cannot succeed on a retry. It is named and
                // removed, so it does not block the queue behind it.
                // The parse error can quote the queued text, so the reason is fixed and the error
                // goes to the log (#3507).
                tracing::error!(error = %e, "a queued record has a payload that cannot be read");
                let removed = self
                    .dropped
                    .drop_job(path, checkpoint, "its payload cannot be read");
                self.count_removal(path, removed);
                drop(held);
                return Ok(Step::Next);
            }
        };
        if let Err(failure) = (self.record)(checkpoint, payload) {
            return match settle_failure(path, checkpoint, failure, &mut self.dropped)? {
                settled @ (Settled::Dropped | Settled::Stuck) => {
                    self.count_removal(path, matches!(settled, Settled::Dropped));
                    drop(held);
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
            self.done.left_behind.push(path.to_path_buf());
            return Ok(Step::Recorded);
        }
        drop(held);
        self.done.recorded += 1;
        Ok(Step::Recorded)
    }
}

/// Why the job lock was not taken.
#[derive(Debug)]
enum NotLocked {
    /// The job file is gone: a record child finished the job since the listing.
    Finished,
    /// The job file is there, so a record process holds the lock.
    Held,
    /// The job file cannot be checked, so the reason is not known.
    Unknown(std::io::Error),
}

/// The reason for a lock that was not taken, from the check of the job file.
fn why_not_locked(exists: std::io::Result<bool>) -> NotLocked {
    match exists {
        Ok(false) => NotLocked::Finished,
        Ok(true) => NotLocked::Held,
        Err(e) => NotLocked::Unknown(e),
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod lock_tests;
