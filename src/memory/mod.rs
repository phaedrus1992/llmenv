//! `llmenv memory` subcommand — inspect ICM memory state (R2).
//!
//! Commands:
//! - `stats`  — record counts by tag/bundle/type
//! - `list`   — list stored memories for the active scope
//! - `diff`   — show what changed since last session
//! - `prune`  — delete old memories of low importance
//! - `consolidate` — merge a large topic, or restore a backup

pub(crate) mod auto_prune;
pub(crate) mod backup;
pub(crate) mod consolidate;
mod listing;
pub(crate) mod project;
pub(crate) mod prune;
pub(crate) mod read;
pub(crate) mod recall_json;
mod scope;
#[cfg(test)]
pub(crate) mod test_server;
pub(crate) mod topics;

use std::time::Duration;

use crate::hook_run::mcp_client::McpHttpClient;

/// CLI timeout — longer than hook timeout since users are waiting.
const CLI_TIMEOUT: Duration = Duration::from_secs(10);

fn connect() -> anyhow::Result<McpHttpClient> {
    connect_with_timeout(CLI_TIMEOUT)
}

/// The scope has no memory backend. Most sessions have none, so a stats poll treats it as
/// absent and does not warn (#3062).
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct NoBackendForScope(String);

/// True when `err` says the scope has no memory backend, not that a backend failed.
pub(crate) fn is_no_backend(err: &anyhow::Error) -> bool {
    err.downcast_ref::<NoBackendForScope>().is_some()
}

fn connect_with_timeout(timeout: Duration) -> anyhow::Result<McpHttpClient> {
    let (config, config_dir, active) = scope::current()?;
    // `into_url` fails only for an inactive endpoint, so every error here is "no backend".
    let url = crate::hook_run::memory_url(&config, &config_dir, &active)?
        .into_url()
        .map_err(|e| NoBackendForScope(format!("{e:#}")))?;
    McpHttpClient::new(url, timeout)
        .map_err(|e| anyhow::anyhow!("invalid memory backend URL: {e:#}"))
}

/// A client for the memory server of `active`, for a command where the user waits.
///
/// # Errors
/// No memory server is active, or its address is not valid.
fn client_for(
    config: &crate::config::Config,
    config_dir: &std::path::Path,
    active: &crate::scope::ActiveScopes,
) -> anyhow::Result<McpHttpClient> {
    let url = crate::hook_run::memory_url(config, config_dir, active)?.into_url()?;
    McpHttpClient::new(url, CLI_TIMEOUT)
        .map_err(|e| anyhow::anyhow!("invalid memory backend URL: {e:#}"))
}

/// The text of an error, safe for a terminal. The memory server and the model write a part of it.
pub(crate) fn safe_error(e: &anyhow::Error) -> String {
    crate::util::strip_unsafe_chars(&format!("{e:#}"))
}

/// Run `work` on its own runtime in another thread, and wait for it. A caller can already be inside
/// a runtime, which cannot block on a second one. The error of `work` is safe for a terminal.
pub(crate) fn blocking<T, F>(work: impl FnOnce() -> F + Send) -> anyhow::Result<T>
where
    T: Send,
    F: Future<Output = anyhow::Result<T>>,
{
    std::thread::scope(|s| {
        s.spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(work())
        })
        .join()
        .map_err(|_| anyhow::anyhow!("a memory server call panicked"))?
        .map_err(|e| anyhow::anyhow!(safe_error(&e)))
    })
}

/// Same as `stats()` but returns the raw JSON string instead of printing it,
/// for programmatic callers. Uses `CLI_TIMEOUT` — for an interactive command
/// where the user is watching and waiting is acceptable.
fn stats_json() -> anyhow::Result<String> {
    let client = connect()?;
    blocking(|| client.call_tool("icm_memory_stats", serde_json::json!({})))
}

