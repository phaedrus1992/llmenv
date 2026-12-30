//! Circuit breaker for recall calls (#3896).
//!
//! Each hook runs as its own process, so the failure count lives in a state file. After
//! `FAILURE_THRESHOLD` failed recalls in a row, the breaker opens for `OPEN_FOR`, and recall
//! is skipped without a network call. The first call after the window tries again. A
//! success closes the breaker at once.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::agent_notice;

use crate::hook_run::recall_deadline::{Deadline, within};

/// Consecutive failed recalls that open the breaker. Each failure waits out one call timeout,
/// so three bound the cost of a dead server to three waits per window.
const FAILURE_THRESHOLD: u32 = 3;

/// How long an open breaker skips recall. Five minutes covers a burst of hooks, and a server
/// that comes back is retried within the same session.
const OPEN_FOR: Duration = Duration::from_secs(300);

const STATE_FILE: &str = "recall-breaker.json";

/// The persisted breaker. `open_until_unix` is zero when the breaker is closed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    consecutive_failures: u32,
    open_until_unix: u64,
}

#[cfg(not(test))]
mod flags {
    use std::sync::atomic::AtomicBool;

    static FLOW_TELLS: AtomicBool = AtomicBool::new(false);
    static TRIPPED: AtomicBool = AtomicBool::new(false);

    /// Set by a flow that tells an outage itself, so a trip gives no second notice.
    pub(super) fn flow_tells() -> &'static AtomicBool {
        &FLOW_TELLS
    }

    /// Set when a call of this process opens the breaker.
    pub(super) fn tripped() -> &'static AtomicBool {
        &TRIPPED
    }
}

/// The same flags for each test thread, because tests share one process under `cargo test`.
#[cfg(test)]
mod flags {
    use std::sync::atomic::AtomicBool;

    fn new() -> &'static AtomicBool {
        Box::leak(Box::new(AtomicBool::new(false)))
    }

    thread_local! {
        static FLOW_TELLS: &'static AtomicBool = new();
        static TRIPPED: &'static AtomicBool = new();
    }

    pub(super) fn flow_tells() -> &'static AtomicBool {
        FLOW_TELLS.with(|flag| *flag)
    }

    pub(super) fn tripped() -> &'static AtomicBool {
        TRIPPED.with(|flag| *flag)
    }
}

/// The caller reads [`tripped`] after its recalls and tells the agent itself.
pub(crate) fn leave_trip_to_flow() {
    flags::flow_tells().store(true, Ordering::SeqCst);
}

/// Whether a call of this process opened the breaker.
pub(crate) fn tripped() -> bool {
    flags::tripped().load(Ordering::SeqCst)
}

/// Returned in place of a recall call while the breaker is open. The caller counts it as
/// neither a success nor a failure.
#[derive(Debug, thiserror::Error)]
#[error("memory recall is skipped while the breaker is open")]
pub(crate) struct Skipped;

/// The state file for a hook's recall client. A state directory that cannot be resolved turns
/// the breaker off, with a notice, so recall still runs.
pub(crate) fn default_path() -> Option<PathBuf> {
    match llmenv_paths::state_dir() {
        Ok(dir) => Some(dir.join(STATE_FILE)),
        Err(e) => {
            agent_notice::record(notice_problem(
                "is off, because the state directory cannot be found",
                &e,
            ));
            None
        }
    }
}

/// Reads the state. A missing file means a closed breaker. A corrupt file, an unreadable file,
/// or a window that ends further away than `OPEN_FOR` is an error, so the caller can report it.
fn load(path: &Path, now: u64) -> anyhow::Result<State> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
        Err(e) => {
            return Err(e).with_context(|| format!("cannot read {}", path.display()));
        }
    };
    let state: State = serde_json::from_slice(&bytes)
        .with_context(|| format!("{} is not a valid breaker state", path.display()))?;
    if state.open_until_unix > now.saturating_add(OPEN_FOR.as_secs()) {
        anyhow::bail!(
            "{} holds a window longer than {} s",
            path.display(),
            OPEN_FOR.as_secs()
        );
    }
    Ok(state)
}

