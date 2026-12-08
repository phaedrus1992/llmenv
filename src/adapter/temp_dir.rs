//! The temp folders that an engine and its subprocesses use (#1379, #4260).
//!
//! Both folders are in the durable state dir, not in the cache folder, because `llmenv clean` and
//! a config edit can delete a cache folder while a shell still points at it. Then a later temp
//! file fails with an error that names neither llmenv nor `TMPDIR`, such as a failed SSH-signed
//! commit.

use std::path::Path;

use anyhow::Context as _;

/// Create the engine folder `<state_dir>/tmp` and the shared folder `<llmenv state>/tmp`. Return the
/// engine folder, for the variable that names one engine, and `TMPDIR`, `TMP`, and `TEMP` set to
/// the shared folder. Every engine gets the same shared folder, so the export of two engines in
/// one shell cannot disagree about `TMPDIR` (#4260). `llmenv clean` sweeps the shared folder.
///
/// # Errors
/// A folder cannot be created, the state folder cannot be found, or a path is not valid UTF-8.
pub(crate) fn temp_dir_vars(state_dir: &Path) -> anyhow::Result<(String, Vec<(String, String)>)> {
    temp_dir_vars_with(state_dir, &crate::paths::state_dir()?.join("tmp"))
}

/// [`temp_dir_vars`] with the shared folder passed in, so a test needs no state folder override.
fn temp_dir_vars_with(
    state_dir: &Path,
    shared_dir: &Path,
) -> anyhow::Result<(String, Vec<(String, String)>)> {
    let engine = folder_text(&state_dir.join("tmp"))?;
    let shared = folder_text(shared_dir)?;
    let vars = ["TMPDIR", "TMP", "TEMP"]
        .into_iter()
        .map(|name| (name.to_owned(), shared.clone()))
        .collect();
    Ok((engine, vars))
}

/// Create `dir` and return its path as text.
fn folder_text(dir: &Path) -> anyhow::Result<String> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    crate::paths::create_dir_owner_only(dir)
        .with_context(|| format!("cannot create the temp folder {}", dir.display()))?;
    dir.to_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow::anyhow!("tmp dir is not valid UTF-8: {}", dir.display()))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::temp_dir_vars_with;

    #[test]
    fn the_variables_name_the_shared_folder_and_the_return_names_the_engine_folder() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("engine-state");
        let shared = root.path().join("shared").join("tmp");

        let (engine, vars) = temp_dir_vars_with(&state, &shared).unwrap();

        assert_eq!(engine, state.join("tmp").to_str().unwrap());
        let names: Vec<&str> = vars.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["TMPDIR", "TMP", "TEMP"]);
        assert!(vars.iter().all(|(_, v)| v == shared.to_str().unwrap()));
        assert!(shared.is_dir() && state.join("tmp").is_dir());
    }

    #[test]
    fn two_engines_get_the_same_shared_folder() {
        let root = tempfile::tempdir().unwrap();
        let shared = root.path().join("shared");
        let (_, claude) = temp_dir_vars_with(&root.path().join("claude"), &shared).unwrap();
        let (_, opencode) = temp_dir_vars_with(&root.path().join("opencode"), &shared).unwrap();
        assert_eq!(claude, opencode);
    }
}
