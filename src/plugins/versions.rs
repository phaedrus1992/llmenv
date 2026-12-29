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
/// The lock of the record file. A sync and a session start both load it, change it, and save it.
const LOCK_FILE: &str = "plugin-versions.lock";
/// The layout number of the record file.
const RECORD_FORMAT: u32 = 1;
/// A record or a manifest larger than this is not read.
const MAX_BYTES: u64 = 1024 * 1024;

/// One plugin of a sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    /// The text of the config entry, which keys the record.
    pub(crate) key: String,
    /// The commit of the copy that this sync uses.
    pub(crate) commit: Option<String>,
    /// `plugin@marketplace`.
    pub(crate) label: String,
    pub(crate) version: Option<Version>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    format: u32,
    /// Text, because `semver` is built without serde.
    versions: BTreeMap<String, Option<String>>,
    /// The commit of each entry at its last sync.
    #[serde(default)]
    commits: BTreeMap<String, String>,
    /// The warnings that the next agent session has not had yet.
    notice: Option<String>,
}

/// A plugin that crossed a major version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Crossed {
    pub(crate) key: String,
    pub(crate) label: String,
    pub(crate) old: Version,
    pub(crate) new: Version,
    /// The commit of the last sync.
    pub(crate) old_commit: Option<String>,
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
    let path = crate::plugins::cache::plugin_manifest(root)?;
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

/// Stores the versions of `seen`, and returns the plugins that crossed a major version since
/// the last sync. The same write keeps their warning for the next agent session, so an
/// interrupted sync does not lose it. A record with content that cannot be used starts again.
///
/// # Errors
/// The record cannot be read or written.
pub(crate) fn record_sync(state_dir: &Path, seen: &[Seen]) -> anyhow::Result<Vec<Crossed>> {
    let _lock = lock(state_dir)?;
    let mut record = match load(state_dir) {
        Ok(record) => record,
        // Bad content never gets better, so it starts again. Another read error can pass.
        Err(e) if is_bad_content(&e) => {
            eprintln!("warning: the plugin version record starts again: {e:#}");
            Record::default()
        }
        Err(e) => return Err(e.context("Fix: check the owner and the mode of the file")),
    };
    let mut crossed = Vec::new();
    for plugin in seen {
        let old = record.versions.get(&plugin.key).and_then(Option::as_deref);
        if let (Some(old), Some(new)) = (old.and_then(|v| Version::parse(v).ok()), &plugin.version)
            && crosses_major(&old, new)
        {
            crossed.push(Crossed {
                key: plugin.key.clone(),
                label: plugin.label.clone(),
                old,
                new: new.clone(),
                old_commit: record.commits.get(&plugin.key).cloned(),
            });
        }
        record.versions.insert(
            plugin.key.clone(),
            plugin.version.as_ref().map(ToString::to_string),
        );
        if let Some(commit) = &plugin.commit {
            record.commits.insert(plugin.key.clone(), commit.clone());
        }
    }
    if !crossed.is_empty() {
        add_notice(&mut record, &warning_text(&crossed, &[]));
    }
    save(state_dir, &mut record)?;
    Ok(crossed)
}

/// Whether the record was read and cannot be used: it does not parse, is not UTF-8, or is too
/// large.
fn is_bad_content(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_none_or(|io| io.kind() == std::io::ErrorKind::InvalidData)
}

fn add_notice(record: &mut Record, warning: &str) {
    record.notice = Some(match record.notice.take() {
        Some(earlier) => format!("{earlier}\n{warning}"),
        None => warning.to_owned(),
    });
}

/// The warning for the plugins that crossed. `pins` gives, for each, the pin that holds the old
/// version.
pub(crate) fn warning_text(crossed: &[Crossed], pins: &[Option<String>]) -> String {
    let noun = if crossed.len() == 1 {
        "plugin"
    } else {
        "plugins"
    };
    let mut text = format!(
        "WARNING: {} {noun} crossed a major version in this sync.",
        crossed.len()
    );
    for (index, plugin) in crossed.iter().enumerate() {
        let pin = pins.get(index).and_then(Option::as_ref);
        text.push_str(&format!(
            "\n  {}  {} -> {}",
            plugin.label, plugin.old, plugin.new
        ));
        if let Some(pin) = pin {
            let entry = plugin.key.split('@').next().unwrap_or(&plugin.key);
            text.push_str(&format!(
                "\n  To stay on the old version, set \"{entry}@{pin}\" and run `llmenv \
                 plugin-sync`."
            ));
        }
    }
    text.push_str("\n  Skills or commands can be gone or renamed.");
    text
}

/// Replaces the kept warning `short` with `full`, which also names the pins. When a session
/// has had `short` already, `full` is kept for the next one.
///
/// # Errors
/// The record cannot be read or written.
pub(crate) fn amend_notice(state_dir: &Path, short: &str, full: &str) -> anyhow::Result<()> {
    let _lock = lock(state_dir)?;
    let mut record = load(state_dir)?;
    match record.notice.take() {
        Some(notice) if notice.contains(short) => {
            record.notice = Some(notice.replacen(short, full, 1));
        }
        other => {
            record.notice = other;
            add_notice(&mut record, full);
        }
    }
    save(state_dir, &mut record)
}

/// The warning that no agent session has had yet. The record drops it, so it shows one time.
///
/// # Errors
/// The record cannot be read or written.
pub(crate) fn take_notice(state_dir: &Path) -> anyhow::Result<Option<String>> {
    // With no record there is no notice, and a session start then writes nothing.
    if read(state_dir)?.is_none() {
        return Ok(None);
    }
    let _lock = lock(state_dir)?;
    let mut record = load(state_dir)?;
    let notice = record.notice.take();
    if notice.is_some() {
        save(state_dir, &mut record)?;
    }
    Ok(notice)
}

/// Hold the record until the returned file drops.
fn lock(state_dir: &Path) -> anyhow::Result<std::fs::File> {
    let path = state_dir.join(LOCK_FILE);
    crate::paths::create_dir_owner_only(state_dir)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    crate::paths::refuse_symlink(&mut options);
    let file = options
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    file.lock()
        .with_context(|| format!("cannot lock {}", path.display()))?;
    Ok(file)
}

fn load(state_dir: &Path) -> anyhow::Result<Record> {
    match read(state_dir)? {
        Some(text) => parse(state_dir, &text),
        None => Ok(Record::default()),
    }
}

/// The text of the record, or `None` when there is no record.
fn read(state_dir: &Path) -> anyhow::Result<Option<String>> {
    let path = state_dir.join(RECORD_FILE);
    llmenv_paths::read_text_bounded(&path, MAX_BYTES)
        .with_context(|| format!("cannot read {}", path.display()))
}

fn parse(state_dir: &Path, text: &str) -> anyhow::Result<Record> {
    let path = state_dir.join(RECORD_FILE);
    serde_json::from_str(text).with_context(|| format!("cannot parse {}", path.display()))
}

fn save(state_dir: &Path, record: &mut Record) -> anyhow::Result<()> {
    let path = state_dir.join(RECORD_FILE);
    record.format = RECORD_FORMAT;
    let text = serde_json::to_string_pretty(record)?;
    crate::paths::create_dir_owner_only(state_dir)?;
    llmenv_paths::write_owner_only_atomic(&path, text.as_bytes())
        .with_context(|| format!("cannot write {}", path.display()))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
