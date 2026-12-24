//! The temp folders of an engine and its subprocesses (#1379, #4260).
//!
//! The folders are in the durable state dir, not in the cache folder, because `llmenv clean` and a
//! config edit can delete a cache folder while a process still points at it. Then a later temp
//! file fails with an error that names neither llmenv nor `TMPDIR`, such as a failed SSH-signed
//! commit.
//!
//! Only an engine and what it starts get `TMPDIR`, `TMP`, and `TEMP`. The shell of the user gets
//! `LLMENV_TMPDIR` and keeps its own temp variables.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::Context as _;

/// The variable that names the shared temp folder in the shell of the user.
pub(crate) const SHARED_VAR: &str = "LLMENV_TMPDIR";
/// llmenv puts this into the temp variables of each engine, so `export` knows an engine shell.
pub(crate) const ENGINE_MARKER: &str = "LLMENV_ENGINE_TMP";
/// The state folder of the user. `LLMENV_STATE_DIR` in a shell holds the folder of an engine.
const ROOT_VAR: &str = llmenv_config::STATE_ROOT_ENV;
/// llmenv writes this file into a state folder whose temp folder it uses.
const ROOT_MARKER: &str = ".llmenv-state";
/// The variables that programs read to find their temp folder.
const TEMP_VARS: [&str; 3] = ["TMPDIR", "TMP", "TEMP"];

/// The shared temp folder, `<llmenv state>/tmp`. `llmenv clean` sweeps it.
///
/// # Errors
/// The state folder cannot be found.
pub(crate) fn shared_dir() -> anyhow::Result<PathBuf> {
    Ok(state_root()?.join("tmp"))
}

/// The state folder of the user. `export` sets `LLMENV_STATE_DIR` to the folder of one engine, so
/// a later run in that shell reads [`ROOT_VAR`].
///
/// # Errors
/// The state folder cannot be found.
pub(crate) fn state_root() -> anyhow::Result<PathBuf> {
    Ok(resolve_root()?.0)
}

/// [`state_root`], and whether to record the result in [`ROOT_VAR`]. A recorded folder that is not
/// accepted now stays in the shell, because it can come back, such as with a volume. A value that
/// can never be accepted is replaced.
fn resolve_root() -> anyhow::Result<(PathBuf, bool)> {
    let state = crate::paths::state_dir()?;
    if !is_engine_state(&state) {
        let full = std::path::absolute(&state)
            .with_context(|| format!("cannot make {} absolute", state.display()))?;
        return Ok((full, true));
    }
    let Some(value) = std::env::var_os(ROOT_VAR).filter(|value| !value.is_empty()) else {
        return Ok((crate::paths::default_state_dir()?, true));
    };
    let recorded = PathBuf::from(value);
    match check_root(&recorded) {
        Ok(()) => Ok((recorded, true)),
        Err(Rejected { reason, never }) => {
            crate::agent_notice::record_logged(format!(
                "llmenv: {ROOT_VAR} is {}, which {reason}, so the temp folder is under the \
                 default state folder. Fix: run `llmenv export` with LLMENV_STATE_DIR set to your \
                 state folder.",
                recorded.display()
            ));
            Ok((crate::paths::default_state_dir()?, never))
        }
    }
}

/// Why a recorded folder is not accepted.
#[derive(Debug, PartialEq)]
struct Rejected {
    reason: String,
    /// No later run can accept the value, so it does not stay in the shell.
    never: bool,
}

/// Whether a recorded folder is one of llmenv. `clean` deletes files under it, so it must hold
/// [`ROOT_MARKER`] (#4667).
fn check_root(dir: &Path) -> Result<(), Rejected> {
    let never = |reason: &str| {
        Err(Rejected {
            reason: reason.to_owned(),
            never: true,
        })
    };
    if !dir.is_absolute() {
        return never("is not an absolute path");
    }
    if is_engine_state(dir) {
        return never("is the state folder of an engine");
    }
    let reason = match std::fs::metadata(dir.join(ROOT_MARKER)) {
        Ok(marker) if marker.is_file() => return Ok(()),
        Ok(_) => format!("has a {ROOT_MARKER} entry that is not a file"),
        Err(e) => format!("has no readable {ROOT_MARKER} file ({e})"),
    };
    Err(Rejected {
        reason,
        never: false,
    })
}

