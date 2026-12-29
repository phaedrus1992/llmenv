//! `llmenv drain`: the queue drain on demand, with progress on stdout (#4495).
//!
//! It takes the same lock as the detached drainer, so the two never run together. It records the
//! whole queue in one run, because the person who runs it wants an empty queue.

use std::collections::HashSet;
use std::path::PathBuf;

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;

use super::corrupt::Tally;
use super::pending::{Scan, pending_counted};
use super::{DRAIN_INTERVAL, DRAIN_LOCK, Drained, Recorder, Stopped, drain_reporting};
use crate::hook_run::checkpoint::Checkpoint;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;
use crate::session_log::detached::RecordPayload;
use crate::session_log::transcript_queue::backlog::Backlog;
use crate::session_log::transcript_queue::drain;
use leftover::{leftover, unremovable};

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
    /// After the first failed write the later lines are dropped, and `finish` returns that error.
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
/// The queue cannot be read, the lock cannot be checked, a record fails, the open write breaker
/// ends the drain with records queued, or `out` cannot be written. A record that fails stays
/// queued.
pub(crate) fn run_on_demand(state_dir: &Path, out: &mut dyn Write) -> anyhow::Result<()> {
    let mut recorder = Recorder::new(state_dir)?;
    let old_jobs = run_on_demand_with(
        state_dir,
        out,
        &mut |checkpoint, payload| recorder.record(checkpoint, payload),
        &mut || std::thread::sleep(DRAIN_INTERVAL),
    );
    let queue = send_queue(state_dir, out);
    old_jobs.and(queue)
}

/// Send the transcript queue of this llmenv, and report what went out and what still waits.
fn send_queue(state_dir: &Path, out: &mut dyn Write) -> anyhow::Result<()> {
    let Some(_lock) = try_lock_state_file(state_dir, DRAIN_LOCK, "transcript queue drain")
        .map_err(anyhow::Error::msg)
        .context("checking the drain lock")?
    else {
        writeln!(
            out,
            "Another drain holds the lock, so the transcript queue is not sent here."
        )
        .context("cannot write the drain report")?;
        return Ok(());
    };
    let sent = drain::run(state_dir, Duration::MAX, Duration::ZERO)?;
    let waiting = Backlog::read(state_dir).total();
    writeln!(
        out,
        "Transcript records sent: {sent}. Still waiting: {waiting}."
    )
    .context("cannot write the drain report")?;
    anyhow::ensure!(waiting == 0, "{waiting} transcript events stay queued");
    Ok(())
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
    let first = pending_counted(state_dir)?;
    report.line(&format!("Queued records: {}.", first.jobs.len()));
    let result = drain_reporting(state_dir, usize::MAX, record, pause, &mut |recorded| {
        if recorded.is_multiple_of(PROGRESS_EVERY) {
            report.line(&format!("Recorded {recorded} so far."));
        }
    });
    // The queue is read again after the drain. A failed read must not hide the result of the drain.
    let last = pending_counted(state_dir);
    let ended = conclude(&mut report, result, last, first.files);
    match (ended, report.finish()) {
        (Ok(()), written) => written,
        (Err(error), Err(written)) => Err(error.context(format!(
            "the drain report was also not written: {written:#}"
        ))),
        (Err(error), Ok(())) => Err(error),
    }
}

