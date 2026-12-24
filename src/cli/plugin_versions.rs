//! The plugin versions that `plugin-sync` records and `status plugins` shows.

use std::path::{Path, PathBuf};

use super::MarketplaceSync;
use crate::config::Config;
use crate::plugins::cache::{MarketplaceState, read_marketplace_plugins};
use crate::plugins::resolve::ResolvedPlugin;
use crate::plugins::versions::{self, Seen};

/// Records the version of each synced plugin, and prints the warning for a new major version.
/// It runs last, so the warning is the last text on the screen.
pub(super) fn report_versions(
    cache_root: &Path,
    sync: &MarketplaceSync,
    selected: &[ResolvedPlugin],
) {
    let seen: Vec<Seen> = selected
        .iter()
        .filter_map(|p| {
            let dir = sync.locations.get(&p.marketplace)?;
            let root = root_of(cache_root, &p.marketplace, dir, &p.plugin)?;
            Some(Seen {
                key: format!("{}:{}", p.marketplace, p.plugin),
                label: format!("{}@{}", p.plugin, p.marketplace),
                version: versions::plugin_version(&root),
            })
        })
        .collect();
    let recorded =
        crate::adapter::temp_dir::state_root().and_then(|dir| versions::record_sync(&dir, &seen));
    match recorded {
        Ok(Some(warning)) => eprintln!("{warning}"),
        Ok(None) => {}
        Err(e) => eprintln!("warning: the plugin versions are not recorded: {e:#}"),
    }
}

fn root_of(cache_root: &Path, marketplace: &str, dir: &Path, plugin: &str) -> Option<PathBuf> {
    let entries = read_marketplace_plugins(dir)
        .map_err(|e| tracing::error!("cannot read the manifest of '{marketplace}': {e:#}"))
        .ok()?;
    let entry = entries.iter().find(|e| e.name == plugin)?;
    versions::plugin_root(cache_root, marketplace, dir, entry)
}

/// The version of a synced plugin, or the short commit of its marketplace when its manifest has
/// none. `None` when the plugin is not synced. It makes no network call.
pub(super) fn installed_version(
    config: &Config,
    cache_root: &Path,
    marketplace: &str,
    plugin: &str,
) -> Option<String> {
    let market = config.marketplace.iter().find(|m| m.name == marketplace)?;
    let MarketplaceState {
        install_location,
        head,
    } = crate::plugins::cache::sync_marketplace(cache_root, market, false).ok()?;
    let root = root_of(cache_root, marketplace, &install_location, plugin)?;
    versions::plugin_version(&root)
        .map(|version| version.to_string())
        .or_else(|| head.map(|sha| sha.chars().take(8).collect()))
}
