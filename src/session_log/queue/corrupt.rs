//! The job files of the queue folder that cannot be read.

use std::path::Path;

use crate::hook_run::checkpoint;

/// The one notice for the queued job files that were removed because they cannot be read (#4226).
/// The example is a path, because the notice spools to another project (#3507).
fn corrupt_removed_notice(count: usize, example: &str) -> String {
    let (records, are) = if count == 1 {
        ("record", "is")
    } else {
        ("records", "are")
    };
    format!(
        "llmenv: removed {count} queued session log {records} that cannot be read, so the \
         {records} {are} lost. The first is {example}, and the llmenv log lists each one. Fix: run \
         `llmenv doctor` to check the state folder."
    )
}

fn files_word(count: usize) -> &'static str {
    if count == 1 { "file" } else { "files" }
}

/// The one notice for the queued job files that cannot be read and cannot be removed (#4226).
fn corrupt_stuck_notice(count: usize, example: &str) -> String {
    let files = files_word(count);
    format!(
        "llmenv: {count} queued session log job {files} cannot be read, and cannot be removed. \
         The first is {example}, and the llmenv log lists each one. Fix: run `llmenv doctor` to \
         check the state folder."
    )
}

/// The one notice for the bad files with the record prefix that no drain sends or removes.
fn foreign_notice(count: usize, example: &str) -> String {
    let files = files_word(count);
    format!(
        "llmenv: {count} job {files} named like a session log record cannot be read, and no drain \
         sends or removes them. The first is {example}, and the llmenv log lists each one. Fix: \
         inspect the file, then remove it or run `llmenv drain` with the llmenv build that wrote \
         it."
    )
}

/// The one notice for the queued job files that cannot be read now and stay queued.
fn kept_notice(count: usize, example: &str) -> String {
    let files = files_word(count);
    format!(
        "llmenv: {count} queued session log job {files} cannot be read now, so the {files} stay \
         queued. The first is {example}, and the llmenv log lists each one. Fix: run `llmenv \
         doctor` to check the permissions of the state folder."
    )
}

/// The job files of one pass that cannot be read. Each outcome gives one notice when the value is
/// dropped, with the count and the first path. The log keeps each file with its cause.
pub(super) struct CorruptJobs {
    removed: crate::agent_notice::Batch,
    stuck: crate::agent_notice::Batch,
    kept: crate::agent_notice::Batch,
    foreign: crate::agent_notice::Batch,
}

/// How many job files that cannot be read had each outcome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Tally {
    /// The content is bad, and the file is removed.
    pub(super) removed: usize,
    /// The content is bad, and the file cannot be removed.
    pub(super) stuck: usize,
    /// The file cannot be read now, and stays queued.
    pub(super) kept: usize,
}

impl Tally {
    pub(super) fn add(&mut self, fate: FileFate) {
        match fate {
            FileFate::Removed => self.removed += 1,
            FileFate::Stuck => self.stuck += 1,
            FileFate::Kept => self.kept += 1,
            FileFate::Untouched => {}
        }
    }
}

/// What `CorruptJobs::settle` did with a job file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileFate {
    /// The content is bad, and the file is removed.
    Removed,
    /// The content is bad, and the file cannot be removed.
    Stuck,
    /// The file cannot be read now, and stays queued.
    Kept,
    /// The file is of another kind, is gone, or reads now.
    Untouched,
}

impl CorruptJobs {
    pub(super) fn new() -> Self {
        Self {
            removed: crate::agent_notice::Batch::new(corrupt_removed_notice),
            stuck: crate::agent_notice::Batch::new(corrupt_stuck_notice),
            kept: crate::agent_notice::Batch::new(kept_notice),
            foreign: crate::agent_notice::Batch::new(foreign_notice),
        }
    }

