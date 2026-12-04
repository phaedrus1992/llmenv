//! The local transcript queue (#4035).
//!
//! A hook process writes one record job to the checkpoint folder and returns; it does not start
//! a process for each event. One detached drainer records the queued jobs with one MCP session,
//! paced, so the transcript calls do not compete with a recall in the same turn.
//!
//! The checkpoint is the queue. Its file is durable, and the job is deleted only after the record
//! succeeds, so a crash loses nothing. The request id in the payload keeps a re-record from
//! writing the same event twice.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context as _;

use crate::hook_run::checkpoint::{self, Checkpoint, Entry, JobKind};
use crate::hook_run::mcp_client::McpHttpClient;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::detached::{self, RecordPayload};
use crate::session_log::event::SessionLogEvent;

/// The lock file name that gives one drainer at a time, under the state folder.
const DRAIN_LOCK: &str = "transcript-drain";

/// The pause between two records, so a drain cannot saturate the one MCP pipe. A turn at the
/// observed peak sends about five records a second, and the drain holds to the same rate.
pub(crate) const DRAIN_INTERVAL: Duration = Duration::from_millis(200);

/// The most records one drainer writes. The next event that arrives starts another drainer, so a
/// long backlog is worked in steps and a drain that hangs holds the lock for a bounded time.
pub(crate) const MAX_DRAIN_PER_RUN: usize = 50;

/// Queue `ev` and start a drainer. Returns false when the job has no durable checkpoint, so the
/// caller starts the per-event child and no event is lost.
pub(crate) fn enqueue(session_id: &str, ev: &SessionLogEvent) -> bool {
    let state_dir = checkpoint::spawner_state_dir();
    enqueue_in(state_dir.as_deref(), session_id, ev, start_drainer)
}

/// [`enqueue`] with the state folder and the drainer start passed in, so a test can use a
/// temporary folder and no child.
fn enqueue_in(
    state_dir: Option<&Path>,
    session_id: &str,
    ev: &SessionLogEvent,
    start: impl FnOnce(&Path) -> bool,
) -> bool {
    let Some(state_dir) = state_dir else {
        return false;
    };
    let queued = checkpoint::begin(
        Some(state_dir),
        JobKind::SessionLogRecord,
        &detached::payload_for(session_id, ev),
        Some(session_id),
    )
    .is_some();
    if queued {
        start(state_dir);
    }
    queued
}

/// Start one drainer when none runs. Returns true when a child started.
pub(crate) fn start_drainer(state_dir: &Path) -> bool {
    start_drainer_with(state_dir, || detached::spawn_drainer().map(|_child| ()))
}

/// [`start_drainer`] with the child start passed in, so a test checks the lock without a child.
fn start_drainer_with(state_dir: &Path, spawn: impl FnOnce() -> anyhow::Result<()>) -> bool {
    // The check does not wait, so a hook never stalls on a drainer that is already running.
    match try_lock_state_file(state_dir, DRAIN_LOCK, "transcript queue drain") {
        Ok(Some(_free)) => {}
        Ok(None) => return false,
        Err(why) => {
            crate::agent_notice::record_logged(format!(
                "llmenv: the transcript queue drain did not start: {why}. Fix: run `llmenv \
                 doctor` to check the state folder."
            ));
            return false;
        }
    }
    match spawn() {
        Ok(()) => true,
        Err(e) => {
            crate::agent_notice::record_logged(format!(
                "llmenv: the transcript queue drain did not start ({e:#}). The events stay in \
                 the queue and the next event starts it again. Fix: run `llmenv doctor` to check \
                 the state folder."
            ));
            false
        }
    }
}

/// Drain the queue: record every pending job, in the order the events happened, and delete its
/// checkpoint after the record succeeds. Returns the number recorded.
///
/// A record that fails stops the drain and leaves its job, and every job after it, in the queue.
/// The next event starts a drainer again, so a long outage does not lose a record.
///
/// # Errors
/// The drain lock cannot be taken, or a record fails.
pub(crate) fn run_drain(state_dir: &Path) -> anyhow::Result<usize> {
    let Some(_lock) = try_lock_state_file(state_dir, DRAIN_LOCK, "transcript queue drain")
        .map_err(anyhow::Error::msg)?
    else {
        return Ok(0);
    };
    let t0 = std::time::Instant::now();
    let result = Recorder::new().and_then(|mut recorder| {
        drain_with(
            state_dir,
            MAX_DRAIN_PER_RUN,
            &mut |checkpoint, payload| recorder.record(checkpoint, payload),
            &mut || std::thread::sleep(DRAIN_INTERVAL),
        )
    });
    crate::trace::emit_detached_trace(&crate::trace::DetachedJob {
        kind: "session-log-drain",
        request_id: None,
        started: t0,
        exit: i32::from(result.is_err()),
    });
    result.inspect_err(|e| {
        crate::agent_notice::record_job_notice_with_cause(
            "llmenv: a queued session log record was not written. Fix: run `llmenv doctor` to \
             check session_log.file.path. The cause is in the llmenv log.",
            e,
        );
    })
}

