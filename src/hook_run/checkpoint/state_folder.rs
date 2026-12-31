//! The state folder as an absolute path, for a detached job and for the process that spawns it.

use std::path::{Path, PathBuf};

/// `dir` as an absolute path. A detached job moves into the working folder of its project, and a
/// relative `LLMENV_STATE_DIR` would then name another folder. The spawner resolves the path
/// against its own working folder, where it read the variable, so the spawner and the child name
/// one folder.
///
/// # Errors
/// The working folder cannot be read, so the path cannot be made absolute.
fn absolute(dir: &Path) -> anyhow::Result<PathBuf> {
    std::path::absolute(dir).map_err(|e| {
        anyhow::anyhow!(
            "cannot make the state folder {} absolute: {e}. Fix: set LLMENV_STATE_DIR to an \
             absolute path.",
            dir.display()
        )
    })
}

/// The state folder, as an absolute path.
///
/// # Errors
/// The state folder cannot be found, or cannot be made absolute.
pub(crate) fn absolute_state_dir() -> anyhow::Result<PathBuf> {
    absolute(&crate::paths::state_dir()?)
}

/// The state folder of `llmenv drain`, which must be an absolute path. The drain moves into the
/// project of each job, and a lookup of `LLMENV_STATE_DIR` there would name another folder.
///
/// # Errors
/// The state folder cannot be found, or `LLMENV_STATE_DIR` holds a relative path.
pub(crate) fn drain_state_dir() -> anyhow::Result<PathBuf> {
    require_absolute(crate::paths::state_dir()?)
}

fn require_absolute(dir: PathBuf) -> anyhow::Result<PathBuf> {
    anyhow::ensure!(
        dir.is_absolute(),
        "the state folder {} is a relative path, and `llmenv drain` moves into the project of each \
         job. Fix: set LLMENV_STATE_DIR to an absolute path.",
        dir.display()
    );
    Ok(dir)
}

/// The state folder that the spawner writes checkpoints into. The child checks its `--checkpoint`
/// path against the absolute folder, so the spawner writes the path in that form. `None` when the
/// folder is not known, and `skipped` names the loss in a notice.
pub(super) fn spawner_dir(dir: anyhow::Result<PathBuf>, skipped: &str) -> Option<PathBuf> {
    dir.and_then(|dir| absolute(&dir))
        .inspect_err(|e| crate::agent_notice::no_state_folder(skipped, e))
        .ok()
}

/// Give a detached `llmenv` child the absolute state folder in `LLMENV_STATE_DIR`. The child
/// reads the variable after it moves into the working folder of its project, so a relative value
/// would name another folder there. A value that the caller already set on the command stays, and
/// is made absolute. A folder that cannot be found or made absolute gives a notice.
pub(crate) fn pin(cmd: &mut std::process::Command) {
    pin_to(cmd, crate::paths::state_dir());
}

