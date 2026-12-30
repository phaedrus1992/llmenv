//! The age sweep of a cache root, for `llmenv clean` and `doctor --gc` (#2917).

use std::path::Path;
use std::time::SystemTime;

use crate::config::HashingMode;
use crate::materialize::cache::{
    GcReport, entry_and_type, gc_remove_dir, gc_remove_link, is_current_name, is_expired,
    newest_file_mtime_or_record, version_major,
};

/// Remove cache subdirectories that the rule expires, judged by the rule's age source (#3195).
/// `*.tmp` staging directories are removed when orphaned (see [`staging_is_orphan`]) — they represent
/// orphaned partial writes from a previous crashed `materialize` call.
///
/// `hashing` controls how folders are identified and whether per-shape
/// collection applies (#738):
/// - [`HashingMode::Loose`] — every shape folder is a direct child of
///   `cache_root`; each is age-checked individually.
/// - [`HashingMode::Normal`] — direct children are `<version_major>` generation
///   dirs. When a child matches the current generation (computed internally
///   from [`version_major()`]), [`gc_normal_shapes`] walks into it and age-checks
///   each per-shape leaf dir individually, so a single stale shape doesn't
///   block cleanup of the others. Non-current generation dirs are age-checked
///   as a unit (they'll be collected entirely next upgrade).
/// - [`HashingMode::Strict`] — each `{VERSION_TAG}-{content_hash}` folder is a
///   direct child; each is age-checked individually.
///
/// With `dry_run`, the report lists the same entries and nothing is removed (#2917).
pub fn gc(
    cache_root: &Path,
    rule: crate::materialize::expiry::AgeRule,
    hashing: HashingMode,
    dry_run: bool,
) -> anyhow::Result<GcReport> {
    let mut report = GcReport::new(dry_run);
    // #918: a missing cache dir → nothing to gc; a permission error propagates.
    let Some(entries) =
        super::write_bits::read_dir_healing(cache_root, super::Heal::for_dry_run(dry_run))?
    else {
        return Ok(report);
    };
    let now = SystemTime::now();
    let current_version = match hashing {
        HashingMode::Normal => Some(version_major()),
        _ => None,
    };
    for entry in entries {
        let Some((p, ft)) = entry_and_type(cache_root, entry, |p, cause| {
            report.record_failure(p, cause)
        }) else {
            continue;
        };
        // Use `file_type()` (lstat-equivalent) — a symlink at the top level
        // is never treated as a cache directory we own. Removing one removes
        // only the link, never the target.
        if ft.is_symlink() {
            gc_remove_link(&p, &mut report);
            continue;
        }
        // A file at the top level is not a cache folder. It is kept and counted, so the report
        // covers every entry (#3277).
        if !ft.is_dir() {
            tracing::debug!(
                "cache gc keeps a file that is not a cache folder: {}",
                p.display()
            );
            report.kept += 1;
            continue;
        }
        // A path from `read_dir` always ends in a name; a missing one is a failure, not a match.
        let Some(name) = p.file_name() else {
            tracing::error!(
                "cache gc: the entry {} has no file name, so it is kept",
                p.display()
            );
            report.record_failure(p.clone(), "the entry has no file name".into());
            continue;
        };
        // The pins age by their last use, not by their last write, so `sweep_pins` handles them.
        if name == crate::plugins::pins::PINS_DIR || name == crate::plugins::pins::ASSEMBLED_DIR {
            report.kept += 1;
            continue;
        }
        // In Normal mode, a top-level dir matching the current generation version
        // is a container for per-shape leaf dirs. Walk into it and age-check each
        // shape individually instead of treating the whole generation as a unit.
        // A generation name is a version number, so it is never a `.tmp` or the state folder.
        let is_generation = hashing == HashingMode::Normal
            && is_current_name(name, hashing, current_version.as_deref());
        if is_generation {
            if let Err(e) = gc_normal_shapes(&p, rule, &now, &mut report) {
                tracing::error!(
                    "cache gc cannot sweep the generation {}, so it is kept: {e:#}. Fix: check the permissions of that folder.",
                    p.display()
                );
                report.record_failure(p.clone(), format!("{e:#}"));
            }
            continue;
        }
        collect_if_expired(&p, rule, now, &mut report);
    }
    Ok(report)
}

