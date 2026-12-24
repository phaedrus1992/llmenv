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

use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
use crate::hook_run::mcp_client::McpHttpClient;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;
use crate::session_log::detached::{self, RecordPayload};
use crate::session_log::event::SessionLogEvent;

mod corrupt;
mod manual;
mod pending;
mod run;
mod settle;
pub(crate) use manual::run_on_demand;
use pending::pending_counted;
use run::{Drained, drain_reporting};
use settle::{Settled, settle_failure};

/// The lock file name that gives one drainer at a time, under the state folder.
const DRAIN_LOCK: &str = "transcript-drain";

/// The pause between two records, so a drain cannot saturate the one MCP pipe. A turn at the
/// observed peak sends about five records a second, and the drain holds to the same rate.
const DRAIN_INTERVAL: Duration = Duration::from_millis(200);

/// The most records one drainer writes. The next event that arrives starts another drainer, so a
/// long backlog is worked in steps and a drain that hangs holds the lock for a bounded time.
pub(crate) const MAX_DRAIN_PER_RUN: usize = 50;

/// The notice for a drain that stopped on a failed record. It names the memory server, because a
/// queued job writes to the transcript only and never to the file sink (#4216).
const DRAIN_FAILED_NOTICE: &str = "llmenv: a queued session log record was not written. Fix: run \
     `llmenv doctor` to check the memory server. The cause is in the llmenv log.";

/// The notice for a drain that cannot read the queue or a job file. That stage never reaches the
/// memory server, so the notice names the installation and the state folder (#4216).
const DRAIN_STATE_NOTICE: &str = "llmenv: a queued session log record was not written. Fix: run \
     `llmenv doctor` to check the llmenv installation and the state folder. The cause is in the \
     llmenv log.";

/// Queue `ev` and start a drainer. Returns false when the job has no durable checkpoint, so the
/// caller starts the per-event child and no event is lost. `true` means the job is queued; the
/// drainer may start later, and a drainer that cannot start leaves the job for the next event or
/// the next `SessionStart` resume.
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
            crate::agent_notice::record_fixed_with_cause(DRAIN_LOCK_NOTICE, &why);
            return false;
        }
    }
    match spawn() {
        Ok(()) => true,
        Err(e) => {
            crate::agent_notice::record_fixed_with_cause(DRAIN_SPAWN_NOTICE, &e);
            false
        }
    }
}

/// Drain the queue: record every pending job, in the order the events happened, and delete its
/// checkpoint after the record succeeds.
///
/// A record that fails leaves its job in the queue and stops the drain, so a memory server that
/// is down is not hit once for every queued event. A job that fails three times is dropped with a
/// notice, so a job that can never succeed does not block the jobs behind it. The next event
/// starts a drainer again.
///
/// # Errors
/// The drain lock cannot be taken, a job cannot be read, or a record fails.
pub(crate) fn run_drain(state_dir: &Path) -> anyhow::Result<()> {
    let Some(_lock) = try_lock_state_file(state_dir, DRAIN_LOCK, "transcript queue drain")
        .map_err(anyhow::Error::msg)?
    else {
        return Ok(());
    };
    let t0 = std::time::Instant::now();
    let result = Recorder::new(state_dir)
        .map_err(state_failure)
        .and_then(|mut recorder| {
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
    // The notice names the stage that failed (#4216). The cause stays in the log (#3507).
    result.map(|_recorded| ()).map_err(|failure| {
        crate::agent_notice::record_job_notice_with_cause(failure.notice, &failure.error);
        failure.error
    })
}

/// A failure of the queue folder, a job file, or the drain's own setup. None of them contacts the
/// memory server, so the notice names the installation and the state folder (#4216).
fn state_failure(error: anyhow::Error) -> Failure {
    Failure {
        notice: DRAIN_STATE_NOTICE,
        error,
    }
}

/// [`run_drain`] with the record and the pause passed in, so a test needs no memory backend and
/// does not sleep.
fn drain_with(
    state_dir: &Path,
    max: usize,
    record: &mut dyn FnMut(&Checkpoint, RecordPayload) -> Result<(), Failure>,
    pause: &mut dyn FnMut(),
) -> Result<usize, Failure> {
    drain_reporting(state_dir, max, record, pause, &mut |_recorded| {})
        .map(|drained| drained.recorded)
        .map_err(|stopped| stopped.failure)
}

/// A drain that ended on a failure, with what it did before the failure. The counts sit in a box,
/// so the `Err` of a drain result stays small.
struct Stopped {
    done: Box<Drained>,
    failure: Failure,
}

/// The notice for a drain lock that cannot be checked (#4233). The cause is in the log only.
const DRAIN_LOCK_NOTICE: &str = "llmenv: the transcript queue drain did not start, because the \
     lock file in the state folder cannot be checked. Fix: run `llmenv doctor` to check the state \
     folder. The cause is in the llmenv log.";

/// The notice for a drain child that did not start (#4233).
const DRAIN_SPAWN_NOTICE: &str = "llmenv: the transcript queue drain did not start. The events \
     stay in the queue, and the next event starts it again. Fix: run `llmenv doctor` to check the \
     llmenv binary and the state folder. The cause is in the llmenv log.";

/// The notice for a job file that stays after its record was written (#4233). The log names the
/// file.
const JOB_FILE_STUCK_NOTICE: &str = "llmenv: a queued session log record was written, but its job \
     file cannot be removed. The duplicate check stops a second record. Fix: run `llmenv doctor` \
     to check the state folder. The cause is in the llmenv log.";

/// Records one queued job with the memory backend of the job's own project.
struct Recorder {
    runtime: tokio::runtime::Runtime,
    client: Option<(PathBuf, McpHttpClient)>,
    /// The state folder of the duplicate check. It is the folder the queue was read from, so the
    /// drain needs no second lookup that could fail silently.
    state_dir: PathBuf,
}

impl Recorder {
    fn new(state_dir: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("building the drain runtime")?,
            client: None,
            state_dir: state_dir.to_path_buf(),
        })
    }

    /// Record one job. The working folder and the config come before the memory server, so a
    /// failure of either names the local parts instead of the server (#4216).
    fn record(&mut self, checkpoint: &Checkpoint, payload: RecordPayload) -> Result<(), Failure> {
        let cwd = enter(checkpoint).map_err(state_failure)?;
        self.record_in(cwd, payload, detached::client_for_cwd)
    }

    /// Record one job whose working folder is `cwd`. The factory runs once for each folder. A test
    /// calls this and not [`Recorder::record`], because entering a folder changes the working
    /// folder of the whole process.
    fn record_in(
        &mut self,
        cwd: PathBuf,
        payload: RecordPayload,
        make_client: impl FnOnce() -> anyhow::Result<McpHttpClient>,
    ) -> Result<(), Failure> {
        if self.client.as_ref().is_none_or(|(held, _)| held != &cwd) {
            self.client = Some((cwd, make_client().map_err(state_failure)?));
        }
        let client = self
            .client
            .as_ref()
            .map(|(_, client)| client)
            .ok_or_else(|| state_failure(anyhow::anyhow!("the drain client was not set")))?;
        // The write breaker stops this drain, and every drain that follows, while the server is
        // slow (#4338).
        self.runtime
            .block_on(detached::record_guarded(
                client,
                Some(self.state_dir.as_path()),
                &payload,
            ))
            .map_err(|error| Failure {
                notice: DRAIN_FAILED_NOTICE,
                error,
            })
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
#[expect(clippy::expect_used, reason = "test code")]
mod test_support;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