fn pin_to(cmd: &mut std::process::Command, dir: anyhow::Result<PathBuf>) {
    let dir = match cmd.get_envs().find(|(name, _)| *name == "LLMENV_STATE_DIR") {
        // The caller removed the variable on purpose, so the child uses its default folder.
        Some((_, None)) => return,
        // A value that the caller set follows the rules of `paths::state_dir`: an empty value is
        // not set, and a leading `~` is the home folder.
        Some((_, Some(value))) if !value.is_empty() => value
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("LLMENV_STATE_DIR is not valid UTF-8"))
            .and_then(crate::paths::expand_tilde)
            .map(PathBuf::from),
        _ => dir,
    };
    // A caller value that cannot resolve here stays on the command. The child reads it with the
    // same rules, fails with the same error, and so never runs in another folder.
    if let Some(dir) = spawner_dir(dir, "a detached job may use another state folder") {
        cmd.env("LLMENV_STATE_DIR", dir);
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn a_relative_state_folder_gives_an_absolute_spawner_folder() {
        let dir = spawner_dir(Ok(PathBuf::from("relative-state")), "a test").unwrap();
        assert!(dir.is_absolute(), "{}", dir.display());
        assert_eq!(dir, std::env::current_dir().unwrap().join("relative-state"));
    }

    #[test]
    fn the_drain_refuses_a_relative_state_folder_and_names_the_fix() {
        let error = require_absolute(PathBuf::from("relative-state")).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("relative-state"), "{text}");
        assert!(
            text.contains("set LLMENV_STATE_DIR to an absolute path"),
            "{text}"
        );
    }

    #[test]
    fn the_drain_takes_an_absolute_state_folder_as_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            require_absolute(tmp.path().to_path_buf()).unwrap(),
            tmp.path().to_path_buf()
        );
    }

    #[test]
    fn an_absolute_state_folder_stays_as_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            spawner_dir(Ok(tmp.path().to_path_buf()), "a test"),
            Some(tmp.path().to_path_buf())
        );
    }

    #[test]
    fn an_unknown_state_folder_gives_no_spawner_folder_and_a_notice() {
        let cause = "no HOME for the test of the spawner folder";

        assert_eq!(
            spawner_dir(
                Err(anyhow::anyhow!(cause)),
                "a detached job runs with no checkpoint"
            ),
            None
        );

        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(
            notices.contains("a detached job runs with no checkpoint") && notices.contains(cause),
            "{notices}"
        );
        crate::agent_notice::forget_containing(cause);
    }

    fn pinned(cmd: &std::process::Command) -> Option<PathBuf> {
        cmd.get_envs()
            .find(|(name, _)| *name == "LLMENV_STATE_DIR")
            .and_then(|(_, value)| value.map(PathBuf::from))
    }

    proptest::proptest! {
        /// Whatever relative folder a caller sets, the child gets an absolute one, and a second
        /// pin of that value changes nothing.
        #[test]
        fn a_folder_that_the_caller_set_always_reaches_the_child_absolute(
            folder in "[a-z][a-z./-]{0,19}",
        ) {
            let mut cmd = std::process::Command::new("llmenv");
            cmd.env("LLMENV_STATE_DIR", &folder);
            pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));
            let first = pinned(&cmd).unwrap();
            proptest::prop_assert_eq!(&first, &std::env::current_dir().unwrap().join(&folder));

            pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));
            proptest::prop_assert_eq!(pinned(&cmd).unwrap(), first);
        }
    }

    #[test]
    fn a_relative_state_folder_reaches_a_child_as_an_absolute_path() {
        let mut cmd = std::process::Command::new("llmenv");
        pin_to(&mut cmd, Ok(PathBuf::from("relative-state")));
        assert_eq!(
            pinned(&cmd),
            Some(std::env::current_dir().unwrap().join("relative-state"))
        );
    }

    #[test]
    fn a_state_folder_that_the_caller_set_on_the_command_stays() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cmd = std::process::Command::new("llmenv");
        cmd.env("LLMENV_STATE_DIR", tmp.path());

        pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));

        assert_eq!(pinned(&cmd), Some(tmp.path().to_path_buf()));
    }

    #[test]
    fn a_folder_that_cannot_resolve_stays_for_the_child_to_refuse() {
        use std::os::unix::ffi::OsStringExt;
        let cause = "LLMENV_STATE_DIR is not valid UTF-8";
        let raw = std::ffi::OsString::from_vec(b"relative-\xff-state".to_vec());
        let mut cmd = std::process::Command::new("llmenv");
        cmd.env("LLMENV_STATE_DIR", &raw);

        pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));

        // The child reads the same bytes, and `paths::state_dir` refuses them.
        let kept = cmd.get_envs().find(|(name, _)| *name == "LLMENV_STATE_DIR");
        assert_eq!(kept.and_then(|(_, value)| value), Some(raw.as_os_str()));
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains(cause), "{notices}");
        crate::agent_notice::forget_containing(cause);
    }

    #[test]
    fn a_relative_folder_that_the_caller_set_becomes_absolute() {
        let mut cmd = std::process::Command::new("llmenv");
        cmd.env("LLMENV_STATE_DIR", "isolated-state");

        pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));

        assert_eq!(
            pinned(&cmd),
            Some(std::env::current_dir().unwrap().join("isolated-state"))
        );
    }

    #[test]
    fn a_folder_that_cannot_be_found_gives_the_notice_of_the_pin() {
        let cause = "no HOME for the test of the pin";
        let mut cmd = std::process::Command::new("llmenv");

        pin_to(&mut cmd, Err(anyhow::anyhow!(cause)));

        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(
            notices.contains("a detached job may use another state folder")
                && notices.contains(cause),
            "{notices}"
        );
        crate::agent_notice::forget_containing(cause);
    }

    #[test]
    fn a_variable_that_the_caller_removed_stays_removed() {
        let mut cmd = std::process::Command::new("llmenv");
        cmd.env_remove("LLMENV_STATE_DIR");

        pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));

        assert_eq!(pinned(&cmd), None);
    }

    #[test]
    fn a_folder_with_a_leading_tilde_that_the_caller_set_is_the_home_folder() {
        let mut cmd = std::process::Command::new("llmenv");
        cmd.env("LLMENV_STATE_DIR", "~/llmenv-state-4557");

        pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));

        let folder = pinned(&cmd).unwrap();
        assert!(
            folder.is_absolute() && !folder.to_string_lossy().contains('~'),
            "{folder:?}"
        );
        assert!(folder.ends_with("llmenv-state-4557"), "{folder:?}");
    }

    #[test]
    fn an_empty_value_that_the_caller_set_is_not_set() {
        let mut cmd = std::process::Command::new("llmenv");
        cmd.env("LLMENV_STATE_DIR", "");

        pin_to(&mut cmd, Ok(PathBuf::from("/the/parent/folder")));

        assert_eq!(pinned(&cmd), Some(PathBuf::from("/the/parent/folder")));
    }

    #[test]
    fn an_unknown_state_folder_leaves_the_child_environment_alone() {
        let mut cmd = std::process::Command::new("llmenv");
        pin_to(&mut cmd, Err(anyhow::anyhow!("no HOME")));
        assert_eq!(pinned(&cmd), None);
    }
}