/// A staging folder younger than this may still belong to a running materialize, even when its
/// pid cannot be read. A large tree can take many minutes to write.
const STAGING_GRACE: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Whether a `.tmp` staging folder is an orphan that gc may remove. It is one when its writer is
/// gone, or when it is older than [`STAGING_GRACE`]. A name with no readable pid is judged by age.
fn staging_is_orphan(p: &Path, now: SystemTime) -> bool {
    let writer = staging_pid(p).map(|pid| {
        (
            pid,
            crate::mcp::proxy::is_alive(pid),
            crate::mcp::proxy::is_own_process_alive(pid),
        )
    });
    // A writer that cannot be asked about leaves only the age rule, which is logged (#3509).
    if let Some((pid, None, _)) = writer {
        tracing::error!(
            pid,
            path = %p.display(),
            "cannot ask whether the writer of a staging folder is alive, so its age decides"
        );
    }
    let owner_gone = writer.is_some_and(|(_, any_user, own_user)| {
        writer_gone(any_user, own_user, owned_by_another_user(p))
    });
    // A staging folder is rebuilt on demand, so a modification time far in the future gives way
    // to the change time and the folder ages from the day it was stamped (#4227). A time a
    // little ahead is kept, and the skew is reported with its path.
    let stamp = std::fs::symlink_metadata(p).and_then(|m| {
        super::mtime::file_stamp_trusted(&m, super::mtime::AgeSource::MtimeOrCtime, now)
    });
    let old = match stamp {
        Ok(mtime) => crate::materialize::expiry::is_expired(now, mtime, STAGING_GRACE, p),
        Err(e) => {
            // A folder that cannot be examined is kept, so the reason must show (#3509).
            tracing::error!(
                path = %p.display(),
                "cannot read the modification time of a staging folder, so its age does not decide: {e}"
            );
            false
        }
    };
    owner_gone || old
}

/// Whether the writer of a staging folder is gone, so gc may remove the folder. `any_user` asks
/// about the pid of any user. `own_user` asks about this user's processes only. A pid that
/// answers only for another user is gone when the folder is also another user's (#3810). A
/// sandbox can give EPERM for a live writer of this user, so that case keeps the folder.
fn writer_gone(any_user: Option<bool>, own_user: Option<bool>, foreign_folder: bool) -> bool {
    match (any_user, own_user) {
        (Some(false), _) => true,
        (Some(true), Some(false)) => foreign_folder,
        _ => false,
    }
}

/// Whether the staging folder belongs to another user. A folder that cannot be read is not
/// treated as foreign, so the age rule decides for it.
fn owned_by_another_user(p: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(p).is_ok_and(|m| m.uid() != rustix::process::geteuid().as_raw())
}

/// The pid in a staging name `{folder}.{pid}.{nanos}.tmp`, or `None` when the name has no pid.
fn staging_pid(p: &Path) -> Option<u32> {
    let name = p.file_name()?.to_str()?.strip_suffix(".tmp")?;
    let mut parts = name.rsplitn(3, '.');
    let _nanos = parts.next()?;
    parts.next()?.parse().ok()
}

