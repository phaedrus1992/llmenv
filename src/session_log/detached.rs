//! Detaches the per-event ICM transcript `record` MCP call into a background
//! child process so a hook invocation returns immediately instead of blocking
//! on the network round trip. `spawn_record` is the parent-side launcher
//! (called from `hook_run::emit_session_log`); `run_record` is the child
//! entrypoint, wired to the hidden `llmenv session-log-record` command.
//!
//! `start_session` (which must return an id the caller persists) stays
//! synchronous in the SessionStart hook — only the per-event records, which
//! fire on every turn, are detached.

use anyhow::Context as _;
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::hook_run::checkpoint::{self, JobKind};
use crate::hook_run::idempotency::{self, Guard};
use crate::session_log::Failure;
use crate::session_log::dispatch;
use crate::session_log::event::SessionLogEvent;
use llmenv_mcp::mcp_client::McpHttpClient;

mod outage;
use outage::Outage;

/// Per-call network timeout for the detached child's transcript record call.
const RECORD_TIMEOUT: Duration = Duration::from_secs(5);

/// The detached child's stdin payload: session id + event, as one JSON object
/// (rather than passing `session_id` as a CLI argument, which would be
/// visible to any local user via `ps`/`/proc/<pid>/cmdline` for the life of
/// the child).
#[derive(Serialize, Deserialize)]
pub(crate) struct RecordPayload {
    session_id: String,
    pub(crate) event: SessionLogEvent,
    /// Derived from the event so a re-spawn or a resumed job sends the same id (#2397). Empty in
    /// a payload from an older llmenv: the child then records without a guard.
    #[serde(default)]
    request_id: String,
}

/// The id of one transcript record. `run_tag` is new for each event: two events with the same kind
/// and text inside one second are two records, so the time alone cannot tell them apart. The id
/// travels in the payload, so a re-spawn or a resume of the same event sends the same id.
fn record_request_id(session_id: &str, ev: &SessionLogEvent, run_tag: &str) -> String {
    let kind = format!("{:?}", ev.kind);
    idempotency::request_id(&[
        "session-log-record",
        session_id,
        &ev.ts,
        &kind,
        &ev.content,
        run_tag,
    ])
}

/// `ev` with the request id added to its `fields`, which become the record's `metadata`, so the id
/// is visible in ICM. An event whose fields are not an object is returned unchanged.
fn with_request_id(ev: &SessionLogEvent, id: &str) -> SessionLogEvent {
    let mut ev = ev.clone();
    if !id.is_empty()
        && let Some(fields) = ev.fields.as_object_mut()
    {
        fields.insert("request_id".into(), serde_json::json!(id));
    }
    ev
}

/// The payload of one record job, with its request id. `run_tag` is new for each event, so a
/// re-spawn or a resume of the same event sends the same id only when the payload is reused.
pub(crate) fn payload_for(session_id: &str, ev: &SessionLogEvent) -> RecordPayload {
    RecordPayload {
        session_id: session_id.to_string(),
        event: ev.clone(),
        request_id: record_request_id(session_id, ev, &checkpoint::run_tag()),
    }
}

/// The notice for a record that failed on the ICM call. It names the memory server, because this
/// job writes to the transcript only and never to the file sink (#4216).
const RECORD_FAILED_NOTICE: &str = "llmenv: a session log record was not written: the memory \
     server did not accept the transcript record. Fix: run `llmenv doctor` to check the memory \
     server. The cause is in the llmenv log.";

/// The notice for a transcript that ICM no longer holds. Its links are removed, so the records stop
/// until the next session start creates a new transcript (#4304).
const TRANSCRIPT_GONE_NOTICE: &str = "llmenv: the ICM transcript of this session no longer exists, \
     so its records stop. A new transcript starts at the next session start. Fix: none is needed. \
     The cause is in the llmenv log.";

/// The cause of a record that failed because ICM no longer holds the transcript, after the links
/// to it were removed. The record job reads it to choose the notice (#4304).
#[derive(Debug)]
struct TranscriptGone;

