//! The sender run of the background process: the clients of each memory server, then the queue.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::Context as _;

use super::outage;
use super::send::{SEND_TIMEOUT, Sender};
use super::{folder, server_key};
use crate::hook_run::mcp_client::{McpHttpClient, SessionCache};
use crate::mcp::resolve::{ResolvedKind, resolve_mcps};

const PAUSE: Duration = Duration::from_millis(200);
/// One run ends after this time, so a slow server does not hold the drain lock without end.
const BUDGET: Duration = Duration::from_secs(300);

/// Send the queued events. No queue folder means that nothing waits.
///
/// # Errors
/// The config cannot be loaded, or the queue cannot be read.
pub(crate) fn run(state_dir: &Path) -> anyhow::Result<()> {
    if !folder(state_dir).exists() {
        return Ok(());
    }
    let servers = clients()?;
    let sender = Sender {
        state_dir,
        servers: &servers,
        old_links: crate::session_log::state::state_path_in(state_dir),
        now: crate::hook_run::session_state::unix_now(),
        pause: PAUSE,
        budget: BUDGET,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the runtime of the transcript sender")?;
    let (_sent, failed) = runtime.block_on(sender.run())?;
    if let Some(notice) = outage::notice(state_dir, failed, sender.now) {
        crate::agent_notice::record_logged(notice);
    }
    Ok(())
}

/// One client for each memory entry of the config and of the firing bundles, by server key.
///
/// # Errors
/// The config cannot be loaded or merged.
pub(crate) fn clients() -> anyhow::Result<BTreeMap<String, McpHttpClient>> {
    let config_path = crate::paths::config_path()?;
    let config = crate::config::Config::load(&config_path)?;
    let env = crate::scope::matcher::Env::detect_for_config(&config)?;
    let active = crate::scope::evaluate(&config, &env);
    let config_dir = config_path.parent().context("config path has no parent")?;
    let merged = crate::hook_run::merged_memory(&config, config_dir, &active)?;
    let mut servers = BTreeMap::new();
    for entry in merged.memory.iter() {
        // Each entry is resolved with its own tags, so an entry of another network counts too.
        let tags = entry.when.iter().cloned().collect();
        let resolved = resolve_mcps(&[], std::slice::from_ref(entry), &merged.host, &tags);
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
            Err(e) => tracing::error!("invalid memory server URL: {e}"),
        }
    }
    Ok(servers)
}