/// Collect one cache folder: an orphaned `.tmp` staging folder, the durable state folder
/// never, and any other folder when it is older than `rule`. One helper serves the top level and
/// the shapes of a generation, so the two cannot drift (#3277).
fn collect_if_expired(
    p: &Path,
    rule: crate::materialize::expiry::AgeRule,
    now: SystemTime,
    report: &mut GcReport,
) {
    // A `.tmp` folder is a partial write from a materialize that crashed, or one that is still
    // running. Only the first is removed.
    if p.extension().is_some_and(|e| e == "tmp") {
        if staging_is_orphan(p, now) {
            gc_remove_dir(p, report);
        } else {
            report.kept += 1;
        }
        return;
    }
    // The durable state folder (#175) must outlive every materialization, at the top level and
    // nested under a generation alike, so it is never an age-based candidate.
    if p.file_name()
        == Some(std::ffi::OsStr::new(
            crate::materialize::state::STATE_DIR_NAME,
        ))
    {
        report.kept += 1;
        return;
    }
    let heal = super::Heal::for_dry_run(report.dry_run);
    let Some(m) = newest_file_mtime_or_record(p, rule.source, heal, |path, cause| {
        report.record_failure(path, cause)
    }) else {
        return;
    };
    if is_expired(now, m, rule.older_than, p) {
        gc_remove_dir(p, report);
    } else {
        report.kept += 1;
    }
}

/// Age-check each per-shape leaf directory under a `<version_major>` generation
/// dir individually, rather than collecting the whole generation at once.
///
/// This is the per-shape collection for [`HashingMode::Normal`] (#738): a
/// stale shape leaf (all its files older than `older_than`) is cleaned up
/// while a live shape in the same generation is preserved. The durable state
/// dir is also protected from collection.
fn gc_normal_shapes(
    version_dir: &Path,
    rule: crate::materialize::expiry::AgeRule,
    now: &SystemTime,
    report: &mut GcReport,
) -> anyhow::Result<()> {
    for entry in match std::fs::read_dir(version_dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!(
                "gc_normal_shapes: version dir vanished: {}",
                version_dir.display()
            );
            return Ok(());
        }
        Err(e) => {
            return Err(anyhow::Error::from(e)
                .context(format!("reading version dir {}", version_dir.display())));
        }
    } {
        let Some((p, ft)) = entry_and_type(version_dir, entry, |p, cause| {
            report.record_failure(p, cause)
        }) else {
            continue;
        };
        // A file or a link inside a generation is not a shape. It is kept and counted, so the
        // report adds up to every entry (#3277).
        if ft.is_symlink() || !ft.is_dir() {
            tracing::debug!("cache gc keeps a non-shape entry: {}", p.display());
            report.kept += 1;
            continue;
        }
        collect_if_expired(&p, rule, *now, report);
    }
    Ok(())
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]
mod tests {
    use super::*;
    use crate::materialize::expiry::AgeRule;
    use std::time::Duration;