impl std::fmt::Display for TranscriptGone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ICM no longer holds the transcript, and its links were removed")
    }
}

/// The notice for a record that failed before it reached the memory server: a payload or a
/// checkpoint that cannot be read, or a config that cannot be loaded (#4216).
const RECORD_STATE_NOTICE: &str = "llmenv: a session log record was not written. Fix: run `llmenv \
     doctor` to check the llmenv installation, the config, and the state folder. The cause is in \
     the llmenv log.";

/// The notice for a record job with no state folder (#4233). The cause is in the log only.
const NO_STATE_NOTICE: &str = "llmenv: the session log record job has no state folder, so it \
     skips the duplicate check and an event can be recorded twice. Fix: set HOME, or set \
     LLMENV_STATE_DIR to a valid absolute path. The cause is in the llmenv log.";

/// Tell the agent that one session log record was not written, and why. The hook's stderr never
/// reaches the agent, so a log line alone is lost (#3398).
///
/// `cause` is a fixed text, never an error, because the notice spools to whichever project runs the
/// next hook (#3507).
fn record_lost(cause: &str) {
    // This job only writes to the ICM transcript, so a spawn or serialize failure names the
    // llmenv installation, not the file sink (#4216).
    crate::agent_notice::record_logged(format!(
        "llmenv: a session log record was not written: {cause}. Fix: run `llmenv doctor` to \
         check the llmenv installation, the config, and the state folder."
    ));
}

/// Spawn a detached child that records `ev` into transcript session
/// `session_id`, then return immediately without waiting on it. The session
/// id and event are serialized to one JSON object and piped to the child's
/// stdin. Fail-soft: a spawn or serialization failure is logged and dropped,
/// mirroring every other session-log sink. The child's stderr goes to the
/// shared bounded log rather than `/dev/null` so its own failures are
/// diagnosable (#1133).
///
/// Returns the spawned [`Child`] purely so callers such as tests can reap it
/// (#1095) — production intentionally drops it unwaited, identical to the
/// previous behavior, since the child is process-group-detached and outlives
/// this process regardless.
fn spawn_record(session_id: &str, ev: &SessionLogEvent) -> Option<Child> {
    spawn_record_in(checkpoint::spawner_state_dir().as_deref(), session_id, ev)
}

/// [`spawn_record`] with the state dir for the checkpoint given (#2396).
fn spawn_record_in(
    state_dir: Option<&std::path::Path>,
    session_id: &str,
    ev: &SessionLogEvent,
) -> Option<Child> {
    // Spawns this same binary as a detached child. The path is this process's own image, not input.
    // nosemgrep: rust.lang.security.current-exe.current-exe
    let Ok(exe) = std::env::current_exe() else {
        record_lost("llmenv cannot find its own program");
        return None;
    };
    let payload = payload_for(session_id, ev);
    let Ok(payload_json) = serde_json::to_string(&payload) else {
        record_lost("the event cannot be serialized");
        return None;
    };
    let checkpoint = checkpoint::begin(
        state_dir,
        JobKind::SessionLogRecord,
        &payload,
        Some(session_id),
    );
    let mut cmd = record_command(exe, checkpoint.as_deref());
    crate::session_log::redirect_stderr_to_detached_log(
        &mut cmd,
        crate::session_log::detached_child_log_path,
    );
    crate::mcp::proxy::detach_process_group(&mut cmd);
    let Ok(mut child) = crate::trace::spawn_counted("session_log_record", &mut cmd) else {
        record_lost("the record job cannot start");
        return None;
    };
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(payload_json.as_bytes())
    {
        // The error text stays in the log, because the notice spools to another project (#3507).
        tracing::error!(error = %e, "cannot send the event to the record job");
        record_lost("the event cannot be sent to the record job");
        // The child would read no event and record a second notice of its own, so it is stopped.
        if let Err(kill) = child.kill() {
            tracing::error!(error = %kill, "cannot stop the record job that got no event");
        }
        return None;
    }
    // Not waited on by the caller: the child is process-group-detached and
    // outlives us.
    Some(child)
}

