//! Resolves configured plugin collections into concrete, render-ready entries
//! for the active host.
//!
//! Selection mirrors bundles and MCP servers: a [`crate::config::PluginCollection`]
//! is selected when any of its `tags` intersect the active scope tag set. The
//! union of all selected collections' plugins (deduplicated, in stable order) is
//! what an adapter wires up. Each plugin carries its originating marketplace and
//! the set of referenced marketplaces is resolved alongside so adapters can emit
//! both the plugin list and the marketplace registry.

use std::collections::{BTreeSet, HashSet};

use crate::config::{Config, Marketplace, Pin, parse_plugin_ref};

/// A fully resolved plugin ready for an adapter to render. Carries the
/// originating marketplace and plugin name split out from the
/// `<marketplace>:<plugin>` config form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct ResolvedPlugin {
    /// Marketplace name (left half of the config `marketplace:plugin` string).
    pub marketplace: String,
    /// Plugin name (right half).
    pub plugin: String,
    /// Name of the collection that first selected this plugin, for provenance
    /// in `plugin ls`.
    pub collection: String,
    /// Absolute on-disk path to the plugin payload for externally-sourced plugins
    /// (those whose `source` in marketplace.json is a git URL, not a relative path).
    /// `None` for first-party plugins (payload lives inside the marketplace clone).
    /// Filled in after `sync_plugin_payloads` runs; resolution leaves it empty.
    pub install_path: Option<String>,
    /// Full git commit SHA of the installed payload. `None` for first-party plugins.
    pub git_commit_sha: Option<String>,
    /// The version that the config holds the plugin at.
    pub pin: Option<Pin>,
}

impl ResolvedPlugins {
    /// The configured source of a marketplace, or an empty text when it is not selected.
    pub(crate) fn source_of(&self, marketplace: &str) -> &str {
        self.marketplaces
            .iter()
            .find(|m| m.name == marketplace)
            .map_or("", |m| m.source.as_str())
    }
}

/// A marketplace referenced by at least one selected plugin, ready to render
/// into an adapter's marketplace registry.
///
/// `install_location` and `head` are filled in after the marketplace is synced
/// into the cache (see [`crate::plugins::cache`]); resolution leaves them empty
/// because it does no I/O. They participate in the materialized scope hash so a
/// marketplace update re-renders the scope.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResolvedMarketplace {
    pub name: String,
    pub source: String,
    /// Absolute on-disk path to load the marketplace from. Empty until synced.
    pub install_location: Option<String>,
    /// Content token (git HEAD sha) of the synced marketplace. `None` for local
    /// path sources or before syncing.
    pub head: Option<String>,
    /// The live clone, when `install_location` is an assembled folder that links into it.
    pub live_location: Option<String>,
}

/// The render-ready result of resolving plugins for the active host: the
/// deduplicated plugin list plus the marketplaces those plugins reference.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedPlugins {
    /// Selected plugins, deduplicated by `(marketplace, plugin)`, in stable
    /// order (collection declaration order, then plugin declaration order).
    pub(crate) plugins: Vec<ResolvedPlugin>,
    /// Marketplaces referenced by `plugins`, in declaration order, deduplicated.
    pub(crate) marketplaces: Vec<ResolvedMarketplace>,
}

/// Errors raised while resolving plugin config for the active host.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ResolveError {
    #[error(
        "plugin '{plugin}' has a different pin in plugin-collection '{first}' and in '{second}'. \
         Fix: use the same pin in both"
    )]
    ConflictingPins {
        plugin: String,
        first: String,
        second: String,
    },
    #[error("plugin-collection '{collection}': invalid plugin '{plugin}': {reason}")]
    InvalidPluginRef {
        collection: String,
        plugin: String,
        reason: crate::config::PluginRefError,
    },
    #[error(
        "plugin-collection '{collection}': plugin '{plugin}' references unknown marketplace '{marketplace}'"
    )]
    UnknownMarketplace {
        collection: String,
        plugin: String,
        marketplace: String,
    },
}

