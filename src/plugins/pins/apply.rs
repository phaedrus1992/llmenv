//! The render path of the pins. It makes no network call: it reads the records that
//! `plugin-sync` wrote.

use std::path::{Path, PathBuf};

use super::assemble::{Part, assembled_folder};
use super::sweep::stamp;
use super::{clone_path, read_record, record_path};
use crate::plugins::resolve::{ResolvedMarketplace, ResolvedPlugin};

/// The cause of a dropped plugin. The notice adds the fix.
const NOT_SYNCED: &str = "its pinned version is not synced";

/// Puts the pinned copy of each pinned plugin in place: the marketplace gets an assembled folder,
/// and the plugin gets its pinned path and commit. A plugin whose copy is not usable is dropped,
/// so the unpinned copy never loads in its place. It returns each dropped plugin with the cause.
pub(crate) fn apply_pins(
    cache_root: &Path,
    marketplaces: &mut [ResolvedMarketplace],
    plugins: &mut Vec<ResolvedPlugin>,
) -> Vec<(String, String, String)> {
    let mut dropped = Vec::new();
    for marketplace in marketplaces.iter_mut() {
        let mut parts = Vec::new();
        plugins.retain(|p| {
            if p.pin.is_none() || p.marketplace != marketplace.name {
                return true;
            }
            match part_of(cache_root, p) {
                Some(part) => {
                    parts.push(part);
                    true
                }
                None => {
                    dropped.push((
                        p.plugin.clone(),
                        p.marketplace.clone(),
                        NOT_SYNCED.to_owned(),
                    ));
                    false
                }
            }
        });
        if parts.is_empty() {
            continue;
        }
        if let Err(e) = put_in_place(cache_root, marketplace, plugins, &parts) {
            tracing::error!("cannot pin in marketplace '{}': {e:#}", marketplace.name);
            let cause = "its pinned version cannot be put in place (see the log)".to_owned();
            plugins.retain(|p| {
                let gone = p.pin.is_some() && p.marketplace == marketplace.name;
                if gone {
                    dropped.push((p.plugin.clone(), p.marketplace.clone(), cause.clone()));
                }
                !gone
            });
        }
    }
    // A pinned plugin of a marketplace that did not sync has no folder to go into.
    plugins.retain(|p| {
        let lost = p.pin.is_some() && !marketplaces.iter().any(|m| m.name == p.marketplace);
        if lost {
            let cause = "its marketplace is not synced".to_owned();
            dropped.push((p.plugin.clone(), p.marketplace.clone(), cause));
        }
        !lost
    });
    dropped
}

fn part_of(cache_root: &Path, plugin: &ResolvedPlugin) -> Option<Part> {
    let pin = plugin.pin.as_ref()?;
    let record = read_record(cache_root, &plugin.marketplace, &plugin.plugin, pin)
        .map_err(|e| tracing::error!("{e:#}"))
        .ok()??;
    let Some(root) = record.plugin_root(cache_root, &plugin.marketplace) else {
        tracing::error!(
            "the pinned clone of {}@{} at {} is not usable",
            plugin.plugin,
            plugin.marketplace,
            record.commit
        );
        return None;
    };
    if let Some(path) = record_path(cache_root, &plugin.marketplace, &plugin.plugin, pin) {
        stamp(&path);
    }
    Some(Part {
        plugin: plugin.plugin.clone(),
        clone: clone_path(cache_root, &plugin.marketplace, &record.commit)?,
        commit: record.commit,
        root,
    })
}

fn put_in_place(
    cache_root: &Path,
    marketplace: &mut ResolvedMarketplace,
    plugins: &mut [ResolvedPlugin],
    parts: &[Part],
) -> anyhow::Result<()> {
    let live = marketplace
        .install_location
        .clone()
        .ok_or_else(|| anyhow::anyhow!("the marketplace is not synced"))?;
    let token = marketplace.head.as_deref().unwrap_or(&live);
    let folder = assembled_folder(
        cache_root,
        &marketplace.name,
        &PathBuf::from(&live),
        token,
        parts,
    )?;
    if let Some(hash_folder) = folder.parent() {
        stamp(hash_folder);
    }
    for plugin in plugins.iter_mut() {
        if plugin.marketplace != marketplace.name {
            continue;
        }
        let Some(part) = parts.iter().find(|p| p.plugin == plugin.plugin) else {
            continue;
        };
        plugin.install_path = Some(part.root.to_string_lossy().into_owned());
        plugin.git_commit_sha = Some(part.commit.clone());
    }
    marketplace.install_location = Some(folder.to_string_lossy().into_owned());
    marketplace.live_location = Some(live);
    Ok(())
}
