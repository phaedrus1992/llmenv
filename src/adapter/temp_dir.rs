//! The temp folders of an engine and its subprocesses (#1379, #4260).
//!
//! The folders are in the durable state dir, not in the cache folder, because `llmenv clean` and a
//! config edit can delete a cache folder while a process still points at it. Then a later temp
//! file fails with an error that names neither llmenv nor `TMPDIR`, such as a failed SSH-signed
//! commit.
//!
//! Only an engine and what it starts get `TMPDIR`, `TMP`, and `TEMP`. The shell of the user gets
//! `LLMENV_TMPDIR` and keeps its own temp variables.

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use anyhow::Context as _;

/// The variable that names the shared temp folder in the shell of the user.
pub(crate) const SHARED_VAR: &str = "LLMENV_TMPDIR";
/// The variables that programs read to find their temp folder.
pub(crate) const TEMP_VARS: [&str; 3] = ["TMPDIR", "TMP", "TEMP"];

/// The shared temp folder, `<llmenv state>/tmp`. `llmenv clean` sweeps it.
///
/// # Errors
/// The state folder cannot be found.
pub(crate) fn shared_dir() -> anyhow::Result<PathBuf> {
    Ok(crate::paths::state_dir()?.join("tmp"))
}

/// [`TEMP_VARS`] set to the shared folder, for the config of an engine. It creates no folder.
///
/// # Errors
/// The state folder cannot be found, or its path is not valid UTF-8.
pub(crate) fn engine_env() -> anyhow::Result<Vec<(String, String)>> {
    let dir = text(&shared_dir()?)?;
    Ok(TEMP_VARS
        .into_iter()
        .map(|name| (name.to_owned(), dir.clone()))
        .collect())
}

/// Create `dir` with access for the owner only, and return its path as text.
///
/// # Errors
/// The folder cannot be created, or its path is not valid UTF-8.
pub(crate) fn create(dir: &Path) -> anyhow::Result<String> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    crate::paths::create_dir_owner_only(dir)
        .with_context(|| format!("cannot create the temp folder {}", dir.display()))?;
    text(dir)
}

fn text(dir: &Path) -> anyhow::Result<String> {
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
    let parts: Vec<Component<'_>> = rest.components().collect();
    matches!(
        parts.as_slice(),
        [Component::Normal(_), state, tmp]
            if state.as_os_str() == "state" && tmp.as_os_str() == "tmp"
    )
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::{create, stale_shell_vars};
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
}
