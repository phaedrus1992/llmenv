//! Age sweep of the state temp folder, `state/tmp` (#2814).
//!
//! `TMPDIR` of an engine session points at this folder, so each tool there writes here. Nothing else
//! removes what those tools leave behind. An entry is removed when its newest mtime is older
//! than the retention, and no process holds a path inside it open.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context;

use crate::materialize::cache::{
    AgeSource, GcReport, Heal, file_stamp_trusted, gc_remove_dir, gc_remove_link, is_expired,
    is_vanished, newest_file_mtime,
};
use crate::materialize::dir_size::{DirSize, dir_size};
use crate::materialize::expiry::AgeRule;

mod claude_root;

use claude_root::{is_split_root, scan_split_root};

/// One entry that the scan found old enough to remove, and not in use.
struct Stale {
    path: PathBuf,
    is_dir: bool,
    /// How long ago the entry last changed, by the rule of the scan.
    age: std::time::Duration,
}

/// What a scan of `state/tmp` found. Nothing is removed by a scan.
struct Scan {
    /// Whether the walk may set an unreadable folder to 0o700 (#4238).
    heal: Heal,
    stale: Vec<Stale>,
    kept: usize,
    /// Each entry that could not be read, with the reason, so `llmenv doctor` can name it.
    failed: std::collections::BTreeMap<PathBuf, String>,
}

impl Scan {
    /// An empty scan. `heal` says whether the walk may set an unreadable folder to 0o700, and no
    /// default stands in for it, so a read-only caller cannot forget it (#4238).
    fn new(heal: Heal) -> Self {
        Self {
            heal,
            stale: Vec::new(),
            kept: 0,
            failed: std::collections::BTreeMap::new(),
        }
    }
}

/// The stale entries of `state/tmp`: how many, and how many bytes they hold.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StaleSummary {
    pub count: usize,
    pub bytes: u64,
    /// True when `bytes` leaves out an entry that could not be measured, so it is a floor (#3069).
    pub bytes_partial: bool,
    /// Entries the scan could not read or judge. They are not in `count`.
    pub unreadable: usize,
}

/// Whether `tmp_root` is a link. llmenv does not make a temp folder through a link, so the
/// files behind one belong to another folder.
pub(crate) fn is_link(tmp_root: &Path) -> bool {
    tmp_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_symlink())
}

/// Remove the entries of `tmp_root` that are older than `older_than` and not in use.
///
/// `in_use` lists paths that a process holds open. An entry that contains one of them is kept,
/// because removing it would break a live process. lsof reports resolved paths, so the root is
/// resolved too. Otherwise a symlink on the way to the root hides every match.
///
/// A failure on one entry is recorded and the sweep goes on, so one unreadable entry does not
/// block the others (#1372).
///
/// A `tmp_root` that is a link is not swept, because the files there belong to another folder.
///
/// With `dry_run`, the report lists the same entries and nothing is removed (#2917). Each entry is
/// judged against `now`, so a caller can judge several sweeps by one clock (#3374).
pub fn sweep(
    tmp_root: &Path,
    rule: AgeRule,
    in_use: &[PathBuf],
    dry_run: bool,
    now: SystemTime,
) -> anyhow::Result<GcReport> {
    if is_link(tmp_root) {
        let mut report = GcReport::new(dry_run);
        report.failed.insert(
            tmp_root.to_path_buf(),
            "is a link, so it is not swept. Fix: replace the link with a folder".to_owned(),
        );
        return Ok(report);
    }
    let scan = scan(tmp_root, rule, in_use, now, Heal::for_dry_run(dry_run))?;
    let mut report = GcReport {
        kept: scan.kept,
        failed: scan.failed,
        ..GcReport::new(dry_run)
    };
    for stale in &scan.stale {
        report.ages.insert(stale.path.clone(), stale.age);
        if stale.is_dir {
            gc_remove_dir(&stale.path, &mut report);
        } else {
            gc_remove_link(&stale.path, &mut report);
        }
    }
    Ok(report)
}