/// Same as `stats_json` but with an injectable timeout, for background
/// collectors (the statusline data collector, #836) that must not stall a
/// hot path — materialization, `llmenv export`, or session start — waiting
/// on a slow/unreachable ICM backend. Returns `Err` when no memory backend
/// is active for the current scope or the MCP call fails/times out —
/// callers treat that as "no ICM stats available", not a hard error.
pub(crate) fn stats_json_with_timeout(timeout: Duration) -> anyhow::Result<String> {
    let client = connect_with_timeout(timeout)?;
    blocking(|| client.call_tool("icm_memory_stats", serde_json::json!({})))
}

/// Run the `stats` subcommand: connect to ICM and output memory stats.
pub(crate) fn stats() -> anyhow::Result<()> {
    println!("{}", stats_json()?);
    Ok(())
}

/// The records of each topic of `project`, and of the topics that ICM sends with every project.
async fn project_records(client: &McpHttpClient, project: &str) -> anyhow::Result<read::TopicRead> {
    let mut topics = read::list_topics(client).await?;
    topics.retain(|t| topics::in_project(&t.name, project));
    read::read_topics(client, &topics).await
}

/// The project of `cwd`. A name with no letter and no digit has no part that a topic can hold, and
/// icm then matches every topic, so it is an error.
fn named_project(cwd: &std::path::Path) -> anyhow::Result<String> {
    let project = project::session_project(cwd)?;
    anyhow::ensure!(
        project.chars().any(char::is_alphanumeric),
        "llmenv cannot use the project name {project:?} of this folder. Fix: run the command \
         inside a project folder"
    );
    Ok(project)
}

/// The records of the project that the working directory belongs to.
///
/// # Errors
/// The project cannot be named, or a read fails. A read of every project would show other
/// projects' memories, so the command stops instead (#2688).
fn scope_records() -> anyhow::Result<read::TopicRead> {
    let client = connect()?;
    let project = named_project(&std::env::current_dir()?)?;
    blocking(|| project_records(&client, &project))
        .map_err(|e| anyhow::anyhow!("cannot read the memories of {project}: {e:#}"))
}

/// Run the `list` subcommand: list stored memories for the active scope.
pub(crate) fn list() -> anyhow::Result<()> {
    println!("{}", listing::render_list(&scope_records()?));
    Ok(())
}

/// Run the `diff` subcommand: compare the project's records with the last `diff` run, by id.
pub(crate) fn diff() -> anyhow::Result<()> {
    let snapshot_path = crate::paths::state_dir()?.join(listing::DIFF_SNAPSHOT);
    let read = scope_records()?;
    let previous = listing::read_snapshot(&snapshot_path)?;
    match &previous {
        None => println!(
            "No previous snapshot to diff against. Saved current state as baseline.{}",
            listing::not_compared(&read)
        ),
        Some(previous) => println!("{}", listing::render_diff(previous, &read)),
    }
    let baseline = listing::next_baseline(previous.unwrap_or_default(), &read);
    listing::write_snapshot(&snapshot_path, &baseline)
}

/// Run the `prune` subcommand: delete the old memories of low importance.
pub(crate) fn prune(mode: prune::PruneMode) -> anyhow::Result<()> {
    prune::run(mode)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::{NoBackendForScope, is_no_backend};

    #[test]
    fn a_missing_backend_is_no_backend_and_a_failed_call_is_not() {
        let missing = anyhow::Error::new(NoBackendForScope("no backend".to_owned()));
        assert!(is_no_backend(&missing));
        assert!(!is_no_backend(&anyhow::anyhow!("MCP call timed out")));
    }

    // #2253: ICM's own default project is the working folder of the server, so llmenv picks the
    // topics itself.
    #[tokio::test]
    async fn the_records_come_from_the_topics_of_the_project() {
        use super::test_server::{FakeIcm, record};
        let icm = FakeIcm::start(vec![
            record("mine", "context-p", "high", 1),
            record("identity", "preferences", "high", 1),
            record("theirs", "context-q", "high", 1),
        ])
        .await;
        let read = super::project_records(&icm.client(), "p").await.unwrap();
        let ids: Vec<&str> = read.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["mine", "identity"]);
        assert_eq!(icm.calls("icm_memory_recall").len(), 2);
    }
}
