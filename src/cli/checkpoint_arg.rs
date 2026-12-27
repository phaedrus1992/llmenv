//! The `--checkpoint` argument of a detached child, and the spool that carries its notices.

use std::io::Write as _;
use std::path::PathBuf;

use anyhow::Context as _;

/// The `--checkpoint` path of a detached child, checked to be a checkpoint file under the state
/// dir (#2396). The child deletes and trusts the file, so it must not take an arbitrary path.
/// Every detached child calls this first, so it also spools the child's notices for the next
/// hook run (#3398).
pub(super) fn checked_checkpoint(path: Option<PathBuf>) -> anyhow::Result<Option<PathBuf>> {
    let state_dir = crate::hook_run::checkpoint::state_folder::absolute_state_dir();
    match &state_dir {
        Ok(state_dir) => crate::agent_notice::start_spool(state_dir),
        // Without the spool, a detached job cannot report its notices, so the loss is named (#3507).
        Err(e) => {
            crate::agent_notice::no_state_folder("detached job notices are not recorded", e);
            log_without_state_folder(e)?;
        }
    }
    let Some(path) = path else {
        return Ok(None);
    };
    crate::hook_run::checkpoint::validated_path(&state_dir?, &path).map(Some)
}

/// Write to the detached log that a job has no state folder. Its stderr can go to a null stream,
/// and then this line is the only report (#3634).
///
/// # Errors
/// The log cannot be opened or written, so the job ends with an error code.
fn log_without_state_folder(cause: &anyhow::Error) -> anyhow::Result<()> {
    let path = crate::hook_run::detached_child_log_path()
        .context("a detached job has no state folder and no log")?;
    let mut log = llmenv_paths::open_append_owner_only(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    writeln!(
        log,
        "llmenv: a detached job has no usable state folder: {cause:#}"
    )
    .with_context(|| format!("cannot write {}", path.display()))
}

/// Read the JSON payload of a detached job from stdin. The parent writes it, so it is not input
/// from a person.
pub(super) fn read_job_payload() -> anyhow::Result<String> {
    use std::io::Read;
    let mut payload = String::new();
    std::io::stdin().read_to_string(&mut payload)?;
    Ok(payload)
}