/// The `llmenv session-log-record` child, before its stderr log and process group are set.
fn record_command(exe: std::path::PathBuf, checkpoint: Option<&std::path::Path>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("session-log-record")
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    if let Some(path) = checkpoint {
        cmd.arg("--checkpoint").arg(path);
    }
    crate::hook_run::checkpoint::state_folder::pin(&mut cmd);
    cmd
}

/// Send one event to the transcript: through the queue when `queue` is set and the job has a
/// durable checkpoint, else through one detached child for the event. The queue is the path that
/// keeps the transcript calls off the turn (#4035).
pub(crate) fn dispatch(session_id: &str, ev: &SessionLogEvent, queue: bool) {
    if queue && crate::session_log::queue::enqueue(session_id, ev) {
        return;
    }
    // Not waited on by the caller: the child is process-group-detached and outlives us.
    let _detached_child = spawn_record(session_id, ev);
}

/// The `llmenv session-log-drain` child, before its stderr log and process group are set.
fn drain_command(exe: std::path::PathBuf) -> Command {
    let mut cmd = Command::new(exe);
    cmd.arg("session-log-drain")
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    crate::hook_run::checkpoint::state_folder::pin(&mut cmd);
    cmd
}

/// Start the detached drainer of the transcript queue. It records every pending job, paced, and
/// exits when the queue is empty. The drainer keeps the queue's lock, so a second drainer exits at
/// once.
///
/// # Errors
/// The program image cannot be found, or the child cannot start.
pub(crate) fn spawn_drainer() -> anyhow::Result<Child> {
    // Spawns this same binary as a detached child. The path is this process's own image, not input.
    // nosemgrep: rust.lang.security.current-exe.current-exe
    let exe = std::env::current_exe().context("llmenv cannot find its own program")?;
    let mut cmd = drain_command(exe);
    crate::session_log::detached_log::redirect_stderr_to_detached_log(
        &mut cmd,
        crate::session_log::detached_log::detached_child_log_path,
    );
    crate::mcp::proxy::detach_process_group(&mut cmd);
    crate::trace::spawn_counted("session_log_drain", &mut cmd).map_err(anyhow::Error::from)
}

/// Child entrypoint: parse the `{session_id, event}` stdin payload, resolve
/// the active memory backend the same way a hook process would, and record
/// the event. There's no terminal to write to, so on error this logs via
/// `tracing::error!` and the parent (`spawn_record`) points the child's stderr
/// at a bounded log — `error!` rather than `warn!` because the default
/// `EnvFilter` (`RUST_LOG` unset) is ERROR-only and dropped the warning before
/// it could reach that log (#1133). When `session_log.file` is on, the event
/// also reaches the operator through the internal-ops `FileLogLayer` wired in
/// `main.rs`.
///
/// Emits a `[LLMENV_DETACHED] session-log-record` trace line with wall time,
/// CPU time, and exit status when `LLMENV_TRACE_TIMING` is set (#3014).
///
/// # Errors
/// Malformed payload, no active memory backend, an invalid backend URL, or
/// the MCP call itself failing.
pub(crate) fn run_record(
    payload_json: &str,
    checkpoint: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    run_record_gated(payload_json, checkpoint, Outage::for_payload(payload_json))
}

/// [`run_record`] with the outage markers given, so a test uses a state folder of its own. `None`
/// gives every failure its notice.
fn run_record_gated(
    payload_json: &str,
    checkpoint: Option<&std::path::Path>,
    outage: Option<Outage>,
) -> anyhow::Result<()> {
    let t0 = std::time::Instant::now();
    // The error is logged here and not in `run_record_with`: a test of that function would
    // otherwise reach this callsite outside a subscriber and break the capture test below.
    let result = match checkpoint {
        // A second job on one checkpoint stops while the first runs, and the first settles it
        // (#4040). A lock that cannot be taken is a failure of the state folder.
        Some(path) => crate::hook_run::job_lock::run_locked(
            &crate::hook_run::job_lock::beside(path),
            crate::hook_run::checkpoint::JobKind::SessionLogRecord,
            Some(path),
            || run_record_with(payload_json, checkpoint, run_record_inner),
        )
        .map_err(state_failure)
        .and_then(|ran| ran.unwrap_or(Ok(()))),
        None => run_record_with(payload_json, checkpoint, run_record_inner),
    };
    crate::trace::emit_detached_trace(&crate::trace::DetachedJob {
        kind: "session-log-record",
        request_id: crate::trace::json_str(payload_json, "request_id").as_deref(),
        started: t0,
        exit: i32::from(result.is_err()),
    });
    result.map_err(|failure| {
        if needs_notice(&failure) {
            notice_failure(&failure, outage.as_ref());
        }
        failure.error
    })
}

