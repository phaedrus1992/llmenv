//! `llmenv drain`: the queue drain on demand, with progress on stdout (#4495).
//!
//! It takes the same lock as the detached drainer, so the two never run together. It records the
//! whole queue in one run, because the person who runs it wants an empty queue.

use std::io::Write;
use std::path::Path;

use anyhow::Context as _;

use super::{
    DRAIN_LOCK, Drained, Recorder, drain_reporting, pause_between_records, pending_records,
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
             The other drain works through the queue.",
        );
        return report.finish();
    };
    let queued = pending_records(state_dir)?.len();
    report.line(&format!("Queued records: {queued}."));
    let result = drain_reporting(state_dir, usize::MAX, record, pause, &mut |recorded| {
        if recorded.is_multiple_of(PROGRESS_EVERY) {
            report.line(&format!("Recorded {recorded} so far."));
        }
    });
    // The count is read after the drain. A failed read must not hide the result of the drain.
    let left = pending_records(state_dir).map(|jobs| jobs.len());
    match result {
        Err(failure) => {
            let still = left.map_or_else(
                |e| {
                    tracing::warn!(error = %e, "the queue cannot be counted after the failed drain");
                    String::new()
                },
                |left| format!(" Records still queued: {left}."),
            );
            report.line(&format!("Stopped on a failed record.{still}"));
            if let Err(e) = report.finish() {
                tracing::warn!(error = %e, "the drain report was not written");
            }
            Err(failure.error)
        }
        Ok(done) => {
            let left = left.context("the queue cannot be counted after the drain")?;
            summarize(&mut report, &done, left);
            report.finish()
        }
    }
}

/// The closing lines of a drain that ended without a failed record.
fn summarize(report: &mut Report<'_>, done: &Drained, left: usize) {
    let written = done.recorded;
    if left == 0 {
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
    if done.paused {
        report.line(&format!(
            "Stopped because memory writes are paused. Records still queued: {left}. \
             Run `llmenv drain` again later."
        ));
    } else if left > 0 {
        report.line(&format!(
            "Records still queued: {left}. Held by a running record process: {}. \
             Job files that cannot be removed: {}. Run `llmenv drain` again to record the rest.",
            done.held, done.stuck
        ));
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