/// Puts [`ROOT_MARKER`] into the state folder of the user, so a later run accepts it. A folder that
/// exists keeps its mode, and can be a link.
fn mark_root(root: &Path) {
    let marker = root.join(ROOT_MARKER);
    if marker.is_file() {
        return;
    }
    let folder = if root.is_dir() {
        Ok(())
    } else {
        crate::paths::create_dir_owner_only(root)
    };
    if let Err(e) = folder.and_then(|()| crate::paths::write_owner_only(&marker, b"")) {
        crate::agent_notice::record_logged(format!(
            "llmenv: cannot write {} ({e:#}), so a later run in this shell uses the default state \
             folder. Fix: check the owner and the mode of the state folder.",
            marker.display()
        ));
    }
}

/// The temp folders that a sweep of `state_dir` covers: its own `tmp`, and the shared folder when
/// `state_dir` is the folder of one engine.
pub(crate) fn sweep_dirs(state_dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut dirs = vec![state_dir.join("tmp")];
    if is_engine_state(state_dir) {
        let shared = shared_dir()?;
        if !dirs.contains(&shared) {
            dirs.push(shared);
        }
    }
    Ok(dirs)
}

/// Whether `dir` is `<cache>/<engine>/state`, which `export` gives as `LLMENV_STATE_DIR`.
fn is_engine_state(dir: &Path) -> bool {
    let engine = dir.parent().and_then(Path::file_name);
    dir.ends_with("state")
        && engine.is_some_and(|name| {
            crate::adapter::registered_adapters()
                .iter()
                .any(|a| name == a.name())
        })
}

/// The variables of the config of an engine: [`TEMP_VARS`] and [`SHARED_VAR`], all set to the
/// shared folder, which this creates, and [`ENGINE_MARKER`]. A temp variable that `bundle_env`
/// sets keeps its value. A folder that cannot be used leaves only the values of the bundle, so the
/// rest of the engine config still renders.
pub(crate) fn engine_env(bundle_env: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let dir = shared_dir()
        .and_then(|dir| create(&dir))
        .map_err(|e| {
            crate::agent_notice::record_logged(format!(
                "llmenv: the engine config has no llmenv temp folder, because the folder is not \
                 usable ({e:#}). Fix: check the owner and the mode of the state folder."
            ));
        })
        .ok();
    let mut env: BTreeMap<String, String> = TEMP_VARS
        .into_iter()
        .filter_map(|name| {
            let value = bundle_env.get(name).or(dir.as_ref())?;
            Some((name.to_owned(), value.clone()))
        })
        .collect();
    if let Some(dir) = dir {
        env.insert(SHARED_VAR.to_owned(), dir);
        record_root(&mut env);
        env.insert(ENGINE_MARKER.to_owned(), "1".to_owned());
    }
    env
}

/// Adds [`ROOT_VAR`] to `vars` and marks that folder. A recorded folder that a later run can accept
/// stays as it is. A relative value or an engine state folder is replaced with the default state
/// folder. A folder name that is not UTF-8 is not recorded.
pub(crate) fn record_root(vars: &mut BTreeMap<String, String>) {
    // A state folder that cannot be found has no temp folder either, which is reported there.
    let Ok((root, true)) = resolve_root() else {
        return;
    };
    mark_root(&root);
    match root.to_str() {
        Some(text) => {
            vars.insert(ROOT_VAR.to_owned(), text.to_owned());
        }
        None => crate::agent_notice::record_logged(format!(
            "llmenv: the state folder {} is not valid UTF-8, so {ROOT_VAR} is not set and a later \
             run in this shell uses the default state folder. Fix: use a UTF-8 folder name.",
            root.display()
        )),
    }
}

/// The temp variables that a bundle sets itself.
pub(crate) fn bundle_temp_vars(
    bundle_env: &BTreeMap<String, String>,
) -> BTreeMap<&'static str, &str> {
    TEMP_VARS
        .into_iter()
        .filter_map(|name| Some((name, bundle_env.get(name)?.as_str())))
        .collect()
}

/// Create `dir` with access for the owner only, and return its path as text.
///
/// # Errors
/// The folder cannot be created, or its path is not valid UTF-8.
pub(crate) fn create(dir: &Path) -> anyhow::Result<String> {
    crate::paths::create_dir_owner_only(dir)
        .with_context(|| format!("cannot create the temp folder {}", dir.display()))?;
    dir.to_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("the temp folder is not valid UTF-8: {}", dir.display()))
}

/// The variables of [`TEMP_VARS`] that still hold a folder that an earlier llmenv exported: the
/// shared folder, or `<cache_root>/<engine>/state/tmp`. `export` unsets them.
pub(crate) fn stale_shell_vars(
    lookup: impl Fn(&str) -> Option<OsString>,
    shared: &Path,
    cache_root: &Path,
) -> Vec<&'static str> {
    TEMP_VARS
        .into_iter()
        .filter(|name| {
            lookup(name).is_some_and(|value| is_llmenv_temp(Path::new(&value), shared, cache_root))
        })
        .collect()
}

