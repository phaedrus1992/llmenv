//! The agent notices of a checkpoint that cannot be saved, read, or removed (#4233).

/// The notice for job inputs that do not serialize (#4233). The cause is in the log only.
pub(super) const UNSERIALIZABLE_NOTICE: &str = "llmenv: a job checkpoint is not written, so the job runs \
     without resume. Fix: report this to the llmenv maintainers. The cause is in the llmenv log.";

/// The notice for an earlier index checkpoint that cannot be read (#4233).
pub(super) const EARLIER_UNREADABLE_NOTICE: &str = "llmenv: the earlier code index checkpoint cannot be read, \
     so its attempt count restarts at 1. Fix: run `llmenv doctor` to check the state folder.";

/// The notice for a checkpoint that cannot be written (#4233).
pub(super) const NOT_WRITTEN_NOTICE: &str = "llmenv: a job checkpoint is not written, so the job runs without \
     resume. Fix: check the permissions of the checkpoint folder. The cause is in the llmenv log.";

/// The notice for a finished job whose checkpoint cannot be removed (#4233).
pub(super) const STAYS_NOTICE: &str = "llmenv: a background job finished, but its checkpoint stays, so a later \
     session can run it again. Fix: run `llmenv doctor` to check the state folder.";
