//! The plugin versions that `plugin-sync` records and `status plugins` shows.

use std::path::{Path, PathBuf};

use super::MarketplaceSync;
use crate::config::{Config, Pin, PluginRef};
use crate::plugins::cache::{MarketplaceState, read_marketplace_plugins};
use crate::plugins::pins::{self, PinRecord, PinSync};
use crate::plugins::resolve::{ResolvedPlugin, ResolvedPlugins};
use crate::plugins::versions::{self, Seen};

/// Records the version of each synced plugin, and prints the warning for a new major version.
/// It runs last, so the warning is the last text on the screen.
pub(super) fn report_versions(
    cache_root: &Path,
    sync: &MarketplaceSync,
    resolved: &ResolvedPlugins,
) {
    let seen: Vec<Seen> = resolved
        .plugins
        .iter()
        .filter(|p| !sync.skipped.contains(&p.marketplace))
        .filter_map(|p| {
            let seen = seen_of(cache_root, sync, p);
            if seen.is_none() {
                eprintln!(
                    "warning: {}@{}: the version is not checked in this sync",
                    p.plugin, p.marketplace
                );
            }
            seen
        })
        .collect();
    if let Err(e) = warn_crossed(cache_root, resolved, &seen) {
        eprintln!("warning: the plugin versions are not recorded: {e:#}");
    }
}

fn seen_of(cache_root: &Path, sync: &MarketplaceSync, p: &ResolvedPlugin) -> Option<Seen> {
    let dir = sync.locations.get(&p.marketplace)?;
    let (root, commit) = match &p.pin {
        Some(pin) => {
            let record = record_of(cache_root, &p.marketplace, &p.plugin, pin)?;
            let root = record.plugin_root(cache_root, &p.marketplace)?;
            (root, Some(record.commit))
        }
        None => (
            root_of(cache_root, &p.marketplace, dir, &p.plugin)?,
            crate::plugins::cache::git_head(dir).ok(),
        ),
    };
    Some(Seen {
        key: entry_text(p),
        commit,
        label: format!("{}@{}", p.plugin, p.marketplace),
        version: versions::plugin_version(&root),
    })
}

fn warn_crossed(
    cache_root: &Path,
    resolved: &ResolvedPlugins,
    seen: &[Seen],
) -> anyhow::Result<()> {
    let state = crate::adapter::temp_dir::state_root()?;
    let crossed = versions::record_sync(&state, seen)?;
    if crossed.is_empty() {
        return Ok(());
    }
    let mut pins = PinSync::new(cache_root);
    let holds: Vec<Option<String>> = crossed
        .iter()
        .map(|c| {
            let p = resolved.plugins.iter().find(|p| entry_text(p) == c.key)?;
            let source = source_of(resolved, &p.marketplace);
            pins.pin_for(&p.marketplace, source, &p.plugin, &c.old)
                .or_else(|| c.old_commit.clone())
        })
        .collect();
    let warning = versions::warning_text(&crossed, &holds);
    eprintln!("{warning}");
    versions::keep_notice(&state, &warning)
}

fn source_of<'a>(resolved: &'a ResolvedPlugins, marketplace: &str) -> &'a str {
    resolved
        .marketplaces
        .iter()
        .find(|m| m.name == marketplace)
        .map_or("", |m| m.source.as_str())
}

/// Syncs each pinned plugin, and prints one line for each. A pin that fails keeps its old record
/// and does not stop the others.
///
/// # Errors
/// At least one pin did not sync.
pub(super) fn sync_pins(
    cache_root: &Path,
    sync: &MarketplaceSync,
    resolved: &ResolvedPlugins,
) -> anyhow::Result<()> {
    let mut pins = PinSync::new(cache_root);
    let mut failed = Vec::new();
    for p in &resolved.plugins {
        let Some(pin) = &p.pin else { continue };
        if sync.skipped.contains(&p.marketplace) {
            continue;
        }
        let name = format!("{}@{}", p.plugin, p.marketplace);
        let source = source_of(resolved, &p.marketplace);
        let live = sync.locations.get(&p.marketplace);
        let synced = live
            .map_or(Ok(()), |dir| PinSync::check_live(dir))
            .and_then(|()| pins.sync(&p.marketplace, source, &p.plugin, pin));
        match synced {
            Ok(record) => println!("✓ {name} pinned at {pin} [{}]", record.commit),
            Err(e) => {
                eprintln!("✗ {name} (pinned: {pin}): {e:#}");
                failed.push(name);
            }
        }
    }
    if !failed.is_empty() {
        anyhow::bail!("cannot sync the pin of: {}", failed.join(", "));
    }
    Ok(())
}

fn record_of(cache_root: &Path, marketplace: &str, plugin: &str, pin: &Pin) -> Option<PinRecord> {
    pins::read_record(cache_root, marketplace, plugin, pin)
        .map_err(|e| tracing::error!("{e:#}"))
        .ok()?
}

/// The config entry of a plugin, which keys its record.
fn entry_text(p: &ResolvedPlugin) -> String {
    let pin = p
        .pin
        .as_ref()
        .map_or_else(String::new, |pin| format!("@{pin}"));
    format!("{}:{}{pin}", p.marketplace, p.plugin)
}

fn root_of(cache_root: &Path, marketplace: &str, dir: &Path, plugin: &str) -> Option<PathBuf> {
    let entries = read_marketplace_plugins(dir)
        .map_err(|e| tracing::error!("cannot read the manifest of '{marketplace}': {e:#}"))
        .ok()?;
    let entry = entries.iter().find(|e| e.name == plugin)?;
    versions::plugin_root(cache_root, marketplace, dir, entry)
}

/// `plugin@marketplace`, with the installed version and the pin.
pub(super) fn row_name(config: &Config, cache_root: &Path, entry: &PluginRef<'_>) -> String {
    let mut row = format!("{}@{}", entry.plugin, entry.marketplace);
    let version = match &entry.pin {
        Some(pin) => Some(
            record_of(cache_root, entry.marketplace, entry.plugin, pin)
                .and_then(|record| {
                    let root = record.plugin_root(cache_root, entry.marketplace)?;
                    Some(versions::plugin_version(&root).map_or_else(
                        || record.commit.chars().take(8).collect(),
                        |version| version.to_string(),
                    ))
                })
                .unwrap_or_else(|| "not synced".to_owned()),
        ),
        None => installed_version(config, cache_root, entry.marketplace, entry.plugin),
    };
    if let Some(version) = version {
        row = format!("{row} {version}");
    }
    if let Some(pin) = &entry.pin {
        row = format!("{row} (pinned: {pin})");
    }
    row
}

/// The version of a synced plugin, or the short commit of its marketplace when its manifest has
/// none. `None` when the plugin is not synced. It makes no network call.
fn installed_version(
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
