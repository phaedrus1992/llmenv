//! Owner write-bit repair for the cache tree, so a GC can remove a folder llmenv made.

use std::path::Path;

/// `remove_dir_all`, retried once after restoring the owner write bit on any
/// directory in the tree that lacks it.
///
/// `remove_dir_all` unlinks children *through* their parent directory, so a
/// directory with no owner write bit (a `0o555` left behind by some other tool
/// that used the cache as scratch space) makes its whole subtree undeletable
/// and fails with `PermissionDenied`. llmenv created that tree, so a cache GC
/// restoring write access to its own directories is expected behavior, not an
/// escalation — without it the cache grows forever with no way for the tool to
/// clean up after itself.
pub(super) fn remove_dir_all_forcing_writable(p: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(p) {
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // Best-effort: if the chmod pass can't fix it either, the retry
            // surfaces the real error rather than the chmod's.
            restore_dir_write_bits(p);
            std::fs::remove_dir_all(p)
        }
        other => other,
    }
}

/// True when `open` refused `dir` because it is a link. macOS reports `ENOTDIR` for a link that
/// `O_NOFOLLOW` refuses, and Linux reports `ELOOP`, so both codes count, and only a real link
/// matches. A file under a file is not a link, so it still reaches the log.
#[cfg(unix)]
fn refused_as_link(e: &std::io::Error, dir: &Path) -> bool {
    llmenv_paths::is_nofollow_refusal(e)
        && std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink())
}

/// Add the owner `rwx` bits to `dir` and every directory beneath it.
///
/// The walk holds each folder open and works from that handle. It lists the children of the
/// handle and opens each child relative to it, so no path is resolved again after the open. A
/// link swapped in for a folder is then refused, and a link is never chmod'd (#3203). Errors are
/// logged, not returned: this is a best-effort assist for the retry in
/// [`remove_dir_all_forcing_writable`], and the retry reports the failure that actually matters.
#[cfg(unix)]
fn restore_dir_write_bits(dir: &Path) {
    // The cache tree is llmenv's own, so an unreadable folder in it is healed, not left in place.
    // The heal is by path, because a folder cannot be opened before it is readable (#3223).
    let fd = match crate::paths::dirfd::open_dir_nofollow(dir) {
        Ok(fd) => fd,
        // A missing folder has nothing to restore, and a link is never chmod'd. Both stay silent.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) if refused_as_link(&e, dir) => return,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            match heal_unreadable_dir(dir) {
                Ok(fd) => fd,
                Err(heal_error) => {
                    return log_unreadable(dir, &format!("{e}; the heal failed: {heal_error}"));
                }
            }
        }
        Err(e) => return log_unreadable(dir, &e.to_string()),
    };
    restore_open_dir(std::fs::File::from(fd), dir);
}

/// Set an unreadable cache folder to 0o700 by path, then open it. The chmod has no race-free form,
/// because the folder cannot be opened before it is readable. A link is refused by the lstat check,
/// so a link target is never chmod'd. The check and the chmod are not one atomic step, so a link
/// swapped in between them is followed. The accepted window is for the cache tree, which llmenv
/// owns. A folder that another user owns is refused, because the chmod would fail on it anyway.
#[cfg(unix)]
fn heal_unreadable_dir(dir: &Path) -> std::io::Result<std::os::fd::OwnedFd> {
    heal_mode(dir)?;
    crate::paths::dirfd::open_dir_nofollow(dir)
}

/// Whether a listing may set an unreadable folder to 0o700 before it lists it again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Heal {
    /// Set the folder to 0o700. A real clean needs this to reach the entries inside (#4200).
    #[default]
    Fix,
    /// Change nothing. A dry run and a summary report the folder as unreadable (#4238).
    Report,
}

impl Heal {
    /// `Report` for a dry run, and `Fix` for a run that changes the tree.
    pub(crate) fn for_dry_run(dry_run: bool) -> Self {
        if dry_run { Self::Report } else { Self::Fix }
    }
}