    /// #4483: the pins age by their last use, so the general cleanup leaves them alone.
    #[test]
    fn the_cleanup_keeps_the_pin_folders() {
        let dir = tempfile::tempdir().unwrap();
        let folders = [
            crate::plugins::pins::PINS_DIR,
            crate::plugins::pins::ASSEMBLED_DIR,
        ];
        for name in folders {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        let rule = AgeRule::new(Duration::ZERO);
        std::thread::sleep(Duration::from_millis(20));
        let report = gc(dir.path(), rule, HashingMode::Strict, false).unwrap();
        for name in folders {
            assert!(dir.path().join(name).is_dir(), "{name}");
        }
        assert_eq!(report.kept, folders.len());
    }

    /// #4238: a dry run reports an unreadable cache root and keeps its mode. A real run heals it.
    #[cfg(unix)]
    #[test]
    fn a_dry_run_does_not_heal_the_cache_root_and_a_real_run_does() {
        use std::os::unix::fs::PermissionsExt as _;
        for (dry_run, expect_err, expected_mode) in [(true, true, 0o000), (false, false, 0o700)] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join("cache");
            std::fs::create_dir_all(root.join("entry")).unwrap();
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000)).unwrap();
            let result = gc(
                &root,
                AgeRule::new(Duration::from_secs(3600)),
                HashingMode::Strict,
                dry_run,
            );
            let mode = std::fs::metadata(&root).unwrap().permissions().mode() & 0o777;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(result.is_err(), expect_err, "dry_run={dry_run}");
            assert_eq!(mode, expected_mode, "dry_run={dry_run}: {mode:o}");
        }
    }

    // #3277: every entry of a generation is in the report, a file or a link as kept.
    #[test]
    fn a_file_and_a_link_in_a_generation_are_kept_and_counted() {
        let root = tempfile::tempdir().unwrap();
        let generation = root.path().join(version_major());
        std::fs::create_dir_all(generation.join("shape-a")).unwrap();
        std::fs::write(generation.join("shape-a/f"), b"x").unwrap();
        std::fs::write(generation.join("stray.txt"), b"x").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.path(), generation.join("link")).unwrap();
        let report = gc(
            root.path(),
            AgeRule::new(Duration::from_secs(3600)),
            HashingMode::Normal,
            true,
        )
        .unwrap();
        let entries = if cfg!(unix) { 3 } else { 2 };
        assert_eq!(report.kept, entries, "{report:?}");
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(report.failed.is_empty(), "{report:?}");
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]
        /// Each top-level entry lands in exactly one of removed, kept, or failed: a `.tmp` folder
        /// is removed, the state folder and a file are kept, and a folder is removed exactly when
        /// it is older than the rule (#3277).
        #[test]
        fn every_entry_is_removed_kept_or_failed_once(
            kinds in proptest::collection::vec(0u8..5, 0..8),
        ) {
            let root = tempfile::tempdir().unwrap();
            let old = SystemTime::now() - Duration::from_secs(10 * 86_400);
            let mut want_removed = 0usize;
            for (i, kind) in kinds.iter().enumerate() {
                match kind {
                    0 => {
                        // A writer pid that is gone makes the staging folder an orphan.
                        std::fs::create_dir(root.path().join(format!("s{i}.2147483647.1.tmp")))
                            .unwrap();
                        want_removed += 1;
                    }
                    1 => std::fs::write(root.path().join(format!("f{i}")), b"x").unwrap(),
                    2 | 3 => {
                        let dir = root.path().join(format!("d{i}"));
                        std::fs::create_dir(&dir).unwrap();
                        std::fs::write(dir.join("f"), b"x").unwrap();
                        if *kind == 2 {
                            std::fs::File::open(dir.join("f")).unwrap().set_modified(old).unwrap();
                            want_removed += 1;
                        }
                    }
                    _ => {
                        let state = root.path().join(crate::materialize::state::STATE_DIR_NAME);
                        std::fs::create_dir_all(&state).unwrap();
                    }
                }
            }
            let entries = std::fs::read_dir(root.path()).unwrap().count();
            let rule = AgeRule {
                older_than: Duration::from_secs(86_400),
                source: crate::materialize::cache::AgeSource::MtimeOnly,
            };
            let report = gc(root.path(), rule, HashingMode::Strict, true).unwrap();
            proptest::prop_assert_eq!(report.removed.len() + report.kept + report.failed.len(), entries);
            proptest::prop_assert_eq!(report.removed.len(), want_removed);
        }
    }

    /// The pid of a staging name is the middle field, so a dot in the folder name does not move it.
    #[test]
    fn staging_pid_reads_the_field_before_the_nanos() {
        assert_eq!(staging_pid(Path::new("my.folder.4242.17.tmp")), Some(4242));
        assert_eq!(staging_pid(Path::new("folder.tmp")), None);
        assert_eq!(staging_pid(Path::new("folder.x.y.tmp")), None);
    }

    /// A staging folder whose writer is alive is kept, even though its name says it is a partial
    /// write. Removing it would break a materialize that is still running.
    #[test]
    fn a_staging_folder_of_a_live_writer_is_kept() {
        let root = tempfile::TempDir::new().unwrap();
        let staging = root
            .path()
            .join(format!("pending.{}.1.tmp", std::process::id()));
        std::fs::create_dir(&staging).unwrap();
        assert!(!staging_is_orphan(&staging, SystemTime::now()));
    }

    /// A staging folder with a time in the future is kept, and the clock skew is reported with the
    /// folder path (#3907).
    #[test]
    fn a_staging_folder_with_a_future_time_is_kept_and_reported() {
        let root = tempfile::TempDir::new().unwrap();
        let staging = root
            .path()
            .join(format!("skew.{}.1.tmp", std::process::id()));
        std::fs::create_dir(&staging).unwrap();
        let ahead = SystemTime::now() + std::time::Duration::from_secs(86_400);
        std::fs::File::open(&staging)
            .unwrap()
            .set_modified(ahead)
            .unwrap();
        assert!(!staging_is_orphan(&staging, SystemTime::now()));
        assert!(crate::materialize::expiry::skew_was_reported(&staging));
    }

    /// #4227: a staging folder stamped far in the future ages from its change time, so it is an
    /// orphan once the grace passes, and the skew is not reported.
    #[cfg(unix)]
    #[test]
    fn a_staging_folder_stamped_far_ahead_ages_from_its_change_time() {
        let root = tempfile::TempDir::new().unwrap();
        let staging = root
            .path()
            .join(format!("far.{}.1.tmp", std::process::id()));
        std::fs::create_dir(&staging).unwrap();
        let far = SystemTime::now() + std::time::Duration::from_secs(90 * 86_400);
        std::fs::File::open(&staging)
            .unwrap()
            .set_modified(far)
            .unwrap();

        let now = SystemTime::now();
        assert!(!staging_is_orphan(&staging, now), "inside the grace");
        let later = now + STAGING_GRACE + std::time::Duration::from_secs(60);
        assert!(staging_is_orphan(&staging, later), "past the grace");
        assert!(!crate::materialize::expiry::skew_was_reported(&staging));
    }

    /// A staging folder that cannot be examined is kept, and the cause is logged (#3509).
    #[test]
    fn a_staging_folder_that_cannot_be_examined_is_kept() {
        let missing = Path::new("/nonexistent/llmenv-test")
            .join(format!("gone.{}.1.tmp", std::process::id()));
        assert!(!staging_is_orphan(&missing, SystemTime::now()));
    }

    /// A staging folder whose writer is gone is an orphan, and gc removes it at once.
    #[test]
    fn a_staging_folder_of_a_dead_writer_is_an_orphan() {
        let root = tempfile::TempDir::new().unwrap();
        let staging = root.path().join("pending.2147483647.1.tmp");
        std::fs::create_dir(&staging).unwrap();
        assert!(staging_is_orphan(&staging, SystemTime::now()));
    }

    /// A pid that answers only for another user is gone for a foreign folder, and kept for this
    /// user's own folder, which a sandbox can produce with EPERM (#3810).
    #[test]
    fn a_writer_that_answers_only_for_another_user_is_gone_only_in_a_foreign_folder() {
        assert!(writer_gone(Some(true), Some(false), true));
        assert!(!writer_gone(Some(true), Some(false), false));
    }

    /// The uid comparison itself (#3836). A second uid is not needed: `/` belongs to root on macOS
    /// and Linux, so it is another user's folder for any caller that is not root.
    #[test]
    fn a_folder_of_another_uid_is_foreign_and_one_of_this_uid_is_not() {
        let own = tempfile::tempdir().unwrap();
        assert!(!owned_by_another_user(own.path()));
        assert!(
            !owned_by_another_user(&own.path().join("missing")),
            "a folder that cannot be read is not foreign"
        );
        // A root caller owns `/`, so the foreign case cannot be built.
        if !rustix::process::geteuid().is_root() {
            assert!(owned_by_another_user(Path::new("/")));
        }
    }

    #[test]
    fn a_writer_decides_by_liveness_and_ignores_an_unknown_answer() {
        assert!(
            writer_gone(Some(false), Some(false), false),
            "a dead writer is gone"
        );
        assert!(
            !writer_gone(Some(true), Some(true), true),
            "this user's live writer stays"
        );
        assert!(
            !writer_gone(None, None, true),
            "an unknown writer is left to the age rule"
        );
    }
}
