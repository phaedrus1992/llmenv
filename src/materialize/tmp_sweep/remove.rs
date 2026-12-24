//! Removal of the entries that the walk marked stale. The walk itself changes nothing.

use crate::materialize::cache::Heal;
use std::path::{Path, PathBuf};

use crate::materialize::cache::{GcReport, gc_remove_dir, gc_remove_link};
use crate::materialize::expiry::AgeRule;

use super::walk::scan;

/// Whether `tmp_root` is a link. llmenv does not make a temp folder through a link, so the
/// files behind one belong to another folder.
pub(crate) fn is_link(tmp_root: &Path) -> bool {
    tmp_root
        .symlink_metadata()
        .is_ok_and(|meta| meta.is_symlink())
}

/// Remove the entries of `tmp_root` that the rule expires and that are not in use.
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
    now: std::time::SystemTime,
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
