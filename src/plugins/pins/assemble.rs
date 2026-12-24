//! The assembled folder of a marketplace with pinned plugins: links to the live clone, the
//! pinned plugin folders, and a manifest that points each pinned plugin at its folder.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::plugins::cache;

/// The folder below the cache root that holds the assembled folders.
pub(crate) const ASSEMBLED_DIR: &str = "marketplaces-assembled";
/// The folder in an assembled marketplace that holds the pinned plugins.
pub(super) const PINS_LINKS: &str = ".llmenv-pins";

/// One pinned plugin of an assembled folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Part {
    pub(super) plugin: String,
    pub(super) commit: String,
    /// The pinned clone.
    pub(super) clone: PathBuf,
    /// The plugin folder in that clone.
    pub(super) root: PathBuf,
}

/// The folder for `live` with the pinned plugins of `parts`. It builds the folder when it is not
/// there. `token` is the content token of the live clone.
///
/// # Errors
/// The live manifest cannot be read, it sets `metadata.pluginRoot`, a pinned manifest does not
/// list its plugin, or the folder cannot be written.
pub(super) fn assembled_folder(
    cache_root: &Path,
    marketplace: &str,
    live: &Path,
    token: &str,
    parts: &[Part],
) -> Result<PathBuf> {
    let parent = cache_root
        .join(ASSEMBLED_DIR)
        .join(folder_hash(token, parts));
    let target = parent.join(marketplace);
    if target.is_dir() {
        return Ok(target);
    }
    crate::paths::create_dir_owner_only(&parent)
        .with_context(|| format!("creating {}", parent.display()))?;
    let staging = parent.join(format!(".staging-{}-{marketplace}", std::process::id()));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)
            .with_context(|| format!("removing {}", staging.display()))?;
    }
    let built = build(&staging, live, parts).and_then(|()| {
        std::fs::rename(&staging, &target)
            .with_context(|| format!("renaming into {}", target.display()))
    });
    if built.is_err()
        && let Err(e) = std::fs::remove_dir_all(&staging)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!("cannot remove {}: {e}", staging.display());
    }
    // Another render can build the same folder first.
    match built {
        Err(e) if !target.is_dir() => Err(e),
        _ => Ok(target),
    }
}

/// A different live content or a different set of pinned commits gives a different folder.
fn folder_hash(token: &str, parts: &[Part]) -> String {
    let mut sorted: Vec<(&str, &str)> = parts
        .iter()
        .map(|p| (p.plugin.as_str(), p.commit.as_str()))
        .collect();
    sorted.sort_unstable();
    let mut hasher = Sha256::new();
    hasher.update(token.as_bytes());
    for (plugin, commit) in sorted {
        hasher.update(format!("\0{plugin}\0{commit}").as_bytes());
    }
    let digest = hasher.finalize();
    hex::encode(digest.iter().take(8).copied().collect::<Vec<u8>>())
}

fn build(staging: &Path, live: &Path, parts: &[Part]) -> Result<()> {
    let meta = staging.join(".claude-plugin");
    crate::paths::create_dir_owner_only(staging)
        .and_then(|()| crate::paths::create_dir_owner_only(&meta))
        .and_then(|()| crate::paths::create_dir_owner_only(&staging.join(PINS_LINKS)))
        .with_context(|| format!("creating {}", staging.display()))?;
    link_entries(live, staging, &[".git", ".claude-plugin", PINS_LINKS])?;
    link_entries(&live.join(".claude-plugin"), &meta, &["marketplace.json"])?;
    for part in parts {
        link(&part.root, &staging.join(PINS_LINKS).join(&part.plugin))?;
    }
    let manifest = assembled_manifest(live, parts)?;
    let text = serde_json::to_string_pretty(&manifest)?;
    crate::paths::write_owner_only(&meta.join("marketplace.json"), text.as_bytes())
        .context("writing the assembled manifest")
}

fn link_entries(from: &Path, into: &Path, skip: &[&str]) -> Result<()> {
    let entries = std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))?;
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", from.display()))?;
        let name = entry.file_name();
        if skip.iter().any(|s| name == *s) {
            continue;
        }
        link(&entry.path(), &into.join(name))?;
    }
    Ok(())
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, at).with_context(|| format!("linking {}", at.display()))
}

#[cfg(not(unix))]
fn link(_target: &Path, at: &Path) -> Result<()> {
    anyhow::bail!(
        "cannot pin a plugin on this system: no links for {}",
        at.display()
    )
}

/// The live manifest, with the entry of each pinned plugin taken from its pinned manifest.
fn assembled_manifest(live: &Path, parts: &[Part]) -> Result<Value> {
    let (_, mut manifest) = cache::read_manifest(live)?
        .context("the marketplace has no .claude-plugin/marketplace.json")?;
    if manifest.pointer("/metadata/pluginRoot").is_some() {
        anyhow::bail!("llmenv cannot pin a plugin of a marketplace that sets metadata.pluginRoot");
    }
    let plugins = manifest
        .get_mut("plugins")
        .and_then(Value::as_array_mut)
        .context("the marketplace manifest has no plugin list")?;
    for part in parts {
        let mut entry = pinned_entry(part)?;
        entry["source"] = Value::String(format!("./{PINS_LINKS}/{}", part.plugin));
        let name = Value::String(part.plugin.clone());
        match plugins.iter_mut().find(|p| p.get("name") == Some(&name)) {
            Some(live_entry) => *live_entry = entry,
            None => plugins.push(entry),
        }
    }
    Ok(manifest)
}

fn pinned_entry(part: &Part) -> Result<Value> {
    let (_, manifest) =
        cache::read_manifest(&part.clone)?.context("the pinned marketplace has no manifest")?;
    let name = Value::String(part.plugin.clone());
    manifest
        .get("plugins")
        .and_then(Value::as_array)
        .and_then(|list| list.iter().find(|p| p.get("name") == Some(&name)))
        .cloned()
        .with_context(|| format!("the pinned marketplace does not list '{}'", part.plugin))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn part(plugin: &str, commit: &str) -> Part {
        Part {
            plugin: plugin.to_owned(),
            commit: commit.to_owned(),
            clone: PathBuf::new(),
            root: PathBuf::new(),
        }
    }

    proptest! {
        #[test]
        fn the_hash_ignores_the_order_and_follows_each_commit(
            names in proptest::collection::btree_set("[a-z]{1,8}", 1..5),
            token in "[a-f0-9]{8}",
        ) {
            let parts: Vec<Part> = names.iter().map(|n| part(n, "aa")).collect();
            let mut reversed = parts.clone();
            reversed.reverse();
            prop_assert_eq!(folder_hash(&token, &parts), folder_hash(&token, &reversed));
            let mut changed = parts.clone();
            if let Some(first) = changed.first_mut() {
                first.commit = "bb".to_owned();
            }
            prop_assert_ne!(folder_hash(&token, &parts), folder_hash(&token, &changed));
            prop_assert_ne!(folder_hash(&token, &parts), folder_hash("other", &parts));
        }
    }
}
