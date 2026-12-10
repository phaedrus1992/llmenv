//! Issues the two transcript MCP calls through the shared `McpHttpClient`.
//! Callers run these inside a current-thread tokio runtime (see `hook_run`).

use serde_json::Value;

use crate::hook_run::mcp_client::McpHttpClient;
use crate::session_log::event::SessionLogEvent;
use crate::session_log::transcript::{
    RECORD_TOOL, SHOW_TOOL, START_TOOL, record_args, show_session_args, start_session_args,
};

/// Start a transcript session; returns its id (the tool's text result, trimmed).
///
/// # Errors
/// Any `call_tool` failure, an empty id, or a non-ASCII id (#509 item 1:
/// defense-in-depth — the id is persisted to `transcript-sessions.json` and
/// later passed as a CLI/process argument elsewhere, so a well-formed id
/// matters even though ICM is a trusted boundary today). Every valid session
/// id (UUID, ULID) is pure ASCII, so rejecting anything else — not just
/// `is_whitespace()`/`is_control()`, which miss Unicode formatting characters
/// like zero-width space or RTL override — closes the gap with no false
/// positives.
pub(crate) async fn start_session(
    client: &McpHttpClient,
    agent: &str,
    project: Option<&str>,
    metadata: &Value,
) -> anyhow::Result<String> {
    let text = client
        .call_tool(START_TOOL, start_session_args(agent, project, metadata))
        .await?;
    let id = session_id_from_reply(text.trim())?;
    if id.is_empty() {
        anyhow::bail!("{START_TOOL} returned an empty session id");
    }
    if !id.is_ascii() || id.chars().any(|c| c.is_whitespace() || c.is_control()) {
        anyhow::bail!("{START_TOOL} returned a malformed session id: {id:?}");
    }
    Ok(id)
}

/// The session id in the reply of `icm_transcript_start_session`. ICM returns a JSON object like
/// `{"session_id":"01KXE..."}`, and it appends a hint line such as `[ICM: 10 tool calls since
/// last store...]` to a reply once a session has made enough calls without a store (#3754). The
/// first JSON value is read and whatever follows it is ignored. A reply that is not JSON is a bare
/// id, for forward compatibility with the backend: its first line is the id.
///
/// # Errors
/// The reply is a JSON object with no string `session_id`, or it starts with `{` or `[` and is
/// not a complete JSON object.
fn session_id_from_reply(raw: &str) -> anyhow::Result<String> {
    // ICM puts the status `ok:` before a reply. It is not part of the id, and a reply with it must
    // reach the JSON check without it (#4304).
    let raw = raw.strip_prefix("ok:").unwrap_or(raw);
    match serde_json::Deserializer::from_str(raw)
        .into_iter::<Value>()
        .next()
    {
        Some(Ok(Value::Object(object))) => object
            .get("session_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "{START_TOOL} returned a reply with no `session_id` string: {raw:?}"
                )
            }),
        // A reply that starts like JSON but is not an object is a damaged reply. It is an error,
        // because the first line would become a wrong id that fails later, far from the cause.
        _ if raw.starts_with(['{', '[']) => Err(anyhow::anyhow!(
            "{START_TOOL} returned a reply that is not a JSON object with a `session_id`: {raw:?}"
        )),
        _ => Ok(raw.lines().next().unwrap_or_default().trim().to_string()),
    }
}

/// The text ICM puts in its tool error when `session_id` is unknown. ICM has no typed
/// not-found code, so this text is the only signal. The id is part of the text: ICM
/// sends `session <id> not found` (icm-mcp `tool_transcript_show`).
fn session_gone_text(session_id: &str) -> String {
    format!("session {session_id} not found")
}

/// The text ICM puts in the error of `icm_transcript_record` for an unknown session:
/// `memory not found: session <id> does not exist`. The show tool words it differently, so each
/// tool has its own text (#4304).
pub(crate) fn record_gone_text(session_id: &str) -> String {
    format!("session {session_id} does not exist")
}

/// Whether ICM still holds a recorded transcript session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Liveness {
    /// ICM returned the session.
    Live,
    /// ICM answered that the session does not exist.
    Gone,
}

/// Ask ICM whether `session_id` still exists.
///
/// A recorded session id is a cache, not proof of liveness (#1090). ICM may
/// have pruned or restarted since it was recorded.
///
/// # Errors
/// A transport failure, or any reply that is not "session <id> not found". ICM being
/// unreachable says nothing about the session, so the caller keeps its link then (#2667).
pub(crate) async fn verify_session(
    client: &McpHttpClient,
    session_id: &str,
) -> anyhow::Result<Liveness> {
    match client
        .call_tool(SHOW_TOOL, show_session_args(session_id))
        .await
    {
        Ok(_) => Ok(Liveness::Live),
        Err(e) if format!("{e:#}").contains(&session_gone_text(session_id)) => Ok(Liveness::Gone),
        Err(e) => Err(e),
    }
}

/// Record one event into `session_id`.
///
/// # Errors
/// Any `call_tool` failure.
pub(crate) async fn record(
    client: &McpHttpClient,
    session_id: &str,
    ev: &SessionLogEvent,
) -> anyhow::Result<()> {
    client
        .call_tool(RECORD_TOOL, record_args(session_id, ev))
        .await?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