/// [`run_drain`] with the record and the pause passed in, so a test needs no memory backend and
/// does not sleep.
fn drain_with(
    state_dir: &Path,
    max: usize,
    record: &mut dyn FnMut(&Checkpoint, RecordPayload) -> anyhow::Result<()>,
    pause: &mut dyn FnMut(),
) -> anyhow::Result<usize> {
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut recorded = 0;
    while recorded < max {
        // List again on each turn: an event that arrives while the drain runs is sent out by
        // this run, not left for the next one.
        let Some((path, checkpoint)) = pending_records(state_dir)
            .into_iter()
            .find(|(path, _)| !seen.contains(path))
        else {
            break;
        };
        seen.insert(path.clone());
        if let Some(reason) = checkpoint::unrunnable_reason(&checkpoint) {
            checkpoint::drop_unrunnable(&path, &checkpoint, &reason);
            continue;
        }
        let payload = match serde_json::from_value::<RecordPayload>(checkpoint.inputs.clone()) {
            Ok(payload) => payload,
            Err(e) => {
                // A payload that does not parse cannot succeed on a retry. It is named and
                // removed, so it does not block the queue behind it.
                checkpoint::drop_unrunnable(
                    &path,
                    &checkpoint,
                    &format!("its payload cannot be read ({e})"),
                );
                continue;
            }
        };
        record(&checkpoint, payload)
            .with_context(|| format!("recording the queued event {}", path.display()))?;
        checkpoint::complete(&path)?;
        recorded += 1;
        if recorded < max {
            pause();
        }
    }
    Ok(recorded)
}

/// The pending transcript records, in the order they happened.
fn pending_records(state_dir: &Path) -> Vec<(PathBuf, Checkpoint)> {
    let mut jobs: Vec<(Option<i128>, PathBuf, Checkpoint)> = Vec::new();
    for entry in checkpoint::list(state_dir) {
        let Entry::Ready(path, checkpoint) = entry else {
            continue;
        };
        if checkpoint.kind != JobKind::SessionLogRecord {
            continue;
        }
        jobs.push((event_millis(&checkpoint), path, checkpoint));
    }
    // A record whose time cannot be read sorts last. It is still recorded, and the file order
    // keeps it stable between two runs.
    jobs.sort_by(|a, b| {
        a.0.unwrap_or(i128::MAX)
            .cmp(&b.0.unwrap_or(i128::MAX))
            .then_with(|| a.1.cmp(&b.1))
    });
    jobs.into_iter()
        .map(|(_, path, checkpoint)| (path, checkpoint))
        .collect()
}

/// The event time in the checkpoint, in milliseconds, or `None` when it cannot be read.
fn event_millis(checkpoint: &Checkpoint) -> Option<i128> {
    checkpoint
        .inputs
        .get("event")?
        .get("ts")?
        .as_str()?
        .parse::<jiff::Timestamp>()
        .ok()
        .map(|ts| i128::from(ts.as_millisecond()))
}

/// Records one queued job with the memory backend of the job's own project.
struct Recorder {
    runtime: tokio::runtime::Runtime,
    client: Option<(PathBuf, McpHttpClient)>,
}

impl Recorder {
    fn new() -> anyhow::Result<Self> {
        Ok(Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("building the drain runtime")?,
            client: None,
        })
    }

    fn record(&mut self, checkpoint: &Checkpoint, payload: RecordPayload) -> anyhow::Result<()> {
        let cwd = enter(checkpoint)?;
        if self.client.as_ref().is_none_or(|(held, _)| held != &cwd) {
            self.client = Some((cwd, detached::client_for_cwd()?));
        }
        let client = self
            .client
            .as_ref()
            .map(|(_, client)| client)
            .context("the drain client was not set")?;
        let state_dir = crate::paths::state_dir().ok();
        self.runtime.block_on(detached::record_payload(
            client,
            state_dir.as_deref(),
            &payload,
        ))
    }
}

/// Move into the job's working directory, because the project and the memory backend come from
/// there.
fn enter(checkpoint: &Checkpoint) -> anyhow::Result<PathBuf> {
    let cwd = checkpoint
        .cwd
        .as_deref()
        .context("the queued record has no working directory")?;
    std::env::set_current_dir(cwd)
        .with_context(|| format!("entering the queued record's working directory {cwd}"))?;
    Ok(PathBuf::from(cwd))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
