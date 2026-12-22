//! Whether the checkpoint of a job is gone.

use std::path::Path;

/// Whether the job of `checkpoint` is finished: its checkpoint is confirmed absent. A stat error
/// is not a confirmed absence, so the job counts as unfinished and keeps its lock.
pub(super) fn finished(checkpoint: &Path) -> bool {
    match checkpoint.try_exists() {
        Ok(exists) => !exists,
        Err(e) => {
            tracing::error!(
                checkpoint = %checkpoint.display(),
                error = %e,
                "cannot tell if the checkpoint of a job exists, so the job counts as unfinished"
            );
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
    fn a_checkpoint_that_cannot_be_checked_is_not_finished() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a-file");
        std::fs::write(&file, "x").unwrap();

        // A file where a folder belongs makes the stat fail with an error that is not "not found".
        assert!(!finished(&file.join("job.json")));
    }
}
