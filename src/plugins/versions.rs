//! The version of each plugin, the record of the last sync, and the warning for a new major
//! version. Design: docs/superpowers/specs/2026-12-22-plugin-version-pins-design.md (#4483).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use semver::Version;
use serde::{Deserialize, Serialize};

use crate::plugins::cache::MarketplacePluginEntry;

/// The record file, in the state folder of the user.
const RECORD_FILE: &str = "plugin-versions.json";
/// The layout number of the record file.
const RECORD_FORMAT: u32 = 1;
/// A record or a manifest larger than this is not read.
const MAX_BYTES: u64 = 1024 * 1024;

/// One plugin of a sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The text of the config entry, which keys the record.
    pub(crate) key: String,
    /// `plugin@marketplace`.
    pub(crate) label: String,
    pub(crate) version: Option<Version>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    format: u32,
    /// Text, because `semver` is built without serde.
    versions: BTreeMap<String, Option<String>>,
    /// The warning that the next agent session has not had yet.
    notice: Option<String>,
}

/// The folder of the plugin that `entry` names, or `None` when llmenv has no copy of it.
/// `marketplace_dir` is the folder of the marketplace that holds the entry.
pub(crate) fn plugin_root(
    cache_root: &Path,
    marketplace: &str,
    marketplace_dir: &Path,
    entry: &MarketplacePluginEntry,
) -> Option<PathBuf> {
    if crate::plugins::cache::is_external_plugin_source(&entry.source) {
        return crate::plugins::cache::sync_plugin_entry(cache_root, marketplace, entry, false)
            .ok()
            .map(|state| state.install_location);
    }
    // A command or npm source has no folder here, so the join below finds nothing.
    let root = std::fs::canonicalize(marketplace_dir.join(&entry.source)).ok()?;
    let base = std::fs::canonicalize(marketplace_dir).ok()?;
    root.starts_with(base).then_some(root)
}

/// The `version` of the plugin manifest under `root`. `None` when there is none, or when it is
/// not a full semver version.
pub(crate) fn plugin_version(root: &Path) -> Option<Version> {
    let path = [".claude-plugin/plugin.json", "plugin.json"]
        .into_iter()
        .map(|name| root.join(name))
        .find(|path| path.is_file())?;
    let text = match llmenv_paths::read_text_bounded(&path, MAX_BYTES) {
        Ok(text) => text?,
        Err(e) => {
            tracing::error!("cannot read {}: {e}", path.display());
            return None;
        }
    };
    let manifest: serde_json::Value = serde_json::from_str(&text).ok()?;
    Version::parse(manifest.get("version")?.as_str()?).ok()
}

/// Whether the change from `old` to `new` can remove or rename what a plugin offers. A 0.x
/// version puts such changes in the minor number.
fn crosses_major(old: &Version, new: &Version) -> bool {
    old.major != new.major || (old.major == 0 && old.minor != new.minor)
}

/// Stores the versions of `seen`, and returns the warning for the plugins that crossed a major
/// version since the last sync.
///
/// # Errors
/// The record cannot be read or written.
pub(crate) fn record_sync(state_dir: &Path, seen: &[Seen]) -> anyhow::Result<Option<String>> {
    let mut record = load(state_dir)?;
    let mut lines = Vec::new();
    for plugin in seen {
        let old = record.versions.get(&plugin.key).and_then(Option::as_deref);
        if let (Some(old), Some(new)) = (old.and_then(|v| Version::parse(v).ok()), &plugin.version)
            && crosses_major(&old, new)
        {
            lines.push(format!("  {}  {old} -> {new}", plugin.label));
        }
        record.versions.insert(
            plugin.key.clone(),
            plugin.version.as_ref().map(ToString::to_string),
        );
    }
    let warning = (!lines.is_empty()).then(|| warning_text(&lines));
    if let Some(text) = &warning {
        record.notice = Some(text.clone());
    }
    save(state_dir, &record)?;
    Ok(warning)
}

fn warning_text(lines: &[String]) -> String {
    let (count, noun) = (
        lines.len(),
        if lines.len() == 1 {
            "plugin"
        } else {
            "plugins"
        },
    );
    format!(
        "WARNING: {count} {noun} crossed a major version in this sync.\n{}\n  Skills or commands \
         can be gone or renamed.",
        lines.join("\n")
    )
}

/// The warning that no agent session has had yet. The record drops it, so it shows one time.
///
/// # Errors
/// The record cannot be read or written.
pub(crate) fn take_notice(state_dir: &Path) -> anyhow::Result<Option<String>> {
    let mut record = load(state_dir)?;
    let notice = record.notice.take();
    if notice.is_some() {
        save(state_dir, &record)?;
    }
    Ok(notice)
}

fn load(state_dir: &Path) -> anyhow::Result<Record> {
    let path = state_dir.join(RECORD_FILE);
    let text = llmenv_paths::read_text_bounded(&path, MAX_BYTES)
        .with_context(|| format!("cannot read {}. Fix: remove the file", path.display()))?;
    let Some(text) = text else {
        return Ok(Record::default());
    };
    serde_json::from_str(&text)
        .with_context(|| format!("cannot parse {}. Fix: remove the file", path.display()))
}

fn save(state_dir: &Path, record: &Record) -> anyhow::Result<()> {
    let path = state_dir.join(RECORD_FILE);
    let text = serde_json::to_string_pretty(&Record {
        format: RECORD_FORMAT,
        versions: record.versions.clone(),
        notice: record.notice.clone(),
    })?;
    crate::paths::create_dir_owner_only(state_dir)?;
    crate::paths::write_owner_only(&path, text.as_bytes())
        .with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
