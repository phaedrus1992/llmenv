//! The breaker for memory write calls (#4338).
//!
//! A write job that waits out its timeout on a slow server adds load to that server. After
//! `FAILURE_THRESHOLD` slow writes in a row, the breaker opens and the write jobs skip the call.
//! A skipped job keeps its checkpoint on disk, and the transcript drain runs it later. The state
//! machine is the one of the recall breaker, with its own state file.

use std::future::Future;
use std::path::{Path, PathBuf};

use crate::agent_notice;
use crate::hook_run::mcp_client::ToolError;

use super::{FAILURE_THRESHOLD, OPEN_FOR, Skipped, State, after, is_open, load, save};

const STATE_FILE: &str = "write-breaker.json";

/// The state file of the write breaker, under `state_dir`.
pub(crate) fn path_in(state_dir: &Path) -> PathBuf {
    state_dir.join(STATE_FILE)
}

/// True when `error` shows a server that is slow or not reachable: a request timeout or a refused
/// connection.
pub(crate) fn is_server_slow(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<reqwest::Error>()
            .is_some_and(|e| e.is_timeout() || e.is_connect())
            // The proxy note keeps the send error one level down.
            || cause
                .downcast_ref::<llmenv_mcp::proxy_note::ProxyNoted>()
                .is_some_and(|noted| is_server_slow(noted.inner()))
    })
}

/// True when a job failed for a reason that a later run can fix: the server is slow, or the open
/// breaker skipped the call. The job did not fail because of its own input, so the attempt is not
/// used up.
pub(crate) fn is_transient(error: &anyhow::Error) -> bool {
    is_server_slow(error) || error.chain().any(<dyn std::error::Error>::is::<Skipped>)
}

/// [`guard_write`] with the breaker file under `state_dir`. With no state folder there is no
/// breaker file, and `call` runs without the breaker.
///
/// # Errors
/// Returns `Skipped` while the breaker is open. Otherwise returns the error from `call`.
pub(crate) async fn guard_in<F, T>(state_dir: Option<&Path>, call: F) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    match state_dir {
        Some(dir) => guard_write(&path_in(dir), call).await,
        None => call.await,
    }
}

/// The breaker of one server of the transcript queue, with a state file of its own. Every
/// failure counts except a refusal by the server, which shows that the server answers.
///
/// # Errors
/// Returns `Skipped` while the breaker is open. Otherwise returns the error from `call`.
pub(crate) async fn guard_server<F, T>(
    state_dir: &Path,
    server_key: &str,
    call: F,
) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    let path = state_dir.join(format!("write-breaker-{server_key}.json"));
    guard_with(&path, |e| !e.is::<ToolError>(), call).await
}

/// Runs one write call under the breaker. While the breaker is open, `call` does not run and the
/// result is `Skipped`. A success closes the breaker, and a slow-server error counts as a failure.
/// Any other error leaves the breaker as it is: the server answered, so it is not the cause.
///
/// A state file that cannot be read or written does not stop the write. The problem is reported
/// to the agent, and the call runs with a closed breaker.
///
/// # Errors
/// Returns `Skipped` while the breaker is open. Otherwise returns the error from `call`.
async fn guard_write<F, T>(path: &Path, call: F) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    guard_with(path, is_server_slow, call).await
}

async fn guard_with<F, T>(
    path: &Path,
    counts: fn(&anyhow::Error) -> bool,
    call: F,
) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    let now = u64::try_from(crate::hook_run::session_state::unix_now()).unwrap_or(0);
    let before = load(path, now).unwrap_or_else(|e| {
        agent_notice::record(problem_notice(
            "cannot be read, so writes run without it",
            &e,
        ));
        State::default()
    });
    if is_open(&before, now) {
        return Err(Skipped.into());
    }
    let result = call.await;
    let ok = match &result {
        Ok(_) => true,
        Err(e) if counts(e) => false,
        Err(_) => return result,
    };
    let next = after(&before, ok, now);
    if next != before
        && let Err(e) = save(path, &next)
    {
        agent_notice::record(problem_notice("was not saved", &e));
    }
    if opened(&before, &next, now) {
        tracing::error!("write breaker opened after {FAILURE_THRESHOLD} slow write calls");
        agent_notice::record(trip_notice());
    }
    result
}

/// True for the call that opens the window, and for no other call.
fn opened(before: &State, after: &State, now: u64) -> bool {
    is_open(after, now) && !is_open(before, now)
}

/// The notice for the write that opened the breaker.
fn trip_notice() -> String {
    format!(
        "llmenv: memory writes are skipped for {} seconds after {FAILURE_THRESHOLD} slow calls in \
         a row. The queued writes stay on disk and run later. Fix: run `llmenv doctor` to check \
         the memory server.",
        OPEN_FOR.as_secs()
    )
}

/// The notice for a breaker state problem, with the fix.
fn problem_notice(what: &str, error: &anyhow::Error) -> String {
    tracing::error!(error = %format!("{error:#}"), "write breaker {what}");
    format!(
        "llmenv: the memory write breaker {what}: {error:#}. Fix: run `llmenv doctor` to check \
         the state directory."
    )
}

/// A timeout error from a real request: the server accepts the connection and never answers.
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
pub(crate) async fn timeout_error_for_test() -> anyhow::Error {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(50))
        .build()
        .unwrap();
    let err = client.get(url).send().await.unwrap_err();
    anyhow::Error::new(err).context("POST for icm_memory_store")
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
