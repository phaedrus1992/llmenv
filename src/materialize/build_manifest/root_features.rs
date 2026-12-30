//! The `features` table that renderers and plugin resolution read.

use std::path::Path;

use crate::config::{Config, Features};

/// Fold the root-level `config.features` into a merged manifest's
/// `capabilities.features`.
///
/// `build_manifest` gives `merge()` only `config.capabilities`, so a `features:`
/// block at the *root* of `config.yaml` never reaches
/// `manifest.capabilities.features` — yet renderers gate on the manifest
/// (slippage, the built-in `llmenv` skill reference docs, the task-tracker
/// hooks, the `context_mode.mcp_permissions` override). Without this fold those
/// root settings are silently dropped (#987). Root config is the
/// highest-precedence contributor, so its scalars win and its list entries lead.
///
/// The `root` struct is destructured exhaustively on purpose: adding a
/// `Features` field fails to compile here until it's folded, so the manifest
/// can't silently fall back out of sync.
pub(crate) fn fold_root_features(
    root: Option<&crate::config::Features>,
    merged: Option<crate::config::Features>,
) -> Option<crate::config::Features> {
    let Some(root) = root else {
        return merged;
    };
    let crate::config::Features {
        memory,
        throttle,
        codebase_memory,
        context_mode,
        upgrade,
        read_once,
        repeat_detect,
        slippage,
        task_tracker,
        cd_guard,
        launch_proxy,
        sandbox,
    } = root.clone();
    let mut out = merged.unwrap_or_default();

    // Lists: root entries lead, then the merged ones, deduped.
    out.memory = concat_dedup(memory, out.memory);
    out.throttle = concat_dedup(throttle, out.throttle);
    out.codebase_memory = concat_dedup(codebase_memory, out.codebase_memory);
    // Scalars: the root value wins when set, else keep the merged one.
    out.context_mode = context_mode.or(out.context_mode);
    out.upgrade = upgrade.or(out.upgrade);
    out.read_once = read_once.or(out.read_once);
    out.repeat_detect = repeat_detect.or(out.repeat_detect);
    out.slippage = slippage.or(out.slippage);
    out.task_tracker = task_tracker.or(out.task_tracker);
    out.cd_guard = cd_guard.or(out.cd_guard);
    out.launch_proxy = launch_proxy.or(out.launch_proxy);
    out.sandbox = sandbox.or(out.sandbox);

    Some(out)
}

/// Concatenate `lead` before `rest`, then dedup (first-seen order preserved).
pub(crate) fn concat_dedup<T: PartialEq + Clone>(mut lead: Vec<T>, rest: Vec<T>) -> Vec<T> {
    lead.extend(rest);
    crate::util::dedup(&mut lead);
    lead
}

/// Whether `features` enables context-mode.
pub(crate) fn context_mode_on(features: Option<&Features>) -> bool {
    features
        .and_then(|f| f.context_mode.as_ref())
        .is_some_and(|c| c.enabled)
}

/// Whether context-mode is on after the root table and `merged`, the table of the merged bundles.
pub(crate) fn context_mode_with(config: &Config, merged: Option<&Features>) -> bool {
    context_mode_on(fold_root_features(config.features.as_ref(), merged.cloned()).as_ref())
}

/// [`context_mode_with`] for a caller that has no manifest: it merges the bundles that fire here.
///
/// # Errors
/// The scopes cannot be read, or the bundles do not merge.
pub(crate) fn context_mode_of_config(config: &Config, config_dir: &Path) -> anyhow::Result<bool> {
    let env = crate::scope::matcher::Env::detect_for_config(config)?;
    let active = crate::scope::evaluate(config, &env);
    let firing = crate::bundle_select::firing_bundles(&config.bundle, &active, None);
    let refs = crate::bundle_select::build_bundle_refs(config_dir, &active, &firing);
    if refs.is_empty() {
        return Ok(config.context_mode_enabled());
    }
    let manifest = super::manifest_from_refs(config, &refs)?;
    Ok(context_mode_with(
        config,
        manifest.capabilities.features.as_ref(),
    ))
}

/// [`context_mode_of_config`] for doctor, which reports a merge failure in its own check. The
/// answer then comes from `config.yaml` alone.
pub(crate) fn context_mode_for_doctor(config: &Config) -> bool {
    crate::paths::config_dir()
        .and_then(|dir| context_mode_of_config(config, &dir))
        .unwrap_or_else(|e| {
            tracing::warn!("context_mode is read from config.yaml only: {e:#}");
            config.context_mode_enabled()
        })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
