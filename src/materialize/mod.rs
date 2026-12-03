pub mod cache;
pub(crate) mod cbm_sweep;
pub(crate) mod cbm_units;
mod dir_size;
pub(crate) mod expiry;
pub(crate) mod ghost;
pub(crate) mod inherit;
pub mod manifest;
pub(crate) mod merge_cache;
pub(crate) mod open_files;
pub(crate) mod schema_gen;
pub mod state;
mod status_data;
pub(crate) mod tmp_sweep;

pub(crate) use status_data::{ConfigStaleInputs, collect_status_data};

use anyhow::Context as _;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::config::HashingMode;
use crate::merge::MergedManifest;

/// Outcome of [`materialize`]: the folder llmenv rendered into, plus the
/// content hash it rendered (so callers can record it in the dotfile without
/// re-hashing).
#[derive(Debug, Clone)]
pub struct Rendered {
    /// The materialized folder (`<cache_root>/<adapter>/<folder_name>`).
    pub path: PathBuf,
    /// The content hash of `m` (the [`cache::hash_manifest`] result).
    pub hash: String,
}

/// Materialize the bundle files of `m` into a subdirectory of `cache_root`,
/// named per the active [`HashingMode`] (#246).
///
/// - [`HashingMode::Loose`]: folder = `<shape>`. Selection-addressed, version
///   agnostic; written in place (folder reused across content edits + upgrades).
/// - [`HashingMode::Normal`]: folder = `<version_major>/<shape>`. Reused across
///   content edits within a major-version generation; written in place.
/// - [`HashingMode::Strict`]: folder = `{VERSION_TAG}-{hash}`. Writes are staged
///   to a per-call `.tmp/` dir and atomically renamed into place; an existing
///   destination is a no-op (byte-identical by construction).
///
/// Loose/normal write in place (no staging swap) because the folder is the
/// agent's live config dir for the whole session — a swap would destroy foreign
/// in-session state (#175). Stale-file reconciliation against the owned-set
/// manifest happens in the orchestrator after the adapter runs.
///
/// This function only handles `m.files` (raw bundle content). The agent adapter
/// writes the native files (CLAUDE.md, settings.json, …) on top, and the
/// orchestrator records the combined owned set + content hash in the dotfile.
pub fn materialize(m: &MergedManifest, cache_root: &Path) -> anyhow::Result<Rendered> {
    let shape = cache::shape(&BTreeSet::new(), &BTreeSet::new());
    materialize_with_mode(m, cache_root, HashingMode::default(), &shape)
}