/// Writes the state. A failed write leaves the old file in place, and the next call tries again.
///
/// # Errors
/// Returns an error when the state cannot be encoded or the file cannot be written.
fn save(path: &Path, state: &State) -> anyhow::Result<()> {
    let bytes = serde_json::to_vec(state).context("cannot encode the recall breaker state")?;
    // An atomic write replaces a link at `path` and never writes through it, and two processes
    // never see a half-written file.
    crate::paths::write_owner_only_atomic(path, &bytes).with_context(|| {
        format!(
            "cannot write the recall breaker state to {}",
            path.display()
        )
    })
}

/// True while the breaker skips recall. The window ends at `open_until_unix`, exclusive.
fn is_open(state: &State, now: u64) -> bool {
    now < state.open_until_unix
}

/// The state after one recall outcome at time `now`.
fn after(state: &State, ok: bool, now: u64) -> State {
    if ok {
        return State::default();
    }
    let failures = state.consecutive_failures.saturating_add(1);
    if failures < FAILURE_THRESHOLD {
        return State {
            consecutive_failures: failures,
            open_until_unix: state.open_until_unix,
        };
    }
    State {
        consecutive_failures: 0,
        open_until_unix: now.saturating_add(OPEN_FOR.as_secs()),
    }
}

/// The agent notice for a breaker state problem, with the fix. The caller records it.
fn notice_problem(what: &str, error: &anyhow::Error) -> String {
    tracing::error!(error = %format!("{error:#}"), "recall breaker {what}");
    format!(
        "llmenv: the memory recall breaker {what}: {error:#}. Fix: run `llmenv doctor` to check \
         the state directory."
    )
}

/// Runs one recall call under the breaker. While the breaker is open, `call` does not run and
/// the result is `Skipped`. Otherwise `call` runs, and its outcome moves the breaker.
///
/// A state file that cannot be read, written, or trusted does not stop recall. The problem is
/// reported to the agent, and the call runs with a closed breaker.
///
/// # Errors
/// Returns `Skipped` while the breaker is open. Otherwise returns the error from `call`.
async fn run_guarded<F, T>(path: &Path, deadline: Option<Deadline>, call: F) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    let now = u64::try_from(crate::hook_run::session_state::unix_now()).unwrap_or(0);
    let before = load(path, now).unwrap_or_else(|e| {
        agent_notice::record(notice_problem(
            "cannot be read, so recall runs without it",
            &e,
        ));
        State::default()
    });
    if is_open(&before, now) {
        return Err(Skipped.into());
    }
    // The deadline sits inside the guard, so a call that the budget cuts off still counts as a
    // failed call (#4022).
    let result = within(deadline, call).await;
    let next = after(&before, result.is_ok(), now);
    let saved = (next != before).then(|| save(path, &next));
    if let Some(Err(e)) = saved {
        agent_notice::record(notice_problem("was not saved", &e));
    }
    if let Some(notice) = trip_notice(&before, &next, now) {
        flags::tripped().store(true, Ordering::SeqCst);
        tracing::error!("{notice}");
        // An adaptive flow tells the outage one time in a session (#4648).
        if !flags::flow_tells().load(Ordering::SeqCst) {
            agent_notice::record(notice);
        }
    }
    result
}

/// The notice for the call that opened the window, or `None` for any other call.
fn trip_notice(before: &State, after: &State, now: u64) -> Option<String> {
    (is_open(after, now) && !is_open(before, now)).then(|| {
        format!(
            "llmenv: memory recall is skipped for {} seconds after {FAILURE_THRESHOLD} failed \
             calls in a row. Fix: run `llmenv doctor` to check the memory server.",
            OPEN_FOR.as_secs()
        )
    })
}

/// Runs one recall under the breaker when `path` is set. With no path, `call` runs unguarded.
///
/// # Errors
/// Returns `Skipped` while the breaker is open. Otherwise returns the error from `call`.
pub(crate) async fn guard_recall<F, T>(
    path: Option<&Path>,
    deadline: Option<Deadline>,
    call: F,
) -> anyhow::Result<T>
where
    F: Future<Output = anyhow::Result<T>>,
{
    // Slow calls before this one may have used the whole budget. This call then never reaches
    // the server, so it moves neither the failure count nor the state file.
    if let Some(cut) = deadline.and_then(Deadline::expired_cut) {
        return Err(cut.into());
    }
    match path {
        Some(path) => run_guarded(path, deadline, call).await,
        None => within(deadline, call).await,
    }
}

#[cfg(test)]
mod tests;

pub(crate) mod write;
