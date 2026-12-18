//! `llmenv drain`: the queue drain on demand, with progress on stdout (#4495).
//!
//! It takes the same lock as the detached drainer, so the two never run together. It records the
//! whole queue in one run, because the person who runs it wants an empty queue.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

use super::{
    DRAIN_LOCK, Drained, Recorder, Stopped, drain_reporting, pause_between_records,
    pending::pending_counted,
};
use crate::hook_run::checkpoint::Checkpoint;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;
use crate::session_log::detached::RecordPayload;

/// Records between two progress lines. A queue of thousands then gives hundreds of lines, not one
/// line for each record.
const PROGRESS_EVERY: usize = 25;

/// The lines for the person who runs the command. A failed write does not stop the drain: the
/// records matter more than the report. The first write error is kept for the end of the run.
struct Report<'a> {
    out: &'a mut dyn Write,
    error: Option<std::io::Error>,
}

impl Report<'_> {
    fn line(&mut self, text: &str) {
        if self.error.is_none()
            && let Err(e) = writeln!(self.out, "{text}")
        {
            self.error = Some(e);
        }
    }

    /// # Errors
    /// The first write to `out` that failed.
    fn finish(self) -> anyhow::Result<()> {
        match self.error {
            Some(e) => {
                Err(anyhow::Error::new(e).context("cannot write the drain report to stdout"))
            }
            None => Ok(()),
        }
    }
}

/// `dir` as an absolute path. A drain moves into the working folder of each job, and a relative
/// folder would then name another place.
///
/// # Errors
/// The current folder cannot be read.
pub(crate) fn absolute_dir(dir: &Path) -> anyhow::Result<PathBuf> {
    std::path::absolute(dir).with_context(|| {
        format!(
            "cannot make the state folder {} absolute. Fix: set LLMENV_STATE_DIR to an absolute \
             path.",
            dir.display()
        )
    })
}

/// Drain the whole queue and write progress to `out`. The write pace and the lock are those of the
/// detached drainer.
///
/// A record that fails stops the drain, and the job stays queued until it has failed three times.
/// A job that fails for the third time is removed with a notice, and the drain goes on.
///
/// # Errors
/// The queue cannot be read, the lock cannot be checked, a record fails, or `out` cannot be
/// written. A record that fails stays queued.
pub(crate) fn run_on_demand(state_dir: &Path, out: &mut dyn Write) -> anyhow::Result<()> {
    let mut recorder = Recorder::new(state_dir)?;
    run_on_demand_with(
        state_dir,
        out,
        &mut |checkpoint, payload| recorder.record(checkpoint, payload),
        &mut pause_between_records,
    )
}

/// [`run_on_demand`] with the record and the pause passed in, so a test needs no memory backend
/// and does not sleep.
fn run_on_demand_with(
    state_dir: &Path,
    out: &mut dyn Write,
    record: &mut dyn FnMut(&Checkpoint, RecordPayload) -> Result<(), Failure>,
    pause: &mut dyn FnMut(),
) -> anyhow::Result<()> {
    let mut report = Report { out, error: None };
    let Some(_lock) = try_lock_state_file(state_dir, DRAIN_LOCK, "transcript queue drain")
        .map_err(anyhow::Error::msg)
        .context("checking the drain lock")?
    else {
        report.line(
            "Another drain holds the lock, so this one exits. \
             Run `llmenv drain` again when that drain ends.",
        );
        return report.finish();
    };
    let (jobs, unreadable_first) = pending_counted(state_dir)?;
    report.line(&format!("Queued records: {}.", jobs.len()));
    let result = drain_reporting(state_dir, usize::MAX, record, pause, &mut |recorded| {
        if recorded.is_multiple_of(PROGRESS_EVERY) {
            report.line(&format!("Recorded {recorded} so far."));
        }
    });
    // The count is read after the drain. A failed read must not hide the result of the drain.
    let left = pending_counted(state_dir).map(|(jobs, removed)| (jobs.len(), removed));
    conclude(&mut report, result, left, unreadable_first)?;
    report.finish()
}

/// Write the closing lines of a drain, and return the error that ended it, if any. Every ending
/// states what the drain did before it ended.
///
/// `left` is the count of jobs left in the queue and the count of unreadable job files that the
/// last read removed. `unreadable_first` is the count that the first read removed.
fn conclude(
    report: &mut Report<'_>,
    result: Result<Drained, Stopped>,
    left: anyhow::Result<(usize, usize)>,
    unreadable_first: usize,
) -> anyhow::Result<()> {
    let (left, unreadable, count_error) = match left {
        Ok((left, removed)) => (Some(left), unreadable_first + removed, None),
        Err(e) => (None, unreadable_first, Some(e)),
    };
    match result {
        Err(stopped) => {
            summarize(report, &stopped.done, unreadable, None);
            let still = left.map_or_else(
                || " The queue count is not available. The llmenv log names the cause.".to_string(),
                |left| format!(" Records still queued: {left}."),
            );
            report.line(&format!("Stopped on an error.{still}"));
            if let Some(e) = count_error {
                tracing::warn!(error = %e, "the queue cannot be counted after the failed drain");
            }
            Err(stopped.failure.error)
        }
        Ok(done) => {
            summarize(report, &done, unreadable, left);
            match count_error {
                Some(e) => {
                    report
                        .line("The queue count is not available. The llmenv log names the cause.");
                    Err(e.context("the queue cannot be counted after the drain"))
                }
                None => Ok(()),
            }
        }
    }
}

/// The lines about what a drain did. `left` is `None` when the drain ended on an error or the
/// queue cannot be counted.
fn summarize(report: &mut Report<'_>, done: &Drained, unreadable: usize, left: Option<usize>) {
    // A record that the server accepted counts as written, whether or not its job file could be
    // removed.
    let written = done.recorded + done.stuck;
    if left == Some(0) {
        report.line(&format!("Queue empty. Records written: {written}."));
    } else {
        report.line(&format!("Records written: {written}."));
    }
    if done.removed > 0 {
        report.line(&format!(
            "Records removed with no write: {}. The llmenv log names each one.",
            done.removed
        ));
    }
    if unreadable > 0 {
        report.line(&format!(
            "Job files removed because they cannot be read: {unreadable}. The records are lost."
        ));
    }
    match left {
        Some(left) if left > 0 && done.paused => report.line(&format!(
            "Stopped because memory writes are paused. Records still queued: {left}. \
             Run `llmenv drain` again later."
        )),
        Some(left) if left > 0 => report.line(&format!(
            "Records still queued: {}. Held by a running record process: {}. Recorded, but the \
             job file cannot be removed: {}. Run `llmenv drain` again to record the rest.",
            left.saturating_sub(done.stuck),
            done.held,
            done.stuck
        )),
        _ => {}
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod summary_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
