//! The folder read that the bundle walks share (#4239).

use std::path::Path;

/// Open `dir` for a bundle walk. A missing folder gives `None`. A bundle root that cannot be read
/// is an error, so the user hears of it (#918). A subfolder that the user locked is skipped with
/// one notice, because one locked folder must not stop the merge of the other files. A subfolder
/// that fails for another cause is an error.
///
/// # Errors
///
/// Returns the read error when `dir` cannot be read, except a permission refusal of a nested
/// folder.
pub(super) fn open_walk_dir(dir: &Path, nested: bool) -> anyhow::Result<Option<std::fs::ReadDir>> {
    match crate::paths::read_dir_optional(dir) {
        Err(e) if nested && is_permission_denied(&e) => {
            crate::agent_notice::record_logged(format!(
                "llmenv: a bundle folder cannot be read, so the files in it are left out of the \
                 merge ({e:#}). Fix: check the permissions of {}, or remove the folder from the \
                 bundle.",
                dir.display()
            ));
            Ok(None)
        }
        other => other,
    }
}

/// Whether the read error of a folder is a refusal by permission. Any other cause, such as an I/O
/// error or a link loop, fails the merge, so a folder is never dropped for a cause that the user
/// did not set.
fn is_permission_denied(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    /// Only a refusal by permission drops a folder. Any other cause fails the merge.
    #[test]
    fn only_a_permission_refusal_counts_as_permission_denied() {
        use std::io::{Error, ErrorKind};
        assert!(is_permission_denied(&anyhow::Error::new(Error::from(
            ErrorKind::PermissionDenied
        ))));
        assert!(!is_permission_denied(&anyhow::Error::new(Error::from(
            ErrorKind::NotFound
        ))));
        assert!(!is_permission_denied(&anyhow::anyhow!("not an io error")));
    }

    #[test]
    fn a_missing_folder_gives_none_for_root_and_subfolder() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("nope");
        assert!(open_walk_dir(&missing, false).unwrap().is_none());
        assert!(open_walk_dir(&missing, true).unwrap().is_none());
    }

    /// A bundle with `rules/ok.md`, `rules/locked/hidden.md` (unreadable), and a root `x` file.
    /// Returns `None` when the platform ignores the mode, such as a run as root.
    #[cfg(unix)]
    fn bundle_with_locked_subfolder(tmp: &Path) -> Option<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let rules = tmp.join("rules");
        std::fs::create_dir_all(rules.join("locked")).unwrap();
        std::fs::write(rules.join("ok.md"), "ok").unwrap();
        std::fs::write(rules.join("locked").join("hidden.md"), "hidden").unwrap();
        let locked = rules.join("locked");
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        if std::fs::read_dir(&locked).is_ok() {
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
            return None;
        }
        Some(locked)
    }

    #[cfg(unix)]
    fn unlock(locked: &Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_file_walk_skips_an_unreadable_subfolder_and_keeps_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let Some(locked) = bundle_with_locked_subfolder(tmp.path()) else {
            return;
        };
        let mut out = std::collections::BTreeMap::new();
        let result = crate::merge::walk(tmp.path(), &tmp.path().join("rules"), &mut out, false);
        unlock(&locked);
        result.unwrap();
        let names: Vec<_> = out
            .keys()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["rules/ok.md"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_rules_walk_skips_an_unreadable_subfolder_and_keeps_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let Some(locked) = bundle_with_locked_subfolder(tmp.path()) else {
            return;
        };
        let result = crate::merge::rules::collect_from_bundle(tmp.path(), "b");
        unlock(&locked);
        let rules = result.unwrap();
        assert_eq!(rules.len(), 1);
        assert!(rules[0].rel.ends_with("ok.md"));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_walk_root_is_still_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let Some(locked) = bundle_with_locked_subfolder(tmp.path()) else {
            return;
        };
        let result = open_walk_dir(&locked, false);
        unlock(&locked);
        assert!(result.is_err());
    }

    #[test]
    fn a_readable_folder_gives_its_entries() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(open_walk_dir(tmp.path(), false).unwrap().is_some());
        assert!(open_walk_dir(tmp.path(), true).unwrap().is_some());
    }
}