    /// Remove a job file that could not be read, when its content is bad. A read that failed for
    /// another reason leaves the file queued and counted, and the pass goes on, so one file that
    /// never reads does not block the jobs behind it. The file is read again here, and the cause of
    /// that read is the reason in the notice and the log.
    pub(super) fn settle(&mut self, path: &Path) -> FileFate {
        match checkpoint::load(path) {
            // Another process removed the file after the listing.
            Err(_) if crate::hook_run::job_lock::finished(path) => FileFate::Untouched,
            // A checkpoint of another job kind is not a record of this queue, whatever the error.
            Err(e) if is_other_kind(path) => {
                tracing::warn!(
                    file = %path.display(),
                    error = %format!("{e:#}"),
                    "a job file of another kind cannot be read, and stays"
                );
                // A damaged record can carry such a name, so a drain must not call the queue
                // empty.
                if has_record_prefix(path) {
                    let example = path.display().to_string();
                    self.foreign.add(
                        format!("the job file {example} cannot be read: {e:#}"),
                        example,
                    );
                    FileFate::Kept
                } else {
                    FileFate::Untouched
                }
            }
            // A link to no file never reads, so it goes like a file with bad content.
            Err(e) if is_corrupt(&e) || (path.is_symlink() && leads_nowhere(path)) => {
                // The notice of this value says whether the file is gone.
                if self.drop_file(path, &format!("{e:#}")) {
                    FileFate::Removed
                } else {
                    FileFate::Stuck
                }
            }
            Err(e) => {
                tracing::error!(
                    file = %path.display(),
                    error = %format!("{e:#}"),
                    "a queued job cannot be read now, and stays"
                );
                let example = path.display().to_string();
                self.kept.add(
                    format!("the queued session log job {example} cannot be read now: {e:#}"),
                    example,
                );
                FileFate::Kept
            }
            // The file reads now, so the next pass lists it as a job.
            Ok(_) => {
                tracing::warn!(file = %path.display(), "a job file failed its first read and reads now, so it stays");
                FileFate::Kept
            }
        }
    }

    /// Remove a job file that cannot be read. Its record is lost. Returns whether the
    /// file is gone.
    #[must_use]
    fn drop_file(&mut self, path: &Path, reason: &str) -> bool {
        let example = path.display().to_string();
        match checkpoint::complete(path) {
            Ok(()) => {
                tracing::error!(file = %path.display(), reason, "a queued job file with bad content was removed");
                self.removed.add(
                    format!("removed the queued session log record {example}: {reason}"),
                    example,
                );
                true
            }
            Err(e) => {
                tracing::error!(
                    file = %path.display(),
                    reason,
                    error = %format!("{e:#}"),
                    "a queued job file with bad content cannot be removed"
                );
                self.stuck.add(
                    format!(
                        "the queued session log record {example} cannot be read ({reason}) and \
                         its job file cannot be removed: {e:#}"
                    ),
                    example,
                );
                false
            }
        }
    }
}

/// True when the target of the link at `path` can never be read: it is absent, a part of its path
/// is not a folder, or the links form a loop. Another stat error can pass, so the link stays.
fn leads_nowhere(path: &Path) -> bool {
    std::fs::metadata(path).is_err_and(|e| {
        matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ) || e.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error())
    })
}

/// Whether the name starts like a record, whatever follows.
fn has_record_prefix(path: &Path) -> bool {
    let name = path.file_name().and_then(std::ffi::OsStr::to_str);
    name.is_some_and(|name| name.starts_with(checkpoint::JobKind::SessionLogRecord.as_str()))
}

/// Whether a load error says that the content of the job file is bad: a size above the limit, text
/// that is not UTF-8, a file that is not a regular file, or JSON that does not parse. Any other
/// error is a failed read, and a retry can succeed.
pub(super) fn is_corrupt(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<serde_json::Error>()
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidData)
    })
}

/// Whether the job file name says that the file is a job of another kind. The name holds the kind
/// (`{kind}-{key}.json`), so a file that cannot be parsed or read keeps its kind. A key has no
/// hyphen, so a name with more words after the kind of a record is a kind of its own. Another
/// version of llmenv, or a build next to the installed release, writes such a file into the shared
/// checkpoint folder, and this drain must not remove it.
pub(super) fn is_other_kind(path: &Path) -> bool {
    let record = path
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .and_then(|name| name.strip_suffix(".json"))
        .and_then(checkpoint::JobKind::split_stem);
    !matches!(
        record,
        Some((checkpoint::JobKind::SessionLogRecord, key))
            if !key.is_empty() && !key.contains('-')
    )
}

#[cfg(test)]
mod kind_tests;
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod settle_tests;