/// Joins the pin of a later collection with the plugin that an earlier one selected. A pin wins
/// over no pin. `collections` names the one that holds the pin, and the one that adds `pin`.
fn merge_pin(
    plugins: &mut [ResolvedPlugin],
    marketplace: &str,
    name: &str,
    pin: Pin,
    collections: (&str, &str),
) -> Result<(), ResolveError> {
    let Some(first) = plugins
        .iter_mut()
        .find(|p| p.marketplace == marketplace && p.plugin == name)
    else {
        return Ok(());
    };
    match &first.pin {
        None => first.pin = Some(pin),
        Some(held) if *held == pin => {}
        Some(_) => {
            return Err(ResolveError::ConflictingPins {
                plugin: format!("{marketplace}:{name}"),
                first: collections.0.to_owned(),
                second: collections.1.to_owned(),
            });
        }
    }
    Ok(())
}

/// Inject the built-in context-mode marketplace + plugin into the resolved set
/// when `features.context_mode.enabled` (#490). Mutates `plugins`/`seen_plugin`/
/// `referenced` in place; returns whether the synthetic marketplace must be
/// appended (true only when the user did not declare a `context-mode` marketplace).
///
/// Logs when the user also declared the plugin manually (redundant) — at
/// `warn!` when `warn_on_redundant` (an interactive, user-invoked caller like
/// `regenerate`), or `debug!` otherwise (a hot-path caller like the
/// statusline, which would otherwise repeat the warning on every render;
/// #1551).
fn inject_context_mode(
    config: &Config,
    enabled: bool,
    plugins: &mut Vec<ResolvedPlugin>,
    seen_plugin: &mut HashSet<(String, String)>,
    referenced: &mut HashSet<String>,
    warn_on_redundant: bool,
) -> bool {
    // Built-in context-mode feature (#490): inject the canonical marketplace +
    // plugin when enabled, unless the user already declared it (user wins on
    // source). context-mode is a *plugin* (its hooks need ${CLAUDE_PLUGIN_ROOT}),
    // so it rides the normal plugin path — not ICM's remote-MCP mechanism.
    if !enabled {
        return false;
    }
    let key = (
        crate::config::CONTEXT_MODE_MARKETPLACE.to_string(),
        crate::config::CONTEXT_MODE_PLUGIN.to_string(),
    );
    if seen_plugin.insert(key) {
        referenced.insert(crate::config::CONTEXT_MODE_MARKETPLACE.to_string());
        plugins.push(ResolvedPlugin {
            marketplace: crate::config::CONTEXT_MODE_MARKETPLACE.to_string(),
            plugin: crate::config::CONTEXT_MODE_PLUGIN.to_string(),
            collection: "context_mode (built-in)".to_string(),
            ..Default::default()
        });
    } else {
        // The user manually declared context-mode:context-mode in a
        // plugin-collection AND enabled features.context_mode. The built-in
        // already wires it — the manual entry is redundant. Note so the user
        // can drop it (harmless, but confusing config drift otherwise).
        const MSG: &str = "features.context_mode is enabled and you also declared \
             'context-mode:context-mode' in a plugin-collection — the \
             built-in feature wires context-mode automatically, so the manual \
             plugin-collection entry is redundant and can be removed.";
        if warn_on_redundant {
            tracing::warn!("{MSG}");
        } else {
            tracing::debug!("{MSG}");
        }
    }
    // The built-in marketplace is emitted from config.marketplace below only
    // if the user declared it. If they didn't, we must add it ourselves.
    !config
        .marketplace
        .iter()
        .any(|m| m.name == crate::config::CONTEXT_MODE_MARKETPLACE)
}

/// [`resolve_plugins_with`] with the flag of `config.yaml`, for the tests.
#[cfg(test)]
fn resolve_plugins(
    config: &Config,
    active_tags: &BTreeSet<String>,
) -> Result<ResolvedPlugins, ResolveError> {
    resolve_plugins_with(config, active_tags, config.context_mode_enabled(), true)
}

