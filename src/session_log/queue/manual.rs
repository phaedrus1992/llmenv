//! `llmenv drain`: the queue drain on demand, with progress on stdout (#4495).
//!
//! It takes the same lock as the detached drainer, so the two never run together. It has no cap
//! of records for one run: the person who runs it wants the whole queue.

use std::io::Write;
use std::path::Path;

use anyhow::Context as _;

use super::{DRAIN_INTERVAL, DRAIN_LOCK, Recorder, drain_reporting, pending_records};
use crate::hook_run::checkpoint::Checkpoint;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;
use crate::session_log::detached::RecordPayload;

/// Records between two progress lines. A queue of thousands then gives tens of lines.
const PROGRESS_EVERY: usize = 25;

/// Drain the whole queue and write progress to `out`. The write pace and the stop on the first
/// failed record are those of the detached drainer.
///
/// # Errors
/// The queue cannot be read, the lock cannot be checked, `out` cannot be written, or a record
/// fails. The failed record stays queued.
pub(crate) fn run_on_demand(state_dir: &Path, out: &mut dyn Write) -> anyhow::Result<()> {
    let mut recorder = Recorder::new(state_dir)?;
    run_on_demand_with(
        state_dir,
        out,
        &mut |checkpoint, payload| recorder.record(checkpoint, payload),
        &mut || std::thread::sleep(DRAIN_INTERVAL),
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
    let Some(_lock) = try_lock_state_file(state_dir, DRAIN_LOCK, "transcript queue drain")
        .map_err(anyhow::Error::msg)
        .context("checking the drain lock")?
    else {
        writeln!(
            out,
            "Another drain holds the lock, so this one exits. The other drain works through the queue."
        )?;
        return Ok(());
    };
    let queued = pending_records(state_dir)?.len();
    writeln!(out, "Queued records: {queued}.")?;
    let result = drain_reporting(state_dir, usize::MAX, record, pause, &mut |recorded| {
        if recorded.is_multiple_of(PROGRESS_EVERY) {
            writeln!(out, "Recorded {recorded} of {queued}.")?;
        }
        Ok(())
    });
    let left = pending_records(state_dir)?.len();
    match result {
        Ok(_) if left == 0 => writeln!(out, "Queue empty. Records written: {queued}.")?,
        Ok(_) => writeln!(
            out,
            "Stopped because memory writes are paused. Records still queued: {left}. \
             Run `llmenv drain` again later."
        )?,
        Err(failure) => {
            writeln!(
                out,
                "Stopped on a failed record. Records still queued: {left}."
            )?;
            return Err(failure.error);
        }
    }
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
