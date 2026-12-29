//! The count and size of the entries that the sweep would remove. Nothing is removed here.

use crate::materialize::cache::Heal;
use std::path::{Path, PathBuf};

use crate::materialize::dir_size::{DirSize, dir_size};
use crate::materialize::expiry::AgeRule;

use super::StaleSummary;
use super::remove::is_link;
use super::walk::scan;

/// Count and size the entries that [`sweep`](super::sweep) would remove, without removing any.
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
pub(super) fn stale_summary_with(
    state_dir: &Path,
    rule: AgeRule,
    in_use: impl FnOnce() -> anyhow::Result<Vec<PathBuf>>,
) -> anyhow::Result<StaleSummary> {
    let tmp_root = state_dir.join("tmp");
    // One clock for both scans, so the bound and the answer judge the same ages.
    let now = std::time::SystemTime::now();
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
    now: std::time::SystemTime,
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
