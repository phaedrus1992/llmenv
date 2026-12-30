//! The step of the export that writes the folder of each installed engine.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{cache_root, report_adapter_outcome, sync_adapter_auth};
use crate::cli::installed_adapters;
use crate::config::Config;
use crate::scope::ActiveScopes;

/// Materialize the folder of each installed adapter, and add its variables. One adapter that fails
/// does not stop the others (#543).
///
/// # Errors
/// No adapter gives output and at least one failed.
pub(super) fn materialize_adapters(
    config: &Config,
    use_active: &ActiveScopes,
    shared_manifest: &Option<(crate::merge::MergedManifest, PathBuf)>,
    compress: bool,
    vars: &mut BTreeMap<String, String>,
) -> anyhow::Result<()> {
    let cache_dir_root = cache_root(config)?;
    let mut failed_adapters: Vec<&str> = Vec::new();
    let mut any_adapter_eligible = false;
    for adapter in installed_adapters(config) {
        any_adapter_eligible = true;

        let result = match shared_manifest {
            Some((m, cache_root)) => {
                let mut cloned = m.clone();
                crate::cli::materialize_from_manifest(
                    adapter.as_ref(),
                    &mut cloned,
                    cache_root,
                    use_active,
                    config,
                    compress,
                )
            }
            None => {
                crate::throttle::store_active_throttle(None)?;
                Ok(None)
            }
        };

        match result {
            Ok(Some((ref cache_path, ref extra_vars))) => {
                tracing::debug!(
                    adapter = adapter.name(),
                    "materialized agent config at {}",
                    cache_path.display()
                );
                for (k, v) in extra_vars {
                    vars.insert(k.clone(), v.clone());
                }
                // Auth sync: detect in-session login changes and refresh the
                // stable cache. Non-fatal — export must not fail on auth errors.
                sync_adapter_auth(cache_path, &cache_dir_root.join(adapter.name()));
            }
            Ok(None) => {
                tracing::debug!(
                    adapter = adapter.name(),
                    "no bundle content directories — skipping materialize"
                );
            }
            // Non-fatal (#543): one adapter's materialize failure (e.g. Crush
            // rejecting an unsupported hook event) must not take down every
            // other adapter's env vars. A machine with `crush` on PATH but an
            // incompatible bundle would otherwise lose Claude Code output too,
            // breaking the PATH-gating promise that unrelated setups see zero
            // change.
            Err(e) => {
                failed_adapters.push(adapter.name());
                eprintln!(
                    "warning: {} adapter materialization failed (skipping): {e:#}",
                    adapter.name()
                );
            }
        }
    }

    report_adapter_outcome(vars.is_empty(), &failed_adapters, any_adapter_eligible)?;

    Ok(())
}
