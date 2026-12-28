//! The sender run of the background process: the clients of each memory server, then the queue.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;

use super::backlog::Backlog;
use super::send::{SEND_TIMEOUT, Sender};
use super::{folder, outage, prune, server_key};
use crate::hook_run::mcp_client::{McpHttpClient, SessionCache};
use crate::mcp::resolve::{ResolvedKind, resolve_mcps};

const PAUSE: Duration = Duration::from_millis(200);
/// One run ends after this time, so a slow server does not hold the drain lock without end.
pub(crate) const BUDGET: Duration = Duration::from_secs(300);
/// A group of tool events waits this long for more events.
pub(crate) const GROUP_AGE: Duration = Duration::from_secs(60);

/// Send the queued events, and return how many went out. No queue folder means that nothing
/// waits.
///
/// # Errors
/// The config cannot be loaded, or the queue cannot be read.
pub(crate) fn run(
    state_dir: &Path,
    budget: Duration,
    group_age: Duration,
) -> anyhow::Result<usize> {
    if !folder(state_dir).exists() {
        return Ok(0);
    }
    prune::run(state_dir);
    let (servers, unreachable) = clients()?;
    let sender = Sender {
        state_dir,
        servers: &servers,
        old_links: crate::session_log::state::state_path_in(state_dir),
        now: crate::hook_run::session_state::unix_now(),
        pause: PAUSE,
        budget,
        group_age,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the runtime of the transcript sender")?;
    let (sent, mut failed) = runtime.block_on(sender.run())?;
    // A server that gives no client, such as a name that does not resolve, is an outage too.
    if !unreachable.is_empty() {
        let backlog = Backlog::read(state_dir);
        failed |= unreachable
            .iter()
            .any(|key| backlog.events.contains_key(key));
    }
    if let Some(notice) = outage::notice(state_dir, sent, failed, sender.now) {
        crate::agent_notice::record_logged(notice);
    }
    // The server answers, so the store jobs that wait can run now (#2804).
    if sent > 0 {
        crate::hook_run::checkpoint::resume_saved_stores(
            state_dir,
            crate::hook_run::checkpoint::now_secs(),
            crate::hook_run::respawn::respawn_job,
        );
    }
    Ok(sent)
}

/// One client for each memory entry of the config and of every bundle, by server key, and the
/// keys that have no client. The entries do not depend on the folder of this process.
///
/// # Errors
/// The config cannot be loaded or merged.
pub(crate) fn clients() -> anyhow::Result<(BTreeMap<String, McpHttpClient>, BTreeSet<String>)> {
    let config_path = crate::paths::config_path()?;
    let config = crate::config::Config::load(&config_path)?;
    let env = crate::scope::matcher::Env::detect_for_config(&config)?;
    let active = crate::scope::evaluate(&config, &env);
    let config_dir = config_path.parent().context("config path has no parent")?;
    let entries = crate::hook_run::every_memory_entry(&config, config_dir, &active);
    let mut servers = BTreeMap::new();
    let mut unreachable = BTreeSet::new();
    for (entry, host) in &entries {
        // Each entry is resolved with its own tags, so an entry of another network counts too.
        let tags = entry.when.iter().cloned().collect();
        let resolved = resolve_mcps(&[], std::slice::from_ref(entry), host, &tags);
        let url = resolved.ok().and_then(|mcps| {
            mcps.into_iter().find_map(|m| match m.kind {
                ResolvedKind::Remote { url, .. } => Some(url),
                ResolvedKind::Stdio { .. } => None,
            })
        });
        let Some(url) = url else {
            tracing::error!("cannot resolve the memory server {}", entry.server_host);
            continue;
        };
        let key = server_key(&url);
        let cache = SessionCache::for_url(&url);
        match McpHttpClient::new(url, SEND_TIMEOUT) {
            Ok(client) => {
                servers.insert(key, client.with_session_cache(cache));
            }
            Err(e) => {
                tracing::error!("no client for a memory server: {e}");
                unreachable.insert(key);
            }
        }
    }
    Ok((servers, unreachable))
}