/// False for a record that the open write breaker skipped: the breaker already told the agent, so
/// each skipped event adds no notice of its own (#4338).
fn needs_notice(failure: &Failure) -> bool {
    !failure
        .error
        .chain()
        .any(<dyn std::error::Error>::is::<crate::hook_run::recall_breaker::Skipped>)
}

/// Give the agent the notice of a failed record job. The notice names the stage that failed
/// (#4216). The cause stays in the log (#3507). A failure of the same kind that already has its
/// notice in this session adds none, so each later event only logs the cause (#4295).
fn notice_failure(failure: &Failure, outage: Option<&Outage>) {
    let first = match outage {
        Some(outage) if failure.notice == RECORD_FAILED_NOTICE => outage.claim_server(),
        Some(outage) if failure.notice == RECORD_STATE_NOTICE => outage.claim_state(),
        _ => true,
    };
    if first {
        crate::agent_notice::record_job_notice_with_cause(failure.notice, &failure.error);
    } else {
        crate::agent_notice::mark_job_noticed();
    }
}

/// [`run_record`] with the record call injected, so a test needs no memory backend. A payload that
/// does not parse cannot succeed on a retry, so its checkpoint is deleted with a successful one's.
///
/// The failure carries the notice of the stage that failed: a payload or checkpoint that cannot be
/// read never reaches the memory server (#4216).
fn run_record_with(
    payload_json: &str,
    checkpoint: Option<&std::path::Path>,
    record: impl FnOnce(RecordPayload) -> Result<(), Failure>,
) -> Result<(), Failure> {
    // The parent can fail to pipe all of the payload, so the checkpoint backs it up.
    let payload = match checkpoint::inputs_or_checkpoint::<RecordPayload>(payload_json, checkpoint)
    {
        Ok(payload) => payload,
        Err(e) => {
            // A checkpoint that could not be read may succeed on a retry, so its file stays (#2779).
            if !e.keep_checkpoint {
                checkpoint::finish(checkpoint);
            }
            return Err(Failure {
                notice: RECORD_STATE_NOTICE,
                error: e.into_error(),
            });
        }
    };
    // The record call decides its own notice: a config that cannot be loaded never reaches the
    // memory server (#4216).
    record(payload)
        .inspect(|()| checkpoint::finish(checkpoint))
        .inspect_err(|failure| {
            // The resume counted an attempt for this run. A slow server did not use it up (#4338).
            if let Some(path) = checkpoint
                && crate::hook_run::recall_breaker::write::is_transient(&failure.error)
            {
                crate::hook_run::job_lock::give_back_resume_attempt(path);
            }
        })
}

/// The record call, which decides its own notice: a config or a runtime that cannot be set up
/// never reaches the memory server (#4216).
fn run_record_inner(payload: RecordPayload) -> Result<(), Failure> {
    let client = client_for_cwd().map_err(state_failure)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| state_failure(e.into()))?;
    let state_dir = crate::paths::state_dir()
        .inspect_err(|e| {
            crate::agent_notice::record_fixed_with_cause(NO_STATE_NOTICE, e);
        })
        .ok();
    rt.block_on(record_guarded(&client, state_dir.as_deref(), &payload))
        .map_err(record_failure)
}

