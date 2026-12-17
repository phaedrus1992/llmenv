//! The attempt count of a job that failed (#4467).

use std::path::Path;

use super::update;

/// Bump the attempt count of a job that failed, and say whether it has used its attempts.
/// A queued job gets `MAX_ATTEMPTS` failed records, so one job that can never succeed does not
/// block the jobs behind it forever (#4467). See `Checkpoint::is_exhausted`.
///
/// # Errors
/// The checkpoint cannot be read or written.
pub(crate) fn note_failure(path: &Path) -> anyhow::Result<bool> {
    let mut exhausted = false;
    update(path, |checkpoint| {
        checkpoint.attempts = checkpoint.attempts.saturating_add(1);
        exhausted = checkpoint.is_exhausted();
    })?;
    Ok(exhausted)
}
