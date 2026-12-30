//! The inputs of the session log of one hook run.

use std::path::Path;

use crate::config::SessionLog;
use crate::session_log::ScopeContext;
use crate::session_log::transcript_queue::prune;
use crate::session_log::transcript_queue::target::Target;
use llmenv_mcp::mcp_client::McpHttpClient;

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
        None => crate::memory::memory_url(config, config_dir, active)
            .and_then(crate::memory::MemoryEndpoint::into_url)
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

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::*;

    #[test]
    fn the_url_of_a_built_client_is_the_server_url() {
        let url = "http://127.0.0.1:9/mcp".to_string();
        let client = McpHttpClient::test_new(url.clone(), Duration::from_secs(1)).unwrap();
        let config: crate::config::Config = serde_yaml::from_str("{}").unwrap();
        let active = crate::scope::ActiveScopes::default();
        let got = server_url(Some(&client), &config, Path::new("/nonexistent"), &active);
        assert_eq!(got, Some(url));
    }

    #[test]
    fn a_session_with_a_server_has_a_queue_target() {
        let log_cfg = SessionLog::default();
        let ctx = ScopeContext {
            tags: Vec::new(),
            bundles: Vec::new(),
            project: None,
            cwd: String::new(),
            adapter: String::new(),
            llmenv_version: String::new(),
            claude_code_version: String::new(),
        };
        let call = SessionLogCall {
            log_cfg: &log_cfg,
            server_url: Some("http://127.0.0.1:9/mcp"),
            claude_session_id: Some("s1"),
            ctx: &ctx,
        };
        assert!(call.target().is_some());
    }

    #[test]
    fn a_session_start_deletes_an_old_queue_notice() {
        let dir = tempfile::tempdir().unwrap();
        let notice = dir.path().join("transcript-queue-old.notice");
        std::fs::write(&notice, "").unwrap();
        let file = std::fs::File::options().write(true).open(&notice).unwrap();
        file.set_modified(SystemTime::now() - prune::KEEP - Duration::from_secs(60))
            .unwrap();

        prune_queue(Some(dir.path()));

        assert!(!notice.exists());
    }
}
