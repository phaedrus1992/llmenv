//! Whether the checkpoint of a job is gone.

use std::path::Path;

/// Whether the job of `checkpoint` is finished: its checkpoint is confirmed absent. A stat error
/// is not a confirmed absence, so the job counts as unfinished and keeps its lock.
pub(crate) fn finished(checkpoint: &Path) -> bool {
    // A link to no file is still an entry of the queue, so the check does not follow it.
    match checkpoint.symlink_metadata() {
        Ok(_) => false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            // One line for each path, because a failure that stays repeats on every pass.
            crate::agent_notice::record_logged(format!(
                "llmenv: cannot tell if the job file {} exists ({e}), so the job counts as \
                 unfinished. Fix: run `llmenv doctor` to check the state folder.",
                checkpoint.display()
            ));
            false
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn a_missing_checkpoint_is_finished_and_a_present_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let present = dir.path().join("present.json");
        std::fs::write(&present, "{}").unwrap();

        assert!(finished(&dir.path().join("missing.json")));
        assert!(!finished(&present));
    }

    #[test]
    fn a_link_to_no_file_is_not_finished() {
        let dir = tempfile::tempdir().unwrap();
        let link = dir.path().join("link.json");
        std::os::unix::fs::symlink(dir.path().join("absent"), &link).unwrap();

        assert!(!finished(&link));
    }

    #[test]
    fn a_checkpoint_that_cannot_be_checked_is_not_finished() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a-file");
        std::fs::write(&file, "x").unwrap();

        // A file where a folder belongs makes the stat fail with an error that is not "not found".
        assert!(!finished(&file.join("job.json")));
    }
}
