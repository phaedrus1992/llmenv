//! The detached children of a session log get an absolute state folder.

use std::path::PathBuf;
use std::process::Command;

use super::{drain_command, record_command};

fn state_folder(cmd: &Command) -> Option<PathBuf> {
    cmd.get_envs()
        .find(|(name, _)| *name == "LLMENV_STATE_DIR")
        .and_then(|(_, value)| value.map(PathBuf::from))
}

#[test]
fn the_record_job_and_the_drainer_get_the_absolute_state_folder() {
    let record = state_folder(&record_command("llmenv".into(), None));
    let drainer = state_folder(&drain_command("llmenv".into()));
    let expected = crate::hook_run::checkpoint::state_folder::absolute_state_dir()
        .expect("the state folder resolves");
    for folder in [record, drainer] {
        assert_eq!(folder.expect("the child gets the state folder"), expected);
    }
}
