//! The user commands that run after llmenv writes an engine config folder (#4502).

use std::path::Path;

use crate::adapter::AgentAdapter;
use crate::config::Config;
use crate::materialize::manifest::CacheManifest;
use crate::merge::MergedManifest;
use crate::scope::ActiveScopes;
use llmenv_config::PostMaterialize;

mod process;
use process::run_one;

const MAX_TIMEOUT_SECS: u32 = 300;
/// The variables that name the config folder of an engine.
const FOLDER_VARS: [&str; 3] = [
    "CLAUDE_CONFIG_DIR",
    "CRUSH_GLOBAL_CONFIG",
    "OPENCODE_CONFIG_DIR",
];

/// Check the entries of one source, `context`.
///
/// # Errors
/// An entry has no name or program, an unknown engine, or a time limit outside 1 to 300.
pub(crate) fn validate(context: &str, entries: &[PostMaterialize]) -> anyhow::Result<()> {
    for entry in entries {
        let name = &entry.name;
        anyhow::ensure!(
            !name.is_empty(),
            "{context}: a post_materialize entry has no name"
        );
        anyhow::ensure!(
            entry.command.first().is_some_and(|p| !p.is_empty()),
            "{context}: post_materialize '{name}' has no command. Set `command` to a list that \
             starts with a program."
        );
        let known = crate::adapter::known_engine_ids();
        if let Some(engine) = entry.engines.iter().find(|e| !known.contains(e)) {
            anyhow::bail!(
                "{context}: post_materialize '{name}' names the unknown engine '{engine}'. \
                 Known engines: {}.",
                known.join(", ")
            );
        }
        anyhow::ensure!(
            entry
                .timeout_secs
                .is_none_or(|t| (1..=MAX_TIMEOUT_SECS).contains(&t)),
            "{context}: post_materialize '{name}': timeout_secs must be 1 to {MAX_TIMEOUT_SECS}"
        );
    }
    Ok(())
}

/// The commands of config.yaml run first, then those of the bundles in merge order. A bundle
/// entry has a `bundle_origin`, and the sort keeps the order inside each half.
pub(crate) fn config_first(mut entries: Vec<PostMaterialize>) -> Vec<PostMaterialize> {
    entries.sort_by_key(|e| e.bundle_origin.is_some());
    entries
}

/// Put the commands of the top-level list of config.yaml before those of the bundles. Each command
/// of config.yaml gets the config folder as its origin.
///
/// # Errors
/// An entry of the list is not valid, or the config folder is not known.
pub(crate) fn add_from_config(
    config: &Config,
    manifest: &mut MergedManifest,
) -> anyhow::Result<()> {
    validate("config.yaml", &config.post_materialize)?;
    validate(
        "config.yaml capabilities",
        &config.capabilities.post_materialize,
    )?;
    let commands = &mut manifest.capabilities.post_materialize;
    commands.splice(0..0, config.post_materialize.iter().cloned());
    if commands.iter().any(|e| e.bundle_origin.is_none()) {
        let config_dir = crate::paths::config_dir()?;
        for entry in commands.iter_mut().filter(|e| e.bundle_origin.is_none()) {
            entry.bundle_origin = Some(config_dir.clone());
        }
    }
    Ok(())
}

/// Run the commands of `manifest` for the folder that `adapter` wrote. The folder records its
/// content hash only after each command passed, so an interrupted run does not count as current.
///
/// # Errors
/// A command cannot start, fails, or passes its time limit.
pub(crate) fn run_after_build(
    adapter: &dyn AgentAdapter,
    manifest: &MergedManifest,
    active: &ActiveScopes,
    adapter_root: &Path,
    folder: &Path,
) -> anyhow::Result<()> {
    let engine = adapter.name().replace('-', "_");
    // `when` is read here, not before the content hash, so each hash covers the same list.
    let mut entries = manifest
        .capabilities
        .post_materialize
        .iter()
        .filter(|e| e.engines.is_empty() || e.engines.contains(&engine))
        .filter(|e| e.when.is_empty() || e.when.iter().any(|t| active.tags.contains(t)))
        .peekable();
    if entries.peek().is_none() {
        return Ok(());
    }
    let state_dir = crate::materialize::state::state_dir(adapter_root);
    let mut env: Vec<(String, String)> = adapter
        .env_vars(folder, &state_dir)?
        .into_iter()
        .filter(|(key, _)| FOLDER_VARS.contains(&key.as_str()))
        .collect();
    env.push(("LLMENV_ENGINE".to_string(), engine.clone()));
    env.push(("LLMENV_PROJECT".to_string(), project(active)));
    let hash = replace_hash(folder, String::new())?;
    entries.try_for_each(|entry| run_one(entry, folder, &env))?;
    if let Some(hash) = hash {
        replace_hash(folder, hash)?;
    }
    Ok(())
}

/// The id of the deepest active project scope, or an empty string.
fn project(active: &ActiveScopes) -> String {
    active
        .scopes
        .iter()
        .filter(|s| s.kind == "project")
        .max_by_key(|s| s.project_root.as_ref().map_or(0, |r| r.as_os_str().len()))
        // A NUL byte cannot go into an environment variable.
        .map(|s| s.id.replace('\0', ""))
        .unwrap_or_default()
}

/// Write `hash` into the cache manifest of `folder`, and return the hash that it replaced.
fn replace_hash(folder: &Path, hash: String) -> anyhow::Result<Option<String>> {
    let Some(mut recorded) = CacheManifest::read(folder)? else {
        return Ok(None);
    };
    let old = std::mem::replace(&mut recorded.content_hash, hash);
    recorded.write(folder)?;
    Ok(Some(old))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