/// Count and size the entries that [`sweep`] would remove, without removing any.
/// `in_use` gives the paths that are in use, as
/// [`open_paths`](crate::materialize::open_files::open_paths) does.
///
/// The in-use list only removes entries from the stale count, so a scan with no in-use list
/// gives the upper bound. When that bound holds no stale and no unreadable entry, the answer
/// is final and `in_use` never runs. A `SessionStart` hook needs this: `lsof` lists every open
/// file on the host, and it can take seconds (#3031).
///
/// # Errors
/// Fails when the state folder cannot be read, or when `in_use` fails.
pub(crate) fn stale_summary_with(
    state_dir: &Path,
    rule: AgeRule,
    in_use: impl FnOnce() -> anyhow::Result<Vec<PathBuf>>,
) -> anyhow::Result<StaleSummary> {
    let tmp_root = state_dir.join("tmp");
    // One clock for both scans, so the bound and the answer judge the same ages.
    let now = SystemTime::now();
    let bound = stale_summary_in(&tmp_root, rule, &[], now)?;
    if bound.count == 0 && bound.unreadable == 0 {
        return Ok(bound);
    }
    stale_summary_in(&tmp_root, rule, &in_use()?, now)
}

/// [`stale_summary_with`] over the `tmp` folder of each state folder of `tmp_dirs`, as one sum,
/// with the error of each folder that could not be read. `in_use` runs one time at most.
pub(crate) fn stale_summary_of(
    tmp_dirs: &[PathBuf],
    rule: AgeRule,
    in_use: impl FnOnce() -> anyhow::Result<Vec<PathBuf>>,
) -> (StaleSummary, Vec<String>) {
    let mut in_use = Some(in_use);
    let mut listed: Option<Result<Vec<PathBuf>, String>> = None;
    let mut total = StaleSummary::default();
    let mut errors = Vec::new();
    for tmp in tmp_dirs {
        let Some(state_dir) = tmp.parent() else {
            continue;
        };
        let summary = stale_summary_with(state_dir, rule, || {
            if let Some(list) = in_use.take() {
                listed = Some(list().map_err(|e| format!("{e:#}")));
            }
            match &listed {
                Some(Ok(open)) => Ok(open.clone()),
                Some(Err(e)) => Err(anyhow::anyhow!("{e}")),
                None => Ok(Vec::new()),
            }
        });
        match summary {
            Ok(summary) => {
                total.count += summary.count;
                total.bytes = total.bytes.saturating_add(summary.bytes);
                total.bytes_partial |= summary.bytes_partial;
                total.unreadable += summary.unreadable;
            }
            Err(e) => errors.push(format!("{}: {e:#}", tmp.display())),
        }
    }
    (total, errors)
}

/// The summary for `tmp_root`, with the in-use list given by the caller, judged against `now`.
///
/// # Errors
/// Fails when `tmp_root` cannot be read or resolved.
pub fn stale_summary_in(
    tmp_root: &Path,
    rule: AgeRule,
    in_use: &[PathBuf],
    now: SystemTime,
) -> anyhow::Result<StaleSummary> {
    // The sweep removes nothing behind a link, so there is nothing to count.
    if is_link(tmp_root) {
        return Ok(StaleSummary {
            count: 0,
            bytes: 0,
            bytes_partial: false,
            unreadable: 0,
        });
    }
    let scan = scan(tmp_root, rule, in_use, now, Heal::Report)?;
    // A stale entry whose size cannot be read is counted as unreadable, and the other entries
    // keep their sizes, so one bad folder does not hide the whole summary (#3277).
    let mut unsized_entries = 0usize;
    let total = scan
        .stale
        .iter()
        .fold(DirSize::default(), |total, s| match dir_size(&s.path) {
            Ok(size) => total.combine(size),
            Err(e) => {
                tracing::error!("cannot size the stale entry {}: {e:#}", s.path.display());
                unsized_entries += 1;
                total
            }
        });
    Ok(StaleSummary {
        count: scan.stale.len(),
        bytes: total.bytes,
        bytes_partial: total.skipped > 0 || unsized_entries > 0,
        // The entries that `dir_size` skipped inside a stale folder are unreadable too, as the
        // `cache` widget counts them (#3746). A bound with no stale entry has none, so the
        // shortcut in `stale_summary_with` reads the in-use list no more often than before.
        unreadable: scan.failed.len()
            + unsized_entries
            + usize::try_from(total.skipped).unwrap_or(usize::MAX),
    })
}