/// Select and resolve all plugin collections for the active host. `context_mode` adds the
/// built-in plugin, and the caller reads it from the merged bundles.
///
/// `active_tags` is the union of tags emitted by matching scopes. Collections
/// are visited in declaration order; the plugins of each selected collection are
/// flattened into the output. A plugin appearing in more than one selected
/// collection is rendered once (first occurrence wins for provenance). The set
/// of marketplaces referenced by the resolved plugins is collected in
/// marketplace declaration order.
///
/// `warn_on_redundant` controls the log level for a redundant manual
/// `context-mode:context-mode` declaration (see [`inject_context_mode`]) —
/// pass `true` from an interactive, user-invoked caller (`regenerate`) and
/// `false` from a hot-path caller that runs on every invocation (the
/// statusline; #1551).
///
/// # Errors
/// Returns the first [`ResolveError`]: a malformed `marketplace:plugin` string,
/// or a plugin referencing a marketplace not declared at the top level.
/// (Validation catches these too, but resolution must not silently emit garbage
/// when called on a config that bypassed validation.)
pub(crate) fn resolve_plugins_with(
    config: &Config,
    active_tags: &BTreeSet<String>,
    context_mode: bool,
    warn_on_redundant: bool,
) -> Result<ResolvedPlugins, ResolveError> {
    let by_name: std::collections::HashMap<&str, &Marketplace> = config
        .marketplace
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();

    let mut plugins: Vec<ResolvedPlugin> = Vec::new();
    let mut seen_plugin: HashSet<(String, String)> = HashSet::new();
    let mut referenced: HashSet<String> = HashSet::new();
    // The collection that supplied each pin, for the conflict error.
    let mut pinned_by: std::collections::HashMap<(String, String), String> = Default::default();

    for collection in &config.plugin_collection {
        if !collection.when.iter().any(|t| active_tags.contains(t)) {
            continue;
        }
        for plugin in &collection.plugins {
            let entry =
                parse_plugin_ref(plugin).map_err(|reason| ResolveError::InvalidPluginRef {
                    collection: collection.name.clone(),
                    plugin: plugin.clone(),
                    reason,
                })?;
            let (marketplace, name) = (entry.marketplace, entry.plugin);
            if !by_name.contains_key(marketplace) {
                return Err(ResolveError::UnknownMarketplace {
                    collection: collection.name.clone(),
                    plugin: plugin.clone(),
                    marketplace: marketplace.to_string(),
                });
            }
            let key = (marketplace.to_string(), name.to_string());
            if !seen_plugin.insert(key) {
                if let Some(pin) = entry.pin {
                    let held = pinned_by
                        .entry((marketplace.to_string(), name.to_string()))
                        .or_insert_with(|| collection.name.clone());
                    merge_pin(
                        &mut plugins,
                        marketplace,
                        name,
                        pin,
                        (held, &collection.name),
                    )?;
                }
                continue;
            }
            referenced.insert(marketplace.to_string());
            if entry.pin.is_some() {
                let key = (marketplace.to_string(), name.to_string());
                pinned_by.insert(key, collection.name.clone());
            }
            plugins.push(ResolvedPlugin {
                marketplace: marketplace.to_string(),
                plugin: name.to_string(),
                collection: collection.name.clone(),
                pin: entry.pin,
                ..Default::default()
            });
        }
    }

    let inject_builtin_marketplace = inject_context_mode(
        config,
        context_mode,
        &mut plugins,
        &mut seen_plugin,
        &mut referenced,
        warn_on_redundant,
    );

    // Emit referenced marketplaces in config declaration order so output is
    // stable and diff-friendly regardless of plugin discovery order.
    let mut marketplaces: Vec<ResolvedMarketplace> = config
        .marketplace
        .iter()
        .filter(|m| referenced.contains(&m.name))
        .map(|m| ResolvedMarketplace {
            name: m.name.clone(),
            source: m.source.clone(),
            install_location: None,
            head: None,
            live_location: None,
        })
        .collect();
    if inject_builtin_marketplace {
        marketplaces.push(ResolvedMarketplace {
            name: crate::config::CONTEXT_MODE_MARKETPLACE.to_string(),
            source: crate::config::CONTEXT_MODE_SOURCE.to_string(),
            install_location: None,
            head: None,
            live_location: None,
        });
    }

    Ok(ResolvedPlugins {
        plugins,
        marketplaces,
    })
}

#[cfg(test)]
mod context_mode_tests;
#[cfg(test)]
mod tests;
