//! The inputs of the session log of one hook run.

use std::path::Path;

use crate::config::SessionLog;
use crate::hook_run::mcp_client::McpHttpClient;
use crate::session_log::ScopeContext;
use crate::session_log::transcript_queue::prune;
use crate::session_log::transcript_queue::target::Target;

/// Borrowed inputs `run_session_log` needs, grouped to keep the function under
/// the project's positional-parameter limit.
pub(super) struct SessionLogCall<'a> {
    pub(super) log_cfg: &'a SessionLog,
    /// The URL of the memory server. It is set even when no client can be built.
    pub(super) server_url: Option<&'a str>,
    pub(super) claude_session_id: Option<&'a str>,
    pub(super) ctx: &'a ScopeContext,
}

impl SessionLogCall<'_> {
    /// The queue of this session. `None` with no engine session, memory server, or state folder.
    pub(super) fn target(&self) -> Option<Target> {
        let (session, url) = (self.claude_session_id?, self.server_url?);
        let state_dir = super::state_dir_or_log("no transcript record: there is no state folder")?;
        Some(Target::new(state_dir, session, url, self.ctx))
    }
}

/// The URL of the memory server: of `client`, else of the config. A client is not built when the
/// name of the server does not resolve, and the events of that time must wait on disk.
pub(super) fn server_url(
    client: Option<&McpHttpClient>,
    config: &crate::config::Config,
    config_dir: &Path,
    active: &crate::scope::ActiveScopes,
) -> Option<String> {
    match client {
        Some(client) => Some(client.url().to_string()),
        None => super::memory_url(config, config_dir, active)
            .and_then(super::MemoryEndpoint::into_url)
            .ok(),
    }
}

/// Apply the age limit of the transcript queue at a session start, whether or not transcripts
/// are on.
pub(super) fn prune_queue(state_dir: Option<&Path>) {
    if let Some(state_dir) = state_dir {
        prune::run(state_dir);
    }
}
