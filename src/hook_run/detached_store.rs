//! Detaches the WebFetch/WebSearch ICM memory store call into a background
//! child process so a PostToolUse hook returns immediately instead of blocking
//! on the MCP network round trip. `handle_web_fetch_post_tool_use` in
//! `hook_run/mod.rs` is the parent-side launcher; `run_icm_store` is the child
//! entrypoint, wired to the hidden `llmenv icm-store` command.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::hook_run::checkpoint;
use crate::hook_run::idempotency::Guard;
use crate::hook_run::mcp_client::McpHttpClient;
use crate::hook_run::recall_breaker::write;
use crate::mcp::resolve::MEMORY_MCP_NAME;

/// Payload fields the parent adds for idempotency (#2397). The child removes them before the ICM
/// call, since they are not arguments of `icm_memory_store`.
pub(crate) const REQUEST_ID_FIELD: &str = "llmenv_request_id";
pub(crate) const REQUEST_KEY_FIELD: &str = "llmenv_request_key";

/// A job with this field holds the arguments of a call that the agent made, and they go to ICM
/// with no change (#2804).
const RAW_ARGS_FIELD: &str = "llmenv_raw_args";

/// Texts that the engine gives when a call did not reach the server. A call that ICM refused
/// has another text, and only the agent can correct it.
const UNREACHABLE: [&str; 14] = [
    "is not connected",
    "Unable to connect",
    "The operation timed out",
    "ECONNREFUSED",
    "ECONNRESET",
    "ETIMEDOUT",
    "EHOSTUNREACH",
    "ENETUNREACH",
    "ENOTFOUND",
    "-32000: Connection closed",
    "-32001: Request timed out",
    "Not connected",
    "fetch failed",
    "socket connection was closed",
];

/// Save an `icm_memory_store` call of the agent that did not reach the server, so that a later
/// job stores it. `payload` is the input of the `PostToolUseFailure` hook.
/// The state folder is asked for only when there is a call to save.
pub(in crate::hook_run) fn save_failed_store(
    payload: &serde_json::Value,
    state_dir: impl FnOnce() -> Option<PathBuf>,
) {
    let tool = payload["tool_name"].as_str().unwrap_or_default();
    let error = payload["error"].as_str().unwrap_or_default();
    let args = &payload["tool_input"];
    // The job goes to the memory server of llmenv, so a call to another server is not saved.
    if tool != format!("mcp__{MEMORY_MCP_NAME}__icm_memory_store")
        || !args.is_object()
        || !UNREACHABLE.iter().any(|text| error.contains(text))
    {
        return;
    }
    let inputs = serde_json::json!({ RAW_ARGS_FIELD: args });
    let mut job = checkpoint::Checkpoint::new(
        checkpoint::JobKind::IcmStore,
        inputs,
        payload["session_id"].as_str(),
    );
    // No run happened yet, so the job keeps each of its tries.
    job.attempts = 0;
    let written = state_dir().map(|dir| checkpoint::write(&dir, &job));
    crate::agent_notice::record(match written {
        Some(Ok(Some(_))) => {
            "llmenv saved this memory and stores it when the memory server answers. Do not \
             store it again."
        }
        other => {
            tracing::error!("a failed memory store is not saved: {other:?}");
            "llmenv could not save this memory. Store it again when the memory server answers."
        }
    });
}

/// Per-call network timeout for the detached child's ICM memory store call.
const STORE_TIMEOUT: Duration = Duration::from_secs(5);

/// Child entrypoint: parse the `{content, topic, importance}` stdin payload,
/// resolve the active memory backend the same way a hook process would, and
/// store the memory. There's no terminal to write to, so on error this logs via
/// `tracing::error!` and the parent (`handle_web_fetch_post_tool_use`) points
/// the child's stderr at a bounded log — `error!` rather than `warn!` because
/// a narrower `RUST_LOG` filter drops a `warn!`, but never an `error!` (#1133).
///
/// Emits a `[LLMENV_DETACHED] icm-store` trace line with wall time, CPU time,
/// and exit status when `LLMENV_TRACE_TIMING` is set (#3014).
///
/// # Errors
/// Malformed payload, no active memory backend, an invalid backend URL, or
/// the MCP call itself failing.
pub fn run_icm_store(payload_json: &str, checkpoint: Option<&Path>) -> anyhow::Result<()> {
    let t0 = std::time::Instant::now();
    // The error is logged here and not in `run_icm_store_with`: a test of that function would
    // otherwise reach this callsite outside a subscriber and break the capture test below.
    let result = match checkpoint {
        // A second job on one checkpoint stops while the first runs, and the first settles it
        // (#4040).
        Some(path) => crate::hook_run::job_lock::run_locked(
            &crate::hook_run::job_lock::beside(path),
            checkpoint::JobKind::IcmStore,
            Some(path),
            || run_icm_store_with(payload_json, checkpoint, run_icm_store_inner),
        )
        .and_then(|ran| ran.unwrap_or(Ok(()))),
        None => run_icm_store_with(payload_json, checkpoint, run_icm_store_inner),
    };
    crate::trace::emit_detached_trace(&crate::trace::DetachedJob {
        kind: "icm-store",
        request_id: crate::trace::json_str(payload_json, REQUEST_ID_FIELD).as_deref(),
        started: t0,
        exit: i32::from(result.is_err()),
    });
    result.inspect_err(|e| {
        // The child runs alone, so the notice reaches the agent through the spool (#3398).
        crate::agent_notice::record_fixed_with_cause(
            "llmenv: a memory was not stored in ICM. Fix: run `llmenv doctor` to check the memory \
             server. The cause is in the llmenv log.",
            e,
        );
    })
}

