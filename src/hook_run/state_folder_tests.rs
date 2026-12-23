//! The detached children of a hook get an absolute state folder.

use std::path::PathBuf;
use std::process::Command;

use super::consolidation_spawn::consolidation_run_command;
use super::web_fetch::icm_store_command;

fn state_folder(cmd: &Command) -> Option<PathBuf> {
    cmd.get_envs()
        .find(|(name, _)| *name == "LLMENV_STATE_DIR")
        .and_then(|(_, value)| value.map(PathBuf::from))
}

/// The folder that a spawner resolves in this process.
fn expected_state_folder() -> PathBuf {
    super::checkpoint::state_folder::absolute_state_dir().expect("the state folder resolves")
}

#[test]
fn a_respawned_job_sees_the_absolute_state_folder_in_its_own_working_folder() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let mut cmd = Command::new("sh");
    cmd.env("LLMENV_STATE_DIR", "relative-state");
    cmd.args([
        "-c",
        "printf %s \"$LLMENV_STATE_DIR\" > state.tmp && mv state.tmp state.txt",
    ]);

    super::respawn::spawn_detached(cmd, None, dir.path()).expect("the job starts");

    let file = dir.path().join("state.txt");
    for _ in 0..200 {
        if file.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let seen = std::fs::read_to_string(&file).expect("the job wrote the folder");
    assert!(PathBuf::from(&seen).is_absolute(), "got {seen:?}");
}

#[test]
fn each_detached_command_carries_the_absolute_state_folder() {
    for cmd in [
        consolidation_run_command("/bin/llmenv".into(), None),
        icm_store_command("/bin/llmenv".into(), None),
    ] {
        let folder = state_folder(&cmd).expect("the child gets the state folder");
        assert_eq!(folder, expected_state_folder());
    }
}

#[test]
fn the_index_job_wrapper_carries_the_absolute_state_folder() {
    let path = std::path::Path::new("/s/checkpoints/x.json");
    let wrapped =
        super::cbm_index_cmd::index_job_command(Some(path), Some("/bin/llmenv".into()), || {
            Command::new("indexer")
        });

    let folder = state_folder(&wrapped).expect("the child gets the state folder");

    assert_eq!(folder, expected_state_folder());
}
