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
use crate::hook_run::job_lock;
use crate::hook_run::mcp_client::McpHttpClient;
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;
use crate::session_log::detached::{self, RecordPayload};
use crate::session_log::event::SessionLogEvent;

mod manual;
mod pending;
mod settle;
pub(crate) use manual::run_on_demand;
use pending::pending_records;
use settle::{Settled, settle_failure};

/// The lock file name that gives one drainer at a time, under the state folder.
const DRAIN_LOCK: &str = "transcript-drain";

/// The pause between two records, so a drain cannot saturate the one MCP pipe. A turn at the
/// observed peak sends about five records a second, and the drain holds to the same rate.
const DRAIN_INTERVAL: Duration = Duration::from_millis(200);

/// Wait [`DRAIN_INTERVAL`]. The detached drain and `llmenv drain` both pace their writes with it.
fn pause_between_records() {
    std::thread::sleep(DRAIN_INTERVAL);
}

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
                &mut pause_between_records,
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
}

/// What one drain run did with the jobs it met.
#[derive(Debug, Default, PartialEq, Eq)]
struct Drained {
    /// Records the memory server accepted.
    recorded: usize,
    /// Jobs removed with no write: they cannot run, their payload cannot be read, or they used
    /// all their attempts.
    removed: usize,
    /// Jobs left alone because a record process of the same job holds the lock.
    held: usize,
    /// Jobs recorded but whose job file cannot be removed.
    stuck: usize,
    /// The open write breaker ended the run.
    paused: bool,
}

/// [`drain_with`] that calls `progress` with the running count after each record, and returns
/// what the run did.
fn drain_reporting(
    state_dir: &Path,
    max: usize,
    record: &mut dyn FnMut(&Checkpoint, RecordPayload) -> Result<(), Failure>,
    pause: &mut dyn FnMut(),
    progress: &mut dyn FnMut(usize),
) -> Result<Drained, Failure> {
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    // The jobs that this run removes give one notice when it ends, not one for each job (#4197).
    let mut dropped = checkpoint::DroppedJobs::new();
    let mut done = Drained::default();
    while done.recorded < max {
        // List again on each turn: an event that arrives while the drain runs is sent out by
        // this run, not left for the next one.
        let Some((path, checkpoint)) = pending_records(state_dir)
            .map_err(state_failure)?
            .into_iter()
            .find(|(path, _)| !seen.contains(path))
        else {
            break;
        };
        seen.insert(path.clone());
        if let Some(reason) = checkpoint::unrunnable_reason(&checkpoint) {
            dropped.drop_job(&path, &checkpoint, &reason);
            done.removed += 1;
            continue;
        }
        // A record child of this checkpoint can run now. It holds the same lock, so this drain
        // leaves the job to it (#4231).
        let Some(held) =
            job_lock::take_unfinished(&path, JobKind::SessionLogRecord).map_err(state_failure)?
        else {
            done.held += 1;
            continue;
        };
        let payload = match serde_json::from_value::<RecordPayload>(checkpoint.inputs.clone()) {
            Ok(payload) => payload,
            Err(e) => {
                // A payload that does not parse cannot succeed on a retry. It is named and
                // removed, so it does not block the queue behind it.
                // The parse error can quote the queued text, so the reason is fixed and the error
                // goes to the log (#3507).
                tracing::error!(error = %e, "a queued record has a payload that cannot be read");
                dropped.drop_failed_job(&path, &checkpoint, "its payload cannot be read");
                done.removed += 1;
                drop(held);
                job_lock::remove_if_finished(&path);
                continue;
            }
        };
        if let Err(failure) = record(&checkpoint, payload) {
            match settle_failure(&path, &checkpoint, failure, &mut dropped)? {
                Settled::Dropped => {
                    done.removed += 1;
                    drop(held);
                    job_lock::remove_if_finished(&path);
                    continue;
                }
                Settled::Quiet => {
                    done.paused = true;
                    break;
                }
            }
        }
        if let Err(e) = checkpoint::complete(&path) {
            // The record is safe. The job file stays, and the request id stops a second record.
            crate::agent_notice::record_fixed_with_cause(
                &format!("{JOB_FILE_STUCK_NOTICE} The file is {}.", path.display()),
                &e,
            );
            done.stuck += 1;
            continue;
        }
        drop(held);
        job_lock::remove_if_finished(&path);
        done.recorded += 1;
        progress(done.recorded);
        if done.recorded < max {
            pause();
        }
    }
    Ok(done)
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
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
