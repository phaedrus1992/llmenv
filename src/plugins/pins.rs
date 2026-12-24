//! The pinned plugin copies: where they are, and the record of each pin that `plugin-sync`
//! writes and the render path reads. Design:
//! docs/superpowers/specs/2026-12-22-plugin-version-pins-design.md (#4483).

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::config::Pin;

mod apply;
mod assemble;
mod git;
mod sweep;
mod sync;
mod tags;

pub(crate) use apply::apply_pins;
pub(crate) use assemble::ASSEMBLED_DIR;
pub(crate) use sweep::sweep_pins;
pub(crate) use sync::PinSync;

/// The folder below the cache root that holds the clones and the records.
pub(crate) const PINS_DIR: &str = "plugin-pins";
/// The layout number of a record.
const RECORD_FORMAT: u32 = 1;
/// A record larger than this is not read.
const MAX_BYTES: u64 = 64 * 1024;

/// What `plugin-sync` found for one pin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PinRecord {
    pub(crate) format: u32,
    pub(crate) commit: String,
    /// The tag of a version pin.
    pub(crate) tag: Option<String>,
    pub(crate) version: Option<String>,
    /// The plugin folder, relative to the clone. Empty for the root of the clone.
    pub(crate) plugin_dir: String,
    /// Seconds since 1970 when the lookup ran.
    pub(crate) looked_up_at: u64,
}

impl PinRecord {
    /// The plugin folder of this record, or `None` when its clone is gone or the folder leaves
    /// the clone.
    pub(crate) fn plugin_root(&self, cache_root: &Path, marketplace: &str) -> Option<PathBuf> {
        let clone = clone_path(cache_root, marketplace, &self.commit)?;
        let clone = std::fs::canonicalize(clone).ok()?;
        let root = std::fs::canonicalize(clone.join(&self.plugin_dir)).ok()?;
        root.starts_with(&clone).then_some(root)
    }
}

/// The clone of `marketplace` at `commit`. `None` when either text is unsafe as a folder name.
fn clone_path(cache_root: &Path, marketplace: &str, commit: &str) -> Option<PathBuf> {
    (crate::plugins::cache::is_commit_sha(commit) && crate::paths::is_valid_short_name(marketplace))
        .then(|| cache_root.join(PINS_DIR).join(marketplace).join(commit))
}

fn record_path(cache_root: &Path, marketplace: &str, plugin: &str, pin: &Pin) -> Option<PathBuf> {
    // A pin prints as digits, hex, or a semver version, and none of them holds a separator.
    (crate::paths::is_valid_short_name(marketplace) && crate::paths::is_valid_short_name(plugin))
        .then(|| {
            cache_root
                .join(PINS_DIR)
                .join(marketplace)
                .join(format!("{plugin}@{pin}.json"))
        })
}

/// The record of a pin, or `None` when `plugin-sync` has not written one.
///
/// # Errors
/// The record exists and cannot be read or parsed.
pub(crate) fn read_record(
    cache_root: &Path,
    marketplace: &str,
    plugin: &str,
    pin: &Pin,
) -> anyhow::Result<Option<PinRecord>> {
    let Some(path) = record_path(cache_root, marketplace, plugin, pin) else {
        return Ok(None);
    };
    let text = llmenv_paths::read_text_bounded(&path, MAX_BYTES)
        .with_context(|| format!("cannot read {}", path.display()))?;
    let record: Option<PinRecord> = text
        .map(|text| {
            serde_json::from_str(&text).with_context(|| format!("cannot parse {}", path.display()))
        })
        .transpose()?;
    if let Some(record) = &record
        && record.format != RECORD_FORMAT
    {
        anyhow::bail!(
            "{} has the layout {}, and this llmenv reads layout {RECORD_FORMAT}",
            path.display(),
            record.format
        );
    }
    Ok(record)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod apply_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod sweep_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
