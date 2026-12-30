//! The environment variables of one materialized engine folder.

use std::path::Path;

use super::{
    ClaudeCodeAdapter, CodexAdapter, claude_state_env, inherit_codex_state,
    reject_invalid_var_names,
};
use crate::adapter::AgentAdapter;
use crate::config::Config;
use crate::merge::MergedManifest;

/// The env vars that the adapter wants exported: the adapter's own, the Claude Code version, the
/// bundle `env` map, and the durable state folders of Claude Code.
pub(super) fn collect_env_vars(
    adapter: &dyn AgentAdapter,
    manifest: &MergedManifest,
    config: &Config,
    adapter_root: &Path,
    cache_path: &Path,
) -> anyhow::Result<Vec<(String, String)>> {
    // The state dir is a stable sibling of the hashed config dir, so the adapter can set
    // per-hash temp vars (#630) and durable plugin/env-var relocation vars (#632 / #175 / #490).
    let state_dir = crate::materialize::state::state_dir(adapter_root);
    let mut env_vars = adapter.env_vars(cache_path, &state_dir)?;
    // Claude Code does not export its version to the hooks, so llmenv passes it (#2898).
    if adapter.name() == "claude-code" {
        env_vars.extend(crate::adapter::claude_code::version::env_vars());
    }
    // A later contributor overrides an earlier one (enforced by merge_capabilities precedence).
    for (key, value) in &manifest.capabilities.env {
        env_vars.push((key.clone(), value.clone()));
    }
    if adapter.name() == ClaudeCodeAdapter.name() {
        env_vars.extend(claude_state_env(
            config,
            adapter_root,
            &state_dir,
            cache_path,
            super::root_features::context_mode_on(manifest.capabilities.features.as_ref()),
        )?);
    } else if adapter.name() == CodexAdapter.name() {
        inherit_codex_state(&state_dir, cache_path);
    }
    // Defense-in-depth (#67): validate var names at the source, not only at the final emission
    // loop, so no path can smuggle a name that breaks the `export NAME=...` shell contract.
    reject_invalid_var_names(&env_vars)?;
    Ok(env_vars)
}