/// List `dir`, or `None` when it is gone. With [`Heal::Fix`], a folder that llmenv owns and cannot
/// read is set to 0o700 and listed again, once, because one unreadable folder otherwise keeps its
/// whole tree from the cleanup (#4200). With [`Heal::Report`], that folder returns the error of the
/// first listing and its mode stays as it is. A folder that cannot be healed returns the error of the first listing, so
/// the caller reports it once and no loop retries it.
///
/// Callers pass a folder under the cache or the state root: the GC roots and the entries below
/// them. A link is refused by [`heal_mode`], and another user's folder is refused too.
pub(crate) fn read_dir_healing(
    dir: &Path,
    heal: Heal,
) -> std::io::Result<Option<std::fs::ReadDir>> {
    match super::skip_vanished(std::fs::read_dir(dir)) {
        Err(first) if heal == Heal::Fix && first.kind() == std::io::ErrorKind::PermissionDenied => {
            if let Err(heal) = heal_mode(dir) {
                return Err(std::io::Error::new(
                    first.kind(),
                    format!("{first}; the heal failed: {heal}"),
                ));
            }
            super::skip_vanished(std::fs::read_dir(dir)).map_err(|second| {
                std::io::Error::new(
                    second.kind(),
                    format!("{second}, after the folder was set to 0o700"),
                )
            })
        }
        other => other,
    }
}

/// Set the mode of a folder that llmenv owns and cannot read to 0o700, and log it. It is used
/// before a removal, and before a walk that must read the folder (#4200).
///
/// A link is refused by the lstat check, so a link target is never chmod'd. A folder that another
/// user owns is refused, because the chmod would fail on it anyway, and the caller reports it. The
/// chmod follows the path, so the folder is looked at again after it: a link swapped in between
/// the two steps is reported as an error and logged.
#[cfg(unix)]
pub(super) fn heal_mode(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is not a folder",
            dir.display()
        )));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() {
        return Err(std::io::Error::other(format!(
            "{} is owned by another user",
            dir.display()
        )));
    }
    // Exactly 0o700, not the old mode with the owner bits added. llmenv owns the folder, and
    // 0o700 is the mode it gives every folder it makes.
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let after = std::fs::symlink_metadata(dir)?;
    if (after.dev(), after.ino()) != (meta.dev(), meta.ino()) {
        return Err(std::io::Error::other(format!(
            "{} was replaced while its mode was set, so the mode of another path may have \
             changed",
            dir.display()
        )));
    }
    tracing::info!(
        "llmenv set {} to 0o700, because it could not be read",
        dir.display()
    );
    Ok(())
}

#[cfg(unix)]
fn log_unreadable(dir: &Path, cause: &str) {
    tracing::error!(
        "cannot read {} for cache cleanup: {cause}. Fix: check the cache folder's \
         permissions; its contents may not be removed.",
        dir.display()
    );
}

/// Restore the owner bits of the open folder `handle`, then of each folder inside it.
///
/// `label` is the path of `handle`, used only in log lines.
#[cfg(unix)]
fn restore_open_dir(handle: std::fs::File, label: &Path) {
    use std::os::fd::AsFd as _;
    use std::os::unix::fs::PermissionsExt as _;

    let meta = match handle.metadata() {
        Ok(meta) => meta,
        Err(e) => {
            tracing::error!("cannot stat {} for cache cleanup: {e}", label.display());
            return;
        }
    };
    let mode = meta.permissions().mode();
    // 0o700: traverse + write + read, the minimum needed to unlink children.
    if mode & 0o700 != 0o700
        && let Err(e) = handle.set_permissions(std::fs::Permissions::from_mode(mode | 0o700))
    {
        tracing::error!(
            "cannot make {} writable for cache cleanup: {e}; cleanup of its contents may fail",
            label.display()
        );
    }
    let entries = match crate::paths::dirfd::read_dir_entries(handle.as_fd()) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::error!("cannot list {} during cache cleanup: {e}", label.display());
            return;
        }
    };
    for entry in entries.iter().filter(|entry| entry.is_dir()) {
        let child = label.join(&entry.name);
        match crate::paths::dirfd::open_dir_at(handle.as_fd(), &entry.name) {
            Ok(fd) => restore_open_dir(std::fs::File::from(fd), &child),
            // The child was removed after the listing, so there is nothing to restore.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::error!(
                "cannot open {} for cache cleanup: {e}. Fix: check the folder's permissions.",
                child.display()
            ),
        }
    }
}