fn is_llmenv_temp(value: &Path, shared: &Path, cache_root: &Path) -> bool {
    if value == shared {
        return true;
    }
    let Ok(rest) = value.strip_prefix(cache_root) else {
        return false;
    };
    rest.components().count() == 3
        && rest.components().skip(1).collect::<PathBuf>() == Path::new("state/tmp")
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::{check_root, create, engine_env, is_engine_state, mark_root, stale_shell_vars};
    use proptest::prelude::*;
    use std::ffi::OsString;
    use std::path::Path;

    fn stale(value: &str) -> Vec<&'static str> {
        stale_shell_vars(
            |name| (name == "TMPDIR").then(|| OsString::from(value)),
            Path::new("/s/tmp"),
            Path::new("/c"),
        )
    }

    #[test]
    fn an_old_llmenv_value_is_stale() {
        for value in [
            "/s/tmp",
            "/s/tmp/",
            "/c/claude-code/state/tmp",
            "/c/opencode/state/tmp",
        ] {
            assert_eq!(stale(value), ["TMPDIR"], "{value}");
        }
    }

    #[test]
    fn a_value_of_the_user_stays() {
        for value in [
            "",
            "/tmp",
            "/s/tmp/mine",
            "/c",
            "/c/state/tmp",
            "/c/a/b/state/tmp",
            "/c/claude-code/state",
            "/elsewhere/claude-code/state/tmp",
        ] {
            assert!(stale(value).is_empty(), "{value}");
        }
    }

    #[test]
    fn each_variable_is_judged_on_its_own() {
        let out = stale_shell_vars(
            |name| {
                Some(OsString::from(if name == "TMP" {
                    "/mine"
                } else {
                    "/s/tmp"
                }))
            },
            Path::new("/s/tmp"),
            Path::new("/c"),
        );
        assert_eq!(out, ["TMPDIR", "TEMP"]);
    }

    #[test]
    fn create_makes_the_folder_and_its_parents() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("a").join("tmp");
        assert_eq!(create(&dir).unwrap(), dir.to_str().unwrap());
        assert!(dir.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn create_gives_access_to_the_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("tmp");
        create(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn a_bundle_value_wins_for_a_temp_variable_only() {
        let bundle = [("TMPDIR", "/mine"), ("LLMENV_TMPDIR", "/other")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        let env = engine_env(&bundle);
        assert_eq!(env["TMPDIR"], "/mine");
        assert_eq!(env["TMP"], env["LLMENV_TMPDIR"]);
        assert_ne!(env["LLMENV_TMPDIR"], "/other");
    }

    #[test]
    fn a_marker_that_cannot_be_written_leaves_the_folder_unaccepted() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("file");
        std::fs::write(&root, "x").unwrap();
        mark_root(&root);
        assert!(check_root(&root).is_err());
    }

    #[test]
    fn a_marker_that_is_not_a_file_is_not_accepted() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(super::ROOT_MARKER)).unwrap();
        assert!(check_root(dir.path()).is_err());
    }

    #[test]
    fn an_engine_state_folder_is_told_apart() {
        assert!(is_engine_state(Path::new("/c/claude-code/state")));
        for dir in ["/s", "/c/claude-code", "/c/other/state", "/c/state"] {
            assert!(!is_engine_state(Path::new(dir)), "{dir}");
        }
    }

    proptest! {
        #[test]
        fn a_relative_folder_is_never_accepted(path in "[a-z]{1,6}(/[a-z]{1,6}){0,4}") {
            prop_assert!(check_root(Path::new(&path)).is_err());
        }

        #[test]
        fn a_marked_folder_is_accepted(name in "[a-zA-Z0-9 _.-]{1,20}") {
            prop_assume!(name != "." && name != "..");
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().join(&name);
            prop_assert!(check_root(&root).is_err());
            mark_root(&root);
            prop_assert_eq!(check_root(&root), Ok(()));
        }

        #[test]
        fn a_value_outside_the_cache_is_never_stale(path in "(/[a-z]{1,6}){1,5}") {
            prop_assume!(!path.starts_with("/c/") && path != "/s/tmp");
            prop_assert!(stale(&path).is_empty());
        }

        #[test]
        fn the_temp_folder_of_any_engine_is_stale(engine in "[a-z-]{1,20}") {
            let value = format!("/c/{engine}/state/tmp");
            prop_assert_eq!(stale(&value), ["TMPDIR"]);
        }
    }
}