/// The failure of a record call, with the notice that fits its cause: a transcript that ICM no
/// longer holds is not an outage of the memory server (#4304).
fn record_failure(error: anyhow::Error) -> Failure {
    let notice = if error.downcast_ref::<TranscriptGone>().is_some() {
        TRANSCRIPT_GONE_NOTICE
    } else {
        RECORD_FAILED_NOTICE
    };
    Failure { notice, error }
}

/// A failure before the memory server is contacted, so the notice names the local parts (#4216).
fn state_failure(error: anyhow::Error) -> Failure {
    Failure {
        notice: RECORD_STATE_NOTICE,
        error,
    }
}

/// The memory client for the working directory of this process: the project and the backend
/// come from there.
///
/// # Errors
/// The config cannot be read, no memory backend is active, or its URL is not valid.
pub(crate) fn client_for_cwd() -> anyhow::Result<McpHttpClient> {
    let config_path = crate::paths::config_path()?;
    let config = crate::config::Config::load(&config_path)?;
    let env = crate::scope::matcher::Env::detect_for_config(&config)?;
    let active = crate::scope::evaluate(&config, &env);
    let config_dir = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("config path has no parent"))?;
    let url = crate::memory::memory_url(&config, config_dir, &active)?.into_url()?;
    let cache = llmenv_mcp::mcp_client::SessionCache::for_url(&url);
    Ok(McpHttpClient::new(url, RECORD_TIMEOUT)
        .map_err(|e| anyhow::anyhow!("invalid memory backend URL: {e}"))?
        .with_session_cache(cache))
}

/// [`record_payload`] under the write breaker, so a slow server costs one wait for each breaker
/// window and not one for each event (#4338). With no state folder there is no breaker file, and
/// the call runs without it.
///
/// # Errors
/// `Skipped` while the breaker is open. Otherwise the error of the record call.
pub(crate) async fn record_guarded(
    client: &McpHttpClient,
    state_dir: Option<&std::path::Path>,
    payload: &RecordPayload,
) -> anyhow::Result<()> {
    crate::hook_run::recall_breaker::write::guard_in(
        state_dir,
        record_payload(client, state_dir, payload),
    )
    .await
}

/// Record the event unless its request id was already recorded, and record the id after the call
/// succeeds.
async fn record_payload(
    client: &McpHttpClient,
    state_dir: Option<&std::path::Path>,
    payload: &RecordPayload,
) -> anyhow::Result<()> {
    let guard = Guard::new(state_dir, &payload.session_id, &payload.request_id);
    if guard.as_ref().is_some_and(Guard::already_done) {
        return Ok(());
    }
    let event = with_request_id(&payload.event, &payload.request_id);
    if let Err(e) = dispatch::record(client, &payload.session_id, &event).await {
        return Err(drop_gone_transcript(e, &payload.session_id, state_dir));
    }
    // A success ends the outage of this session, so a later outage gives its own notice (#4295).
    if let Some(dir) = state_dir {
        Outage::new(dir, &payload.session_id).clear();
    }
    if let Some(guard) = &guard {
        guard.done();
    }
    Ok(())
}

/// When ICM says the transcript is gone, remove its links, so the next event does not fail the same
/// way. The error then carries [`TranscriptGone`], which gives the agent its own notice. A failed
/// removal is added to the record error with its cause instead (#4304).
fn drop_gone_transcript(
    error: anyhow::Error,
    icm_session_id: &str,
    state_dir: Option<&std::path::Path>,
) -> anyhow::Error {
    if !format!("{error:#}").contains(&dispatch::record_gone_text(icm_session_id)) {
        return error;
    }
    let dropped = state_dir
        .ok_or_else(|| anyhow::anyhow!("the record job has no state folder"))
        .map(crate::session_log::state::state_path_in)
        .and_then(|path| crate::session_log::state::forget_icm_session_at(&path, icm_session_id));
    match dropped {
        Ok(removed) => {
            tracing::error!(
                session_id = %icm_session_id,
                removed,
                "ICM transcript no longer exists, so its links were removed"
            );
            error.context(TranscriptGone)
        }
        Err(e) => error.context(format!(
            "the links to transcript {icm_session_id} could not be removed: {e:#}"
        )),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod outage_tests;
#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod state_folder_tests;
