//! Removal of one stale owned path when a render reconciles a reused cache folder (#246, #4184).

use std::path::Path;

use crate::materialize::manifest::CacheManifest;

/// Remove every path that `previous` owned and `current` does not, and return the manifest to
/// write. A path that could not be removed stays owned there, so the next render tries again.
pub(crate) fn reconcile(
    cache_path: &Path,
    previous: &CacheManifest,
    current: &CacheManifest,
) -> CacheManifest {
    let failed: Vec<String> = previous
        .stale_against(current)
        .into_iter()
        .filter(|ghost| remove_ghost(cache_path, ghost, current))
        .collect();
    let mut manifest = current.clone();
    manifest.owned.extend(failed);
    manifest
}

/// Remove the stale owned path `ghost` from `cache_path`. A file is removed. A folder is removed
/// with its content only when it is a `skills/<name>` folder and the current manifest owns
/// nothing inside it: a skill that is gone leaves the files that its scripts wrote
/// (`__pycache__`, `.coverage`), and `remove_file` cannot remove a folder, so the folder failed
/// every adapter with "missing SKILL.md" (#4184). Any other folder stays, because it may hold
/// state that llmenv does not own.
///
/// Returns `true` when the removal failed, so the caller keeps `ghost` in the manifest and the
/// next render tries again.
pub(crate) fn remove_ghost(cache_path: &Path, ghost: &str, current: &CacheManifest) -> bool {
    // The previous manifest is deserialized raw, bypassing `CacheManifest::new`'s filter. A
    // tampered dotfile could carry a `..` or absolute path that `join` resolves outside the
    // cache, so reconciliation can never delete a foreign file.
    if crate::paths::is_unsafe_join_target(ghost) {
        tracing::warn!("refusing to delete unsafe owned path from manifest: {ghost}");
        return false;
    }
    let victim = cache_path.join(ghost);
    if has_symlink_parent(&victim, cache_path) {
        tracing::warn!(
            "refusing to delete {}: a parent folder is a symlink",
            victim.display()
        );
        return false;
    }
    let is_folder = match std::fs::symlink_metadata(&victim) {
        Ok(meta) => meta.is_dir(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return false,
        Err(e) => {
            tracing::error!("cannot read the stale cache path {}: {e}", victim.display());
            return true;
        }
    };
    let removed = if !is_folder {
        std::fs::remove_file(&victim)
    } else if is_removable_folder(ghost, current) {
        std::fs::remove_dir_all(&victim)
    } else {
        tracing::debug!("keeping the stale cache folder {}", victim.display());
        return false;
    };
    match removed {
        Ok(()) => {
            tracing::debug!("removed stale cache path {}", victim.display());
            false
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            tracing::error!("removing stale cache path {}: {e}", victim.display());
            true
        }
    }
}

/// Whether a folder between `cache_path` and `victim` is a symlink. `remove_dir_all` resolves such
/// a folder, so the delete would land outside the cache.
fn has_symlink_parent(victim: &Path, cache_path: &Path) -> bool {
    victim
        .ancestors()
        .skip(1)
        .take_while(|dir| *dir != cache_path && dir.starts_with(cache_path))
        .any(|dir| std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_symlink()))
}

/// Whether `ghost` is a `skills/<name>` folder with nothing that the current manifest owns inside.
fn is_removable_folder(ghost: &str, current: &CacheManifest) -> bool {
    let mut parts = ghost.split('/');
    // `is_valid_short_name` rejects `.` and `..`, which would name the skills folder itself.
    let is_skill_folder = parts.next() == Some("skills")
        && parts.next().is_some_and(crate::paths::is_valid_short_name)
        && parts.next().is_none();
    let owns_inside = current.owned.iter().any(|path| {
        path.strip_prefix(ghost)
            .is_some_and(|rest| rest.starts_with('/'))
    });
    is_skill_folder && !owns_inside
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]
mod tests {
    use std::path::PathBuf;

    use proptest::prelude::*;

    use super::*;

    proptest! {
        // A folder is removable only as `skills/<name>` with a valid name and no current file
        // inside it. This states the bound of a recursive delete.
        #[test]
        fn a_folder_is_removable_only_as_a_valid_skill_name_with_nothing_owned_inside(
            ghost in "[a-z.]{0,3}(/[a-z.]{0,3}){0,3}",
            owned in proptest::collection::vec("[a-z.]{1,3}(/[a-z.]{1,3}){0,3}", 0..6),
        ) {
            let current = manifest(&owned.iter().map(String::as_str).collect::<Vec<_>>());
            if is_removable_folder(&ghost, &current) {
                let name = ghost.strip_prefix("skills/").unwrap();
                prop_assert!(crate::paths::is_valid_short_name(name));
                prop_assert!(!name.contains('/'));
                let inside = format!("{ghost}/");
                prop_assert!(!current.owned.iter().any(|p| p.starts_with(&inside)));
            }
        }
    }

