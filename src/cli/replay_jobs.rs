//! `llmenv doctor --replay-jobs` (#4266).

use crate::hook_run::checkpoint::replay::replay_gave_up;

/// Reset the attempt count of every background job that gave up, and say how many the next
/// session starts will resume.
pub(super) fn run(use_color: bool) -> anyhow::Result<()> {
    let pass = super::doctor_pass(use_color);
    let info = super::doctor_info(use_color);
    let state_dir = crate::paths::state_dir()?;
    let report = replay_gave_up(&state_dir)?;
    for (path, cause) in &report.failed {
        eprintln!("cannot reset {}: {cause}", path.display());
    }
    if report.reset == 0 && report.failed.is_empty() {
        eprintln!("{info} No background job has given up");
    } else if report.reset > 0 {
        eprintln!(
            "{pass} Reset {} background job(s). Each session start resumes up to 20 jobs, and \
             a job runs up to 3 more times.",
            report.reset
        );
    }
    if report.failed.is_empty() {
        Ok(())
    } else {
        anyhow::bail!(
            "{} checkpoint(s) were not reset. Fix: check the permissions of the checkpoint \
             folder, then run the command again",
            report.failed.len()
        )
    }
}