/// Write the closing lines of a drain, and return the error that ended it, if any. Every ending
/// states what the drain did before it ended.
///
/// `last` is the read of the queue after the drain. `first` holds the counts of the read before
/// the drain.
fn conclude(
    report: &mut Report<'_>,
    result: Result<Drained, Stopped>,
    last: anyhow::Result<Scan>,
    first: Tally,
) -> anyhow::Result<()> {
    // The read after the drain sees a stuck or kept file again, so its counts replace the first
    // ones. A failed read leaves the first counts as the best answer. A file that the read removed
    // is lost, and adds to the files that an earlier read removed.
    let ran = match &result {
        Ok(done) => done,
        Err(stopped) => &stopped.done,
    };
    let (counted, mut files) = match last {
        Ok(scan) => {
            let files = Tally {
                removed: first.removed + scan.files.removed,
                ..scan.files
            };
            // `unrecorded` takes each file that stays off this count, so a file that is gone
            // by now goes back on.
            (Ok(scan.jobs.len() + gone(ran, &scan.jobs)), files)
        }
        // The run met some files that it could not remove, and the read that would count them
        // again failed, so the run's own count is the best answer.
        Err(e) => {
            let files = Tally {
                stuck: first.stuck.max(ran.listed.stuck) + ran.unreadable.stuck,
                kept: first.kept.max(ran.listed.kept) + ran.unreadable.kept,
                ..first
            };
            (Err(e), files)
        }
    };
    files.removed += ran.unreadable.removed;
    let left = counted.as_ref().ok().copied();
    match result {
        Err(stopped) => {
            let done = &stopped.done;
            summarize(report, done, files, None);
            let still = left.map_or_else(
                || " The queue count is not available. The llmenv log names the cause.".to_string(),
                |left| format!(" Records still queued: {}.", unrecorded(done, left)),
            );
            report.line(&format!("Stopped on an error.{still}{}", waiting(done)));
            Err(match counted {
                Err(e) => stopped.failure.error.context(format!(
                    "the queue cannot be counted after the failed drain: {e:#}"
                )),
                Ok(_) => stopped.failure.error,
            })
        }
        Ok(done) => {
            summarize(report, &done, files, left);
            match counted {
                Err(cause) => {
                    report
                        .line("The queue count is not available. The llmenv log names the cause.");
                    Err(cause.context("the queue cannot be counted after the drain"))
                }
                Ok(left) => leftover(&done, files, left).map_or(Ok(()), Err),
            }
        }
    }
}

/// The files that the run could not remove and that are not in `jobs`.
fn gone(done: &Drained, jobs: &[(PathBuf, Checkpoint)]) -> usize {
    let listed: HashSet<&PathBuf> = jobs.iter().map(|(path, _)| path).collect();
    done.left_behind
        .iter()
        .filter(|path| !listed.contains(path))
        .count()
}

/// The jobs in the queue that no record has settled: the jobs left, less the jobs that a drain
/// recorded or removed and whose job file stays.
fn unrecorded(done: &Drained, left: usize) -> usize {
    left.saturating_sub(done.stuck + done.unremovable)
}

/// The sentence about the jobs that wait for a record process, or an empty text when no job waits.
fn waiting(done: &Drained) -> String {
    let mut text = String::new();
    if done.held > 0 {
        text.push_str(&format!(
            " Held by a running record process: {}.",
            done.held
        ));
    }
    if done.lock_faults > 0 {
        text.push_str(&format!(
            " Jobs whose lock cannot be taken: {}. Run `llmenv doctor` to check the state folder.",
            done.lock_faults
        ));
    }
    if done.unchecked > 0 {
        text.push_str(&format!(
            " Jobs whose file cannot be checked: {}. Run `llmenv doctor` to check the state folder.",
            done.unchecked
        ));
    }
    text
}

/// The lines about what a drain did. `left` is `None` when the drain ended on an error or the
/// queue cannot be counted.
fn summarize(report: &mut Report<'_>, done: &Drained, files: Tally, left: Option<usize>) {
    // A record that the server accepted counts as written, whether or not its job file could be
    // removed.
    let written = done.written();
    if left == Some(0) && files.stuck == 0 && files.kept == 0 {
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
    if files.removed > 0 {
        report.line(&format!(
            "Job files removed because they cannot be read: {}. The records are lost.",
            files.removed
        ));
    }
    let unremovable = unremovable(done, files);
    if unremovable > 0 {
        report.line(&format!(
            "Job files that cannot be removed: {unremovable}. The llmenv log names each one. Run \
             `llmenv doctor` to check the state folder."
        ));
    }
    if files.kept > 0 {
        report.line(&format!(
            "Job files that cannot be read now and stay queued: {}. The llmenv log names each one. \
             Run `llmenv doctor` to check the state folder.",
            files.kept
        ));
    }
    let queued = left.map_or(0, |left| unrecorded(done, left));
    if queued > 0 && done.paused {
        report.line(&format!(
            "Stopped because memory writes are paused. Records still queued: {queued}.{}",
            waiting(done)
        ));
    } else if queued > 0 {
        report.line(&format!(
            "Records still queued: {queued}.{} Run `llmenv drain` again to record the rest.",
            waiting(done)
        ));
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod accounting_tests;
#[cfg(test)]
mod final_read_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod foreign_kind_tests;
mod leftover;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod property_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod summary_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
