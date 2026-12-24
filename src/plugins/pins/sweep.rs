//! The cleanup of pins that no render uses. A render stamps what it uses, so an unused record or
//! assembled folder ages out, and then its clone.

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::{PINS_DIR, PinRecord, assemble::ASSEMBLED_DIR};
use crate::materialize::cache::{GcReport, gc_remove_dir, gc_remove_link};

/// A pin that no render used for this long is removed, unless the cache retention is longer.
const UNUSED_PIN_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// A render stamps a path at most this often.
const STAMP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// A clone younger than this may belong to a `plugin-sync` that has not written its record.
const NEW_CLONE_GRACE: Duration = Duration::from_secs(60 * 60);

/// Sets the modification time of `path` to now, when the last stamp is old. A failure is logged,
/// and costs only an early cleanup.
pub(super) fn stamp(path: &Path) {
    if age(path).is_some_and(|age| age < STAMP_INTERVAL) {
        return;
    }
    let stamped = std::fs::File::open(path).and_then(|f| f.set_modified(SystemTime::now()));
    if let Err(e) = stamped {
        tracing::error!("cannot stamp {} as used: {e}", path.display());
    }
}

fn age(path: &Path) -> Option<Duration> {
    let modified = std::fs::symlink_metadata(path)
        .and_then(|m| m.modified())
        .ok()?;
    SystemTime::now().duration_since(modified).ok()
}

/// Removes each unused pin record and assembled folder, and each clone that no record names.
/// With `dry_run`, the report lists them and nothing is removed.
pub(crate) fn sweep_pins(cache_root: &Path, retention: Duration, dry_run: bool) -> GcReport {
    let max_age = retention.max(UNUSED_PIN_AGE);
    let unused = |path: &Path| age(path).is_some_and(|age| age > max_age);
    let mut report = GcReport::new(dry_run);
    for folder in children(&cache_root.join(ASSEMBLED_DIR), &mut report) {
        if unused(&folder) {
            gc_remove_dir(&folder, &mut report);
        } else {
            report.kept += 1;
        }
    }
    for marketplace in children(&cache_root.join(PINS_DIR), &mut report) {
        sweep_marketplace(&marketplace, max_age, &mut report);
    }
    report
}

fn sweep_marketplace(marketplace: &Path, max_age: Duration, report: &mut GcReport) {
    let mut named = HashSet::new();
    let mut all_read = true;
    let (clones, records): (Vec<_>, Vec<_>) = children(marketplace, report)
        .into_iter()
        .partition(|path| path.is_dir());
    for record in records {
        if age(&record).is_some_and(|age| age > max_age) {
            gc_remove_link(&record, report);
            continue;
        }
        report.kept += 1;
        match commit_of(&record) {
            Ok(commit) => {
                named.insert(commit);
            }
            Err(e) => {
                all_read = false;
                report.record_failure(record, format!("{e:#}"));
            }
        }
    }
    for clone in clones {
        let name = clone
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let in_use = named.contains(name) || age(&clone).is_none_or(|age| age < NEW_CLONE_GRACE);
        // A record that cannot be read may name any clone.
        if in_use || !all_read {
            report.kept += 1;
        } else {
            gc_remove_dir(&clone, report);
        }
    }
}

fn commit_of(record: &Path) -> anyhow::Result<String> {
    let text = llmenv_paths::read_text_bounded(record, super::MAX_BYTES)?.unwrap_or_default();
    Ok(serde_json::from_str::<PinRecord>(&text)?.commit)
}

/// The entries of `dir`. A missing folder has none, and another read error is recorded.
fn children(dir: &Path, report: &mut GcReport) -> Vec<std::path::PathBuf> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            report.record_failure(dir.to_path_buf(), e.to_string());
            return Vec::new();
        }
    };
    entries
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry.path()),
            Err(e) => {
                report.record_failure(dir.to_path_buf(), e.to_string());
                None
            }
        })
        .collect()
}
