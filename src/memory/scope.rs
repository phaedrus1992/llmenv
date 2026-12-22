//! The config, the active scopes, and the memory entries of one memory command.

use std::path::PathBuf;

use crate::hook_run::mcp_client::McpHttpClient;

pub(super) struct MemoryScope {
    pub config: crate::config::Config,
    pub config_dir: PathBuf,
    pub active: crate::scope::ActiveScopes,
    /// The entries of the root config and of the firing bundles.
    pub memory: Vec<crate::config::Memory>,
}

impl MemoryScope {
    /// Resolve the scope of the current process.
    ///
    /// # Errors
    /// The config or a bundle cannot be read.
    pub(super) fn load() -> anyhow::Result<Self> {
        let config_path = crate::paths::config_path()?;
        let config = crate::config::Config::load(&config_path)?;
        let config_dir = config_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("config path has no parent"))?
            .to_path_buf();
        let env = crate::scope::matcher::Env::detect_for_config(&config)?;
        let active = crate::scope::evaluate(&config, &env);
        let memory = crate::hook_run::merged_memory(&config, &config_dir, &active)?
            .memory
            .to_vec();
        Ok(Self {
            config,
            config_dir,
            active,
            memory,
        })
    }

    /// The one active memory entry, which names the server.
    pub(super) fn entry(&self) -> Option<&crate::config::Memory> {
        super::auto_prune::single_active(&self.memory, &self.active.tags)
    }

    /// A client for the active memory server.
    ///
    /// # Errors
    /// No memory server is active, or its address is not valid.
    pub(super) fn client(&self) -> anyhow::Result<McpHttpClient> {
        super::client_for(&self.config, &self.config_dir, &self.active)
    }
}