#[cfg(not(unix))]
fn restore_dir_write_bits(_dir: &Path) {}

/// Windows has no mode to restore, so the walk retries and reports the failure it meets.
#[cfg(not(unix))]
pub(super) fn heal_mode(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(all(test, unix))]
#[allow(clippy::expect_used, reason = "a test: a failed setup must stop it")]
mod tests {
    use super::*;
    use crate::test_log_capture::capture_logs;

    #[test]
    fn a_path_that_cannot_be_read_logs_the_cause_and_a_fix() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("plain-file");
        std::fs::write(&file, "x").expect("write a test file");
        // A file used as a folder makes `symlink_metadata` fail with a non-NotFound error.
        let under_a_file = file.join("child");
        let logs = capture_logs(|| restore_dir_write_bits(&under_a_file));
        assert!(
            logs.contains("cannot read"),
            "the log must name the failure: {logs}"
        );
        assert!(logs.contains("Fix:"), "the log must name a fix: {logs}");
    }

    #[test]
    fn a_missing_folder_has_nothing_to_restore_and_logs_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let logs = capture_logs(|| restore_dir_write_bits(&dir.path().join("absent")));
        assert!(logs.is_empty(), "a missing folder must stay silent: {logs}");
    }

    #[test]
    fn a_read_only_folder_gets_its_owner_bits_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = dir.path().join("read-only");
        std::fs::create_dir(&folder).expect("create a test folder");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555))
            .expect("make the folder read-only");
        restore_dir_write_bits(&folder);
        let mode = std::fs::metadata(&folder)
            .expect("stat the folder")
            .permissions()
            .mode();
        // Restore the mode so the temp dir can be removed.
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755))
            .expect("restore the folder mode");
        assert_eq!(
            mode & 0o700,
            0o700,
            "the owner bits must come back: {mode:o}"
        );
    }

    #[test]
    fn a_link_is_never_chmod_and_its_target_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("target");
        std::fs::create_dir(&target).expect("create a test folder");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o555))
            .expect("make the target read-only");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("create a test link");
        let logs = capture_logs(|| restore_dir_write_bits(&link));
        let mode = std::fs::metadata(&target)
            .expect("stat the target")
            .permissions()
            .mode();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            .expect("restore the target mode");
        assert_eq!(
            mode & 0o777,
            0o555,
            "a link target must keep its mode: {mode:o}"
        );
        assert!(logs.is_empty(), "a link is skipped silently: {logs}");
    }

    #[test]
    fn a_read_only_folder_inside_a_read_only_folder_is_restored_too() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let outer = dir.path().join("outer");
        let inner = outer.join("inner");
        std::fs::create_dir_all(&inner).expect("create nested folders");
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o555))
            .expect("make the inner folder read-only");
        std::fs::set_permissions(&outer, std::fs::Permissions::from_mode(0o555))
            .expect("make the outer folder read-only");
        restore_dir_write_bits(&outer);
        let outer_mode = std::fs::metadata(&outer)
            .expect("stat outer")
            .permissions()
            .mode();
        let inner_mode = std::fs::metadata(&inner)
            .expect("stat inner")
            .permissions()
            .mode();
        // Restore the modes so the temp dir can be removed.
        for folder in [&inner, &outer] {
            std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755))
                .expect("restore the folder mode");
        }
        assert_eq!(outer_mode & 0o700, 0o700, "outer: {outer_mode:o}");
        assert_eq!(inner_mode & 0o700, 0o700, "inner: {inner_mode:o}");
    }

    /// #3223: an unreadable cache folder is healed, so its tree can be removed.
    #[test]
    fn an_unreadable_cache_folder_is_healed_and_removed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = dir.path().join("unreadable");
        std::fs::create_dir_all(folder.join("child")).expect("create nested folders");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o300))
            .expect("make the folder unreadable");
        let result = remove_dir_all_forcing_writable(&folder);
        // Restore a mode that lets the temp dir clean up, whatever the result.
        if folder.exists() {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
                .expect("restore the cache folder mode");
        }
        result.expect("the heal must let the cache folder be removed");
        assert!(!folder.exists(), "the unreadable cache folder must be gone");
    }

    /// #4200: a root that no process can read is healed and listed, so the GC pass is not stopped
    /// by one folder. A folder that cannot be healed keeps the error of the first listing.
    #[test]
    fn a_root_with_no_read_bit_is_healed_and_listed() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("entry")).expect("create entries");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000))
            .expect("make the root unreadable");

        let entries = read_dir_healing(&root, Heal::Fix)
            .expect("healed")
            .expect("present");

        let mode = std::fs::metadata(&root)
            .expect("stat the root")
            .permissions()
            .mode();
        assert_eq!(entries.count(), 1);
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }

    /// #4238: a listing that must not change anything reports the folder as unreadable and keeps
    /// its mode.
    #[test]
    fn report_mode_keeps_an_unreadable_root_unreadable() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("entry")).expect("create entries");
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000))
            .expect("make the root unreadable");

        let err = read_dir_healing(&root, Heal::Report).expect_err("a report does not heal");

        let mode = std::fs::metadata(&root)
            .expect("stat the root")
            .permissions()
            .mode();
        // Let the temp dir clean up, whatever the result.
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700))
            .expect("restore the root mode");
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied, "{err}");
        assert_eq!(mode & 0o777, 0, "the mode must stay 0o000, got {mode:o}");
    }

    /// #4200: a missing folder is gone, not a failure, and a link is never healed.
    #[test]
    fn a_missing_root_is_none_and_a_link_to_an_unreadable_root_is_an_error() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        assert!(
            read_dir_healing(&dir.path().join("absent"), Heal::Fix)
                .expect("a missing folder is not an error")
                .is_none()
        );
        let target = dir.path().join("target");
        std::fs::create_dir(&target).expect("create a test folder");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000))
            .expect("make the target unreadable");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("create a test link");

        let err = read_dir_healing(&link, Heal::Fix).expect_err("a link is not healed");

        let mode = std::fs::metadata(&target)
            .expect("stat the target")
            .permissions()
            .mode();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o700))
            .expect("restore the target mode");
        assert!(err.to_string().contains("the heal failed"), "{err}");
        assert_eq!(mode & 0o777, 0o000, "the target keeps its mode: {mode:o}");
    }

    /// #4200: the mode heal refuses a link, so a target outside the cache keeps its mode.
    #[test]
    fn the_mode_heal_refuses_a_link_and_leaves_its_target_alone() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("target");
        std::fs::create_dir(&target).expect("create a test folder");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o300))
            .expect("make the target unreadable");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("create a test link");

        let err = heal_mode(&link).expect_err("a link is refused");

        let mode = std::fs::metadata(&target)
            .expect("stat the target")
            .permissions()
            .mode();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            .expect("restore the target mode");
        assert!(err.to_string().contains("not a folder"), "{err}");
        assert_eq!(mode & 0o777, 0o300, "the target keeps its mode: {mode:o}");
    }

    /// #3223: a link where an unreadable cache folder should be is never chmod'd by path.
    #[test]
    fn a_link_in_place_of_an_unreadable_folder_keeps_its_target_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let target = dir.path().join("target");
        std::fs::create_dir(&target).expect("create a test folder");
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o300))
            .expect("make the target unreadable");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).expect("create a test link");
        let logs = capture_logs(|| restore_dir_write_bits(&link));
        let mode = std::fs::metadata(&target)
            .expect("stat the target")
            .permissions()
            .mode();
        // Restore the mode so the temp dir can be removed.
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755))
            .expect("restore the target mode");
        assert_eq!(
            mode & 0o777,
            0o300,
            "the link target must keep its mode: {mode:o}"
        );
        assert!(
            logs.is_empty(),
            "a refused link stays silent, as the link test expects: {logs}"
        );
    }
}