    fn manifest(owned: &[&str]) -> CacheManifest {
        CacheManifest::new("hash", owned.iter().map(PathBuf::from))
    }

    /// A `skills/coordinator` folder that holds the files a script wrote and no `SKILL.md`.
    fn leftover(root: &Path) -> PathBuf {
        let folder = root.join("skills").join("coordinator");
        std::fs::create_dir_all(folder.join("scripts").join("__pycache__")).unwrap();
        std::fs::write(folder.join("scripts").join(".coverage"), "x").unwrap();
        folder
    }

    // #4184: the reported case. The skill is gone, and only generated files are left.
    #[test]
    fn a_stale_skill_folder_with_generated_files_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let folder = leftover(root.path());
        remove_ghost(root.path(), "skills/coordinator", &manifest(&[]));
        assert!(!folder.exists(), "the stale skill folder must be removed");
    }

    #[test]
    fn a_skill_folder_that_the_current_render_owns_a_file_in_stays() {
        let root = tempfile::tempdir().unwrap();
        let folder = leftover(root.path());
        let current = manifest(&["skills/coordinator/SKILL.md"]);
        remove_ghost(root.path(), "skills/coordinator", &current);
        assert!(folder.exists());
    }

    #[test]
    fn a_stale_folder_that_is_not_a_skill_folder_stays() {
        let root = tempfile::tempdir().unwrap();
        let plugin = root.path().join("plugins").join("x");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("state.json"), "{}").unwrap();
        remove_ghost(root.path(), "plugins/x", &manifest(&[]));
        assert!(plugin.join("state.json").exists());
        let nested = root.path().join("skills").join("a").join("b");
        std::fs::create_dir_all(&nested).unwrap();
        remove_ghost(root.path(), "skills/a/b", &manifest(&[]));
        assert!(nested.exists(), "only skills/<name> is a skill folder");
    }

    #[test]
    fn a_stale_file_is_removed_and_a_missing_one_is_not_an_error() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("old.txt");
        std::fs::write(&file, "x").unwrap();
        remove_ghost(root.path(), "old.txt", &manifest(&[]));
        assert!(!file.exists());
        remove_ghost(root.path(), "old.txt", &manifest(&[]));
    }

    #[test]
    fn a_path_that_leaves_the_cache_is_never_followed() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        let outside = root.path().join("outside.txt");
        std::fs::write(&outside, "x").unwrap();
        remove_ghost(&cache, "../outside.txt", &manifest(&[]));
        assert!(outside.exists());
    }

    // A tampered manifest entry `skills/.` names the skills folder itself.
    #[test]
    fn a_dot_name_never_removes_the_skills_folder() {
        let root = tempfile::tempdir().unwrap();
        let folder = leftover(root.path());
        remove_ghost(root.path(), "skills/.", &manifest(&[]));
        remove_ghost(root.path(), "skills/..", &manifest(&[]));
        assert!(folder.exists(), "the skills folder must survive");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_parent_folder_is_never_followed() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        let outside = root.path().join("outside");
        std::fs::create_dir_all(outside.join("coordinator")).unwrap();
        std::os::unix::fs::symlink(&outside, cache.join("skills")).unwrap();
        remove_ghost(&cache, "skills/coordinator", &manifest(&[]));
        assert!(outside.join("coordinator").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_removal_asks_the_caller_to_keep_the_path() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let folder = leftover(root.path());
        let skills = root.path().join("skills");
        std::fs::set_permissions(&skills, std::fs::Permissions::from_mode(0o500)).unwrap();
        let retry = remove_ghost(root.path(), "skills/coordinator", &manifest(&[]));
        std::fs::set_permissions(&skills, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A superuser can remove the folder anyway, which is no failure to report.
        assert_eq!(retry, folder.exists());
    }

    #[test]
    fn nothing_to_retry_after_a_removal_or_for_a_missing_path() {
        let root = tempfile::tempdir().unwrap();
        leftover(root.path());
        assert!(!remove_ghost(
            root.path(),
            "skills/coordinator",
            &manifest(&[])
        ));
        assert!(!remove_ghost(
            root.path(),
            "skills/coordinator",
            &manifest(&[])
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_named_like_a_skill_folder_is_removed_as_a_link_only() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep.txt"), "x").unwrap();
        std::fs::create_dir(root.path().join("skills")).unwrap();
        let link = root.path().join("skills").join("coordinator");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        remove_ghost(root.path(), "skills/coordinator", &manifest(&[]));
        assert!(link.symlink_metadata().is_err(), "the link must be removed");
        assert!(
            target.join("keep.txt").exists(),
            "the link target must survive"
        );
    }
}