/// Walk `tmp_root` and sort every entry into stale, kept, or failed, judged against `now`. With
/// [`Heal::Report`] the walk changes nothing. With [`Heal::Fix`] it sets an unreadable folder of
/// llmenv to 0o700 first.
fn scan(
    tmp_root: &Path,
    rule: AgeRule,
    in_use: &[PathBuf],
    now: SystemTime,
    heal: Heal,
) -> anyhow::Result<Scan> {
    let mut scan = Scan::new(heal);
    let Some(entries) = crate::materialize::cache::read_dir_healing(tmp_root, heal)? else {
        return Ok(scan);
    };
    let root = std::fs::canonicalize(tmp_root)
        .with_context(|| format!("resolving {}", tmp_root.display()))?;
    for entry in entries {
        let Some(entry) = entry_or_failure(&root, entry, &mut scan) else {
            continue;
        };
        let name = entry.file_name();
        let path = root.join(&name);
        if in_use.iter().any(|used| used.starts_with(&path)) {
            scan.kept += 1;
            continue;
        }
        let is_dir = match entry.file_type() {
            Ok(file_type) => file_type.is_dir(),
            // Another process removed the entry after the listing (#2835, #3423).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                record_failure(&path, &e, &mut scan);
                continue;
            }
        };
        // A root that holds unrelated entries is not judged as one entry, because one fresh entry
        // would keep all the others (#1379, #3184). Its entries are judged one by one instead.
        if is_dir && is_split_root(&name) {
            scan_split_root(&path, rule, in_use, now, &mut scan);
            continue;
        }
        judge_entry(&path, is_dir, rule, now, &mut scan);
    }
    Ok(scan)
}

/// Mark one entry stale when its newest file mtime is older than `older_than`. Keep it otherwise.
fn judge_entry(path: &Path, is_dir: bool, rule: AgeRule, now: SystemTime, scan: &mut Scan) {
    let modified = match entry_mtime(path, is_dir, rule.source, now, scan.heal) {
        Ok(modified) => modified,
        // Another process removed the entry after the walk listed it. That is not a failure,
        // the same as a child that vanishes inside a folder walk (#2835, #3276).
        Err(e) if is_vanished(&e) => {
            tracing::debug!(path = %path.display(), "state/tmp entry removed during the walk");
            return;
        }
        Err(e) => {
            record_failure(path, &e, scan);
            return;
        }
    };
    // `is_expired` keeps a future mtime and logs the skew. A removal on a bad clock is not
    // reversible, so the entry must reach that check.
    if !is_expired(now, modified, rule.older_than, path) {
        scan.kept += 1;
    } else {
        scan.stale.push(Stale {
            path: path.to_path_buf(),
            is_dir,
            // `is_expired` keeps a time in the future, and `entry_mtime` replaces a far-future one,
            // so a stale entry is never newer than `now`.
            age: now.duration_since(modified).unwrap_or_default(),
        });
    }
}

/// The newest file mtime of an entry. A symlink is judged by its own mtime and never followed.
fn entry_mtime(
    path: &Path,
    is_dir: bool,
    source: AgeSource,
    now: SystemTime,
    heal: Heal,
) -> anyhow::Result<SystemTime> {
    if is_dir {
        return newest_file_mtime(path, source, heal);
    }
    // A file alone has no other file to outvote a far-future stamp, so the change time stands in
    // for it (#4227).
    std::fs::symlink_metadata(path)
        .and_then(|meta| file_stamp_trusted(&meta, source, now))
        .with_context(|| format!("stat {}", path.display()))
}

/// Record an entry the sweep could not read or judge. The entry stays, and the next run retries.
fn record_failure(path: &Path, error: impl std::fmt::Display, scan: &mut Scan) {
    tracing::error!(
        path = %path.display(),
        error = %error,
        "state/tmp sweep: cannot read entry; skipping"
    );
    scan.failed.insert(path.to_path_buf(), error.to_string());
}

/// Keep a readable entry of `root`. The read error does not carry the entry name, so the record
/// names the folder and the cause.
fn entry_or_failure(
    root: &Path,
    entry: std::io::Result<std::fs::DirEntry>,
    scan: &mut Scan,
) -> Option<std::fs::DirEntry> {
    match entry {
        Ok(entry) => Some(entry),
        Err(e) => {
            record_failure(root, format!("an entry in {} ({e})", root.display()), scan);
            None
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod summary_tests;

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "test code: a failed setup step should abort the test"
)]
mod entry_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod link_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod walk_tests;