/// [`materialize`] with an explicit mode + selection `shape`. `materialize` is
/// the default-mode, empty-selection convenience wrapper used by tests and
/// callers that don't thread config through.
pub fn materialize_with_mode(
    m: &MergedManifest,
    cache_root: &Path,
    mode: HashingMode,
    shape: &str,
) -> anyhow::Result<Rendered> {
    let cache_start = std::time::Instant::now();
    let hash = cache::hash_manifest(m)?;
    let folder = cache::folder_name(mode, shape, &hash);
    let dest = cache_root.join(&folder);

    // Owner-only (#1198): hardens/self-heals `cache_root` itself before any
    // mode-specific branch, including the early-return fast paths below —
    // create_dir_owner_only's self-heal only touches the exact path it's
    // called on, so calling it later (or only on `dest`, a descendant) would
    // leave a *pre-existing* cache_root from an older llmenv (created via
    // bare create_dir_all) world-readable forever.
    crate::paths::create_dir_owner_only(cache_root)?;

    match mode {
        // Loose/normal reuse one folder across content edits: write in place,
        // never swap (the folder is the agent's live home). Stale-file cleanup
        // is the orchestrator's job via the owned-set manifest. Not part of
        // the content_hash cache's hit/miss telemetry (#1260): every call
        // writes, there's no hit/miss distinction to report.
        HashingMode::Loose | HashingMode::Normal => {
            write_in_place(m, &dest)?;
            return Ok(Rendered { path: dest, hash });
        }
        // Strict mode: a content-hashed folder that already exists is
        // byte-identical, so reuse it untouched.
        // A file at this path is not a cached folder, so it must not be reused (#2657).
        HashingMode::Strict if is_real_dir(&dest) => {
            crate::cache_trace::emit_cache_trace("content_hash", true, cache_start.elapsed(), None);
            return Ok(Rendered { path: dest, hash });
        }
        HashingMode::Strict => {}
    }
    crate::cache_trace::emit_cache_trace("content_hash", false, cache_start.elapsed(), None);

    // Per-call staging directory: `<folder>.<pid>.<nanos>.tmp`. Each concurrent
    // writer gets its own staging path, so they cannot clobber each other on
    // the way in. GC sweeps anything ending in `.tmp` regardless of age.
    let staging = cache_root.join(format!(
        "{folder}.{pid}.{nanos}.tmp",
        pid = std::process::id(),
        nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir(&staging)?;
    // Rules text (m.agents_md) is rendered by the per-agent adapter under its
    // native filename (CLAUDE.md, AGENTS.md, etc.) — not written here.
    for (rel, abs) in &m.files {
        if crate::paths::is_unsafe_join_target(rel.to_string_lossy().as_ref()) {
            anyhow::bail!("path traversal in bundle file: {}", rel.display());
        }
        let out = staging.join(rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_bundle_file(abs, &out)?;
    }
    match std::fs::rename(&staging, &dest) {
        Ok(()) => Ok(Rendered { path: dest, hash }),
        Err(e) => {
            // Another concurrent writer raced us to the same hash. Their dir
            // is byte-identical (same hash ⇒ same contents), so accept it
            // and drop our staging.
            if let Err(rm) = std::fs::remove_dir_all(&staging) {
                // A failed cleanup must not hide the rename error below it.
                tracing::error!("cannot remove staging dir {}: {rm}", staging.display());
            }
            // Only a directory is a copy that can be used. A file at `dest` is an error (#2657).
            // A link to a directory is not a copy that this pass wrote, so it is an error too.
            if is_real_dir(&dest) {
                // A concurrent writer that won the race is a normal outcome, so this is debug only.
                tracing::debug!(
                    "rename into {} failed, so the copy already there is used: {e}",
                    dest.display()
                );
                Ok(Rendered { path: dest, hash })
            } else {
                Err(anyhow::Error::new(e).context(format!(
                    "cannot move the staged bundle to {}. Fix: remove what is at that path, then \
                     regenerate.",
                    dest.display()
                )))
            }
        }
    }
}

/// Copy `m.files` into `dest` in place (loose/normal mode). No staging swap:
/// `dest` is the agent's live config dir, so foreign in-session files survive.
/// Stale llmenv-owned files from a prior render are reconciled separately by
/// the orchestrator against the owned-set manifest — this function only writes
/// the current content. Idempotent: re-copying the same bytes is harmless.
///
/// If `m.files` is empty, `dest` is not created (skip empty directories). If
/// `dest` already exists but becomes empty after reconciliation, it will be
/// cleaned up by the adapter or orchestrator's owned-set reconciliation.
fn write_in_place(m: &MergedManifest, dest: &Path) -> anyhow::Result<()> {
    if m.files.is_empty() {
        return Ok(());
    }
    // Owner-only (#1198): the Strict-mode path was hardened in #1196, but
    // Loose/Normal — llmenv's *default* mode — took this separate code path
    // and was left unprotected. `cache_root` itself is now hardened by the
    // caller (materialize_with_mode) before reaching here; this call
    // additionally hardens `dest` and anything between it and `cache_root`.
    // Files/subdirs written inside `dest` stay plain — contained by the
    // hardened tree above them, same as materialize_with_mode's own Strict
    // staging dir (created plain, since it's nested under the now-always-
    // hardened `cache_root`).
    crate::paths::create_dir_owner_only(dest)?;
    for (rel, abs) in &m.files {
        if crate::paths::is_unsafe_join_target(rel.to_string_lossy().as_ref()) {
            anyhow::bail!("path traversal in bundle file: {}", rel.display());
        }
        let out = dest.join(rel);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_bundle_file(abs, &out)?;
    }
    prune_empty_dirs(dest)?;
    Ok(())
}

/// Copy one bundle file to `out` with its executable bit, because a skill or a hook can run a
/// script of the bundle directly.
/// Whether `path` is a directory and not a link to one.
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn write_bundle_file(abs: &Path, out: &Path) -> anyhow::Result<()> {
    use std::io::Write as _;
    let content = crate::paths::bounded::asset(abs)?;
    let cannot = |why: &dyn std::fmt::Display| {
        format!(
            "cannot write {}: {why}. Fix: check the free space and the permissions of its folder, \
             then retry.",
            out.display()
        )
    };
    // A node that is not a regular file is refused before the open. A named pipe is then not
    // opened, and a file is not emptied for a node that the open would refuse. A link has its own
    // refusal at the open.
    if let Ok(meta) = std::fs::symlink_metadata(out)
        && !meta.is_file()
        && !meta.file_type().is_symlink()
    {
        anyhow::bail!(
            "cannot write {}: it is not a regular file. Fix: remove it, then retry.",
            out.display()
        );
    }
    // The open refuses a link at `out`, and the mode change runs on the same handle, so a link
    // swapped in after the open cannot redirect either step (#3203). The open does not truncate:
    // the file is emptied only after the type check, so a refused node keeps its content.
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true);
    // O_NOFOLLOW refuses a link. O_NONBLOCK keeps the open of a node that appears after the check
    // from waiting for a reader. `custom_flags` replaces the earlier flags, so one call sets both.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        opts.custom_flags(flags.bits().cast_signed());
    }
    #[cfg(not(unix))]
    crate::paths::refuse_symlink(&mut opts);
    let mut file = opts.open(out).with_context(|| {
        format!(
            "cannot write {}. Fix: remove the link at this path, then retry.",
            out.display()
        )
    })?;
    if !file
        .metadata()
        .with_context(|| cannot(&"it cannot be inspected"))?
        .is_file()
    {
        anyhow::bail!(
            "cannot write {}: it is not a regular file. Fix: remove it, then retry.",
            out.display()
        );
    }
    file.set_len(0)
        .with_context(|| cannot(&"it cannot be emptied"))?;
    file.write_all(&content)
        .with_context(|| cannot(&"the copy failed"))?;
    #[cfg(unix)]
    if crate::paths::is_executable(abs)? {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = file
            .metadata()
            .with_context(|| cannot(&"it cannot be inspected"))?
            .permissions()
            .mode();
        file.set_permissions(std::fs::Permissions::from_mode(mode | 0o100))
            .with_context(|| cannot(&"its executable bit cannot be set"))?;
    }
    Ok(())
}

/// Remove empty directories under `root` (excluding `root` itself), walking
/// bottom-up so child dirs are pruned before their parents. Called after each
/// render pass to clean up dirs from bundles that contributed no files (#336).
///
/// Per-entry errors are non-fatal: a leftover empty dir is cosmetically bad
/// but not a correctness failure.
pub(crate) fn prune_empty_dirs(root: &Path) -> anyhow::Result<()> {
    use std::os::fd::AsFd as _;

    // #1066: `root` is resolved once and the walk descends by file descriptor.
    // The path-based version recursed with `read_dir` on each path it had just
    // stat'd, so an intermediate directory swapped for a symlink redirected
    // the walk — and this walk *removes* directories, so a redirected one
    // deletes empty directories somewhere the caller never named.
    let dir = match crate::paths::dirfd::open_dir_nofollow(root) {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(anyhow::anyhow!("reading directory {}: {e}", root.display())),
    };
    prune_empty_dirs_at(dir.as_fd(), root);
    Ok(())
}

/// Remove empty directories under an already-open `dir`, bottom-up. `root` is
/// never removed — only entries beneath it — which is what the caller relies
/// on when pruning a tree it still intends to use.
///
/// Failures are warned rather than propagated, matching the previous
/// behaviour: pruning is opportunistic tidying, and a directory that can't be
/// read or removed is not a reason to fail the export around it.
fn prune_empty_dirs_at(dir: std::os::fd::BorrowedFd<'_>, at: &Path) {
    use std::os::fd::AsFd as _;

    let entries = match crate::paths::dirfd::read_dir_entries(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::warn!("prune_empty_dirs: could not read {}: {e}", at.display());
            return;
        }
    };
    for entry in entries {
        if !entry.is_dir() {
            continue;
        }
        let child_at = at.join(&entry.name);
        let child = match crate::paths::dirfd::open_dir_at(dir, &entry.name) {
            Ok(child) => child,
            Err(e) => {
                tracing::warn!(
                    "prune_empty_dirs: could not read {}: {e}",
                    child_at.display()
                );
                continue;
            }
        };
        prune_empty_dirs_at(child.as_fd(), &child_at);
        // Re-read rather than tracking a count: the recursion above may have
        // emptied it, and something else may have filled it.
        let now_empty = crate::paths::dirfd::read_dir_entries(child.as_fd())
            .is_ok_and(|remaining| remaining.is_empty());
        if now_empty && let Err(e) = crate::paths::dirfd::remove_dir_at(dir, &entry.name) {
            tracing::warn!(
                "prune_empty_dirs: could not remove {}: {e}",
                child_at.display()
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::merge::MergedManifest;
    use proptest::prelude::*;
    use std::collections::BTreeMap;

    /// A skill or a hook can run a bundle script directly, so each render mode keeps its
    /// executable bit, and a plain file stays plain.
    #[cfg(unix)]
    #[test]
    fn a_bundle_script_keeps_its_executable_bit_in_each_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let script = tmp.path().join("run.sh");
        std::fs::write(&script, b"#!/bin/sh\n").expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let plain = tmp.path().join("notes.md");
        std::fs::write(&plain, b"x").expect("write plain");
        let mut files = BTreeMap::new();
        files.insert(PathBuf::from("skills/s/scripts/run.sh"), script);
        files.insert(PathBuf::from("skills/s/notes.md"), plain);
        let m = MergedManifest {
            files,
            ..Default::default()
        };
        // Normal mode writes in place on every call, so its second pass writes over files that
        // already have the bit.
        for (mode, pass) in [
            (HashingMode::Strict, 1),
            (HashingMode::Normal, 1),
            (HashingMode::Normal, 2),
        ] {
            let cache = tmp.path().join(format!("cache-{mode:?}"));
            let out = materialize_with_mode(&m, &cache, mode, "")
                .expect("render")
                .path;
            let mode = format!("{mode:?} pass {pass}");
            let mode_of = |rel: &str| {
                std::fs::metadata(out.join(rel))
                    .expect("rendered file")
                    .permissions()
                    .mode()
            };
            assert_ne!(mode_of("skills/s/scripts/run.sh") & 0o100, 0, "{mode}");
            assert_eq!(mode_of("skills/s/notes.md") & 0o111, 0, "{mode}");
        }
    }

    /// #149: a bundle file with a `..` component must be rejected, not joined
    /// into staging (which would escape the cache dir).
    #[test]
    fn materialize_rejects_path_traversal_in_files() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let src = tmp.path().join("src.txt");
        std::fs::write(&src, b"x").expect("write src");
        let cache = tmp.path().join("cache");

        let mut files = BTreeMap::new();
        files.insert(PathBuf::from("../escape.txt"), src);
        let m = MergedManifest {
            files,
            ..Default::default()
        };
        let err = materialize(&m, &cache).expect_err("must reject traversal");
        assert!(
            err.to_string().contains("traversal"),
            "unexpected error: {err}"
        );
    }

    /// #2657: a file at the content-hash path is not a cached folder. Strict mode must not return
    /// it as a hit. It may fail, or it may produce a real directory at that path.
    #[test]
    fn strict_mode_does_not_reuse_a_file_at_the_hash_path() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let cache = tmp.path().join("cache");
        std::fs::create_dir_all(&cache).expect("cache dir");
        let src = tmp.path().join("src.txt");
        std::fs::write(&src, b"x").expect("write src");
        let mut files = BTreeMap::new();
        files.insert(PathBuf::from("a.txt"), src);
        let m = MergedManifest {
            files,
            ..Default::default()
        };
        let hash = cache::hash_manifest(&m).expect("hash");
        let folder = cache::folder_name(HashingMode::Strict, "", &hash);
        std::fs::write(cache.join(&folder), b"not a folder").expect("squatter file");

        let result = materialize_with_mode(&m, &cache, HashingMode::Strict, "");
        assert!(
            result.as_ref().is_err() || result.as_ref().is_ok_and(|r| r.path.is_dir()),
            "a file at the hash path was returned as a cached folder: {result:?}"
        );
    }

    /// #149: an absolute `rel` would escape staging via Path::join's
    /// "absolute argument discards base" rule. Must be rejected.
    #[test]
    fn materialize_rejects_absolute_path_in_files() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let src = tmp.path().join("src.txt");
        std::fs::write(&src, b"x").expect("write src");
        let cache = tmp.path().join("cache");

        let mut files = BTreeMap::new();
        files.insert(PathBuf::from("/etc/llmenv-escape.txt"), src);
        let m = MergedManifest {
            files,
            ..Default::default()
        };
        let err = materialize(&m, &cache).expect_err("must reject absolute path");
        assert!(
            err.to_string().contains("traversal"),
            "unexpected error: {err}"
        );
    }

    // #341: prune_empty_dirs — root is never removed regardless of tree shape.
    proptest! {
        #[test]
        fn prune_empty_dirs_never_removes_root(
            dirs in proptest::collection::vec("[a-z]{1,6}", 0..8_usize)
        ) {
            let tmp = tempfile::TempDir::new().expect("tempdir");
            let root = tmp.path().join("out");
            std::fs::create_dir_all(&root).expect("create root");
            for d in &dirs {
                std::fs::create_dir_all(root.join(d)).expect("create subdir");
            }
            prune_empty_dirs(&root).expect("prune");
            prop_assert!(root.exists(), "root must survive prune");
        }
    }

    // #341: prune_empty_dirs — files in subdirs are preserved.
    proptest! {
        #[test]
        fn prune_empty_dirs_preserves_files(
            dir in "[a-z]{1,6}",
            filename in "[a-z]{1,6}"
        ) {
            let tmp = tempfile::TempDir::new().expect("tempdir");
            let root = tmp.path().join("out");
            let subdir = root.join(&dir);
            std::fs::create_dir_all(&subdir).expect("create subdir");
            let file = subdir.join(&filename);
            std::fs::write(&file, b"content").expect("write file");
            prune_empty_dirs(&root).expect("prune");
            prop_assert!(file.exists(), "file must survive prune");
            prop_assert!(subdir.exists(), "non-empty dir must survive prune");
        }
    }

    // #341: prune_empty_dirs — idempotent: second run produces same result.
    proptest! {
        #[test]
        fn prune_empty_dirs_is_idempotent(
            dirs in proptest::collection::vec("[a-z]{1,6}", 0..6_usize)
        ) {
            let tmp = tempfile::TempDir::new().expect("tempdir");
            let root = tmp.path().join("out");
            std::fs::create_dir_all(&root).expect("create root");
            for d in &dirs {
                std::fs::create_dir_all(root.join(d)).expect("create subdir");
            }
            prune_empty_dirs(&root).expect("first prune");
            prune_empty_dirs(&root).expect("second prune");
            prop_assert!(root.exists(), "root must still exist after second prune");
        }
    }

    #[cfg(unix)]
    #[test]
    fn write_bundle_file_refuses_a_link_at_the_destination() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("source.sh");
        std::fs::write(&source, b"echo new\n").expect("write the source");
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"keep me").expect("write the victim");
        let out = dir.path().join("out.sh");
        std::os::unix::fs::symlink(&victim, &out).expect("plant a link at the destination");
        assert!(
            write_bundle_file(&source, &out).is_err(),
            "a link at the destination must fail"
        );
        assert_eq!(std::fs::read(&victim).expect("read the victim"), b"keep me");
    }

    #[cfg(unix)]
    #[test]
    fn write_bundle_file_refuses_a_named_pipe_without_waiting() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("source.sh");
        std::fs::write(&source, b"echo new\n").expect("write the source");
        let out = dir.path().join("out.sh");
        let made = std::process::Command::new("mkfifo")
            .arg(&out)
            .status()
            .expect("run mkfifo");
        assert!(made.success(), "mkfifo must work");
        let err = write_bundle_file(&source, &out).expect_err("a named pipe must fail, not block");
        assert!(format!("{err:#}").contains("not a regular file"), "{err:#}");
    }

    #[cfg(unix)]
    #[test]
    fn write_bundle_file_replaces_a_longer_file_without_a_tail() {
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("source.sh");
        std::fs::write(&source, b"new\n").expect("write the source");
        let out = dir.path().join("out.sh");
        std::fs::write(&out, b"a much longer old content\n").expect("write the old file");
        write_bundle_file(&source, &out).expect("replace the file");
        assert_eq!(std::fs::read(&out).expect("read"), b"new\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_directory_is_not_a_real_directory() {
        let dir = tempfile::tempdir().expect("temp dir");
        let real = dir.path().join("real");
        std::fs::create_dir(&real).expect("make the directory");
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).expect("make the link");
        assert!(is_real_dir(&real));
        assert!(!is_real_dir(&link));
        assert!(!is_real_dir(&dir.path().join("missing")));
    }

    #[cfg(unix)]
    #[test]
    fn write_bundle_file_copies_content_and_keeps_the_executable_bit() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let source = dir.path().join("hook.sh");
        std::fs::write(&source, b"echo hi\n").expect("write the source");
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o755))
            .expect("make the source executable");
        let out = dir.path().join("out.sh");
        write_bundle_file(&source, &out).expect("copy the file");
        assert_eq!(std::fs::read(&out).expect("read the copy"), b"echo hi\n");
        let mode = std::fs::metadata(&out)
            .expect("stat the copy")
            .permissions()
            .mode();
        assert_ne!(mode & 0o100, 0, "the copy must stay executable: {mode:o}");
    }
}