/// [`run_icm_store`] with the store call injected, so a test needs no memory backend.
fn run_icm_store_with(
    payload_json: &str,
    checkpoint: Option<&Path>,
    store: impl FnOnce(serde_json::Value) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    // The parent can fail to pipe all of the payload, so the checkpoint backs it up.
    let parsed = checkpoint::inputs_or_checkpoint::<serde_json::Value>(payload_json, checkpoint);
    // A checkpoint that could not be read may succeed on a retry, so its file stays (#2779).
    let unparseable = parsed.as_ref().err().is_some_and(|e| !e.keep_checkpoint);
    let result = parsed
        .map_err(checkpoint::InputsError::into_error)
        .and_then(store);
    match &result {
        // A payload that does not parse cannot succeed on a retry, so its checkpoint goes too.
        Ok(()) => checkpoint::finish(checkpoint),
        Err(e) => {
            if unparseable {
                checkpoint::finish(checkpoint);
            } else if let Some(path) = checkpoint.filter(|_| write::is_transient(e)) {
                // The resume counted an attempt for this run. A slow server did not use it up.
                crate::hook_run::job_lock::give_back_resume_attempt(path);
            }
        }
    }
    result
}

fn run_icm_store_inner(args: serde_json::Value) -> anyhow::Result<()> {
    let config_path = crate::paths::config_path()?;
    let config = crate::config::Config::load(&config_path)?;
    let env = crate::scope::matcher::Env::detect_for_config(&config)?;
    let active = crate::scope::evaluate(&config, &env);
    let config_dir = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("config path has no parent"))?;
    let url = crate::hook_run::memory_url(&config, config_dir, &active)?.into_url()?;
    let cache = crate::hook_run::mcp_client::SessionCache::for_url(&url);
    let client = McpHttpClient::new(url, STORE_TIMEOUT)
        .map_err(|e| anyhow::anyhow!("invalid memory backend URL: {e}"))?
        .with_session_cache(cache);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let state_dir = crate::paths::state_dir()
        .inspect_err(|e| {
            crate::agent_notice::record_fixed_with_cause(
                "llmenv: the memory store has no state folder, so it skips the duplicate check \
                 and a memory can be stored twice. Fix: set HOME, or set LLMENV_STATE_DIR to a \
                 valid absolute path. The cause is in the llmenv log.",
                e,
            );
        })
        .ok();
    rt.block_on(store_once(&client, state_dir.as_deref(), args))
}

/// Store `args` unless the request id they carry was already stored, and record the id after the
/// call succeeds. The id also goes to ICM as the keyword `request:<id>`, so a server-side dedup can
/// use it once rtk-ai/icm accepts a request id (#2397).
async fn store_once(
    client: &McpHttpClient,
    state_dir: Option<&Path>,
    mut args: serde_json::Value,
) -> anyhow::Result<()> {
    if let Some(raw) = args.get_mut(RAW_ARGS_FIELD).map(serde_json::Value::take) {
        write::guard_in(state_dir, client.call_tool("icm_memory_store", raw)).await?;
        return Ok(());
    }
    let mut take = |field: &str| {
        args.as_object_mut()
            .and_then(|o| o.remove(field))
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    };
    let id = take(REQUEST_ID_FIELD);
    let key = take(REQUEST_KEY_FIELD);
    let guard = Guard::new(state_dir, &key, &id);
    if guard.as_ref().is_some_and(Guard::already_done) {
        return Ok(());
    }
    if !id.is_empty() {
        args["keywords"] = serde_json::json!([format!("request:{id}")]);
    }
    // The write breaker keeps a slow server from costing one timeout for each queued store (#4338).
    write::guard_in(state_dir, client.call_tool("icm_memory_store", args)).await?;
    if let Some(guard) = &guard {
        guard.done();
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
