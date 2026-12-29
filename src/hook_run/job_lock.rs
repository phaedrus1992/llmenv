//! The lock of one detached job (#3914, #4040, #3913).
//!
//! A detached job can run twice on one checkpoint: a slow job that is past its deadline runs
//! beside its respawn, and two sessions of one project start two jobs. The job holds the system
//! lock on a file while it runs, so a second job stops at once. The holder writes its process id
//! and its start time into the file, so a second job can tell the agent about a holder that hangs.
//! The index job and the store jobs lock a file beside the checkpoint. The consolidation job locks
//! a file of its project, because each run has its own checkpoint.
//! llmenv ships for Linux and macOS, so this module uses the Unix file calls.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use crate::hook_run::checkpoint::{JobKind, now_secs};

mod attempts;
mod finished;
use attempts::give_back_attempt;
pub(crate) use attempts::give_back_resume_attempt;
pub(crate) use finished::finished;

/// The lock file of the job whose checkpoint is `checkpoint_path`.
pub(crate) fn beside(checkpoint_path: &Path) -> PathBuf {
    checkpoint_path.with_extension("lock")
}

/// The lock file of the consolidation job of the project of `cwd`. The key is the project name,
/// so two folders of one repository share it. Each run has its own checkpoint, so a lock beside
/// the checkpoint would not stop two runs of one project. The file sits in the folder of
/// `checkpoint_path`.
///
/// # Errors
/// The checkpoint folder is unknown.
pub(crate) fn of_project(
    checkpoint_path: &Path,
    kind: JobKind,
    cwd: &Path,
) -> anyhow::Result<PathBuf> {
    of_key(checkpoint_path, kind, &project_key(cwd))
}

/// The lock key that a new `checkpoint` stores. Only a consolidation job has one, and only when
/// its project can be read. A stored folder path would give a second job of the project another
/// lock (#4792).
pub(crate) fn key_of(checkpoint: &crate::hook_run::checkpoint::Checkpoint) -> Option<String> {
    let cwd = checkpoint.cwd.as_deref()?;
    if checkpoint.kind != JobKind::Consolidation {
        return None;
    }
    crate::memory::project::session_project(Path::new(cwd))
        .inspect_err(|e| tracing::warn!("no project name for the lock of a job in {cwd}: {e:#}"))
        .ok()
}

/// The project name is the same from a subfolder and from a linked worktree. A name that cannot
/// be read falls back to the folder, and the job itself reports the cause.
fn project_key(cwd: &Path) -> String {
    crate::memory::project::session_project(cwd).unwrap_or_else(|e| {
        tracing::warn!(
            "no project name for {}, so the folder names the lock: {e:#}",
            cwd.display()
        );
        cwd.display().to_string()
    })
}

fn of_key(checkpoint_path: &Path, kind: JobKind, key: &str) -> anyhow::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let folder = checkpoint_path.parent().ok_or_else(|| {
        anyhow::anyhow!(
            "the checkpoint {} has no folder, so the {} lock has no place. Fix: pass the path of \
             a checkpoint file.",
            checkpoint_path.display(),
            kind.as_str()
        )
    })?;
    let digest = Sha256::digest(key.as_bytes());
    let short = hex::encode(digest);
    Ok(folder.join(format!("{}-{}.lock", kind.as_str(), &short[..16])))
}

/// The lock that a job of the checkpoint at `path` takes while it runs, so a resume takes the same
/// one. A consolidation job locks its project: the key that the checkpoint stored, or for an older
/// checkpoint the folder that it recorded. Every other job locks a file beside its checkpoint.
///
/// # Errors
/// The checkpoint folder is unknown.
pub(crate) fn of_checkpoint(
    path: &Path,
    checkpoint: &crate::hook_run::checkpoint::Checkpoint,
) -> anyhow::Result<PathBuf> {
    if let Some(key) = &checkpoint.lock_key {
        return of_key(path, JobKind::Consolidation, key);
    }
    match (checkpoint.kind, checkpoint.cwd.as_deref()) {
        (JobKind::Consolidation, Some(cwd)) => {
            of_project(path, JobKind::Consolidation, Path::new(cwd))
        }
        (JobKind::Consolidation, None) => {
            tracing::warn!(
                "the checkpoint {} records no working directory, so its lock covers this \
                 checkpoint only and not the project",
                path.display()
            );
            Ok(beside(path))
        }
        _ => Ok(beside(path)),
    }
}

/// How often [`take`] opens the lock file again after a finished job removed or replaced it.
const TAKE_TRIES: usize = 3;

/// A job lock that this process holds. A drop clears the holder text, so no later notice names
/// this process.
#[derive(Debug)]
pub(crate) struct Held(File);

impl Drop for Held {
    fn drop(&mut self) {
        // The lock is still held here, so no other holder can lose its text.
        if let Err(e) = self.0.set_len(0) {
            tracing::warn!("cannot clear the holder text of a job lock: {e}");
        }
    }
}

/// The lock at `lock` for a job of `kind`, or `None` when another job holds it. The lock is the
/// system lock on the open file, which the system releases when the job exits, even after a
/// crash. A job that crashed leaves its holder text until the next holder writes its own.
///
/// # Errors
/// The lock file cannot be opened, the system refuses the lock for a reason other than a holder,
/// or the lock file cannot be compared with the open file.
pub(crate) fn take(lock: &Path, kind: JobKind) -> anyhow::Result<Option<Held>> {
    take_after_open(lock, kind, || {})
}

/// [`take`] with a step between the open and the lock, so a test can remove the file there.
fn take_after_open(
    lock: &Path,
    kind: JobKind,
    mut after_open: impl FnMut(),
) -> anyhow::Result<Option<Held>> {
    let job = kind.as_str();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    crate::paths::refuse_symlink(&mut options);
    for _ in 0..TAKE_TRIES {
        let file = options.open(lock).map_err(|e| {
            anyhow::anyhow!(
                "the {job} lock {} cannot be opened: {e}. Fix: check that the state folder is \
                 writable.",
                lock.display()
            )
        })?;
        after_open();
        match file.try_lock() {
            Ok(()) if is_the_file_at(&file, lock)? => {
                record_holder(&file, lock, job)?;
                return Ok(Some(Held(file)));
            }
            // A finished job removed this file, so the next open gets the file that counts.
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Error(e)) => {
                return Err(anyhow::anyhow!(
                    "the {job} lock {} cannot be taken: {e}. Fix: check that the state folder is \
                     writable.",
                    lock.display()
                ));
            }
        }
    }
    Ok(None)
}

/// Whether `lock` still names the open `file`. A finished job removes its lock file, and a job that
/// opened the old file before then would hold a lock that no later job can see.
///
/// # Errors
/// The lock file cannot be checked for a reason other than its absence. The job is not held by
/// another job then, so the caller must not report it as held.
pub(crate) fn is_the_file_at(file: &File, lock: &Path) -> anyhow::Result<bool> {
    use std::os::unix::fs::MetadataExt as _;
    match (file.metadata(), std::fs::metadata(lock)) {
        (Ok(open), Ok(named)) => Ok(open.dev() == named.dev() && open.ino() == named.ino()),
        // The lock file is gone, so a finished job removed it.
        (_, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        (open, named) => Err(anyhow::anyhow!(
            "the lock {} cannot be compared with the open file (open file: {:?}, named file: {:?}). \
             Fix: check the permissions of the state folder.",
            lock.display(),
            open.err(),
            named.err()
        )),
    }
}

/// Writes the process id and the start time into the lock file. A failed write only costs the
/// hung-holder notice, so it is logged and the job goes on.
///
/// # Errors
/// The text of an earlier holder cannot be cleared. The notice would tell the agent to stop that
/// process.
fn record_holder(mut file: &File, lock: &Path, job: &str) -> anyhow::Result<()> {
    use std::io::Write as _;
    let written = file
        .set_len(0)
        .and_then(|()| writeln!(file, "{} {}", std::process::id(), now_secs()));
    if let Err(e) = written {
        tracing::warn!(
            "cannot record the holder in the {job} lock {}: {e}",
            lock.display()
        );
        file.set_len(0).map_err(|e| {
            anyhow::anyhow!(
                "cannot clear the {job} lock {}: {e}. Fix: check that the state folder is \
                 writable.",
                lock.display()
            )
        })?;
    }
    Ok(())
}

/// Logs that a job holds the lock at `lock`, so this job stops. A holder that has run longer than
/// the deadline of `kind` is probably hung, and the agent is told how to end it.
pub(crate) fn note_busy(lock: &Path, kind: JobKind) {
    let job = kind.as_str();
    let held = read_holder(lock).unwrap_or_else(|e| {
        tracing::warn!(
            "cannot read the holder of the {job} lock {}: {e}",
            lock.display()
        );
        String::new()
    });
    match hung_notice(&held, now_secs(), kind) {
        Some(notice) => crate::agent_notice::record_logged(notice),
        None => tracing::info!(
            lock = %lock.display(),
            "another {job} job is running, so this job stops"
        ),
    }
}

/// Run `job` while this process holds the lock at `lock`. Gives `None` when another job holds the
/// lock, or when `checkpoint` is named and no longer exists: the job that held the lock before
/// this one finished it. The first job settles the checkpoint, so a stopped job leaves it alone.
/// A stopped job gives back the resume attempt that started it, so a busy lock never makes a job
/// give up. The job removes the lock file of its checkpoint through `checkpoint::complete`.
///
/// # Errors
/// The lock cannot be opened or taken.
pub(crate) fn run_locked<T>(
    lock: &Path,
    kind: JobKind,
    checkpoint: Option<&Path>,
    job: impl FnOnce() -> T,
) -> anyhow::Result<Option<T>> {
    let Some(held) = take(lock, kind)? else {
        note_busy(lock, kind);
        if let Some(path) = checkpoint {
            give_back_attempt(path);
        }
        return Ok(None);
    };
    if let Some(path) = checkpoint.filter(|path| finished(path)) {
        tracing::info!(
            lock = %lock.display(),
            "the {} job already finished, so this job stops",
            kind.as_str()
        );
        if beside(path) == lock {
            remove_if_finished(path);
        }
        drop(held);
        return Ok(None);
    }
    let result = job();
    drop(held);
    Ok(Some(result))
}

/// The lock beside the checkpoint at `checkpoint`, for a caller that runs the job in its own
/// process. `None` when another job holds the lock, which `note_busy` has told, or when the
/// checkpoint is gone: the job that held the lock before finished it.
///
/// # Errors
/// The lock cannot be opened or taken.
pub(crate) fn take_unfinished(checkpoint: &Path, kind: JobKind) -> anyhow::Result<Option<Held>> {
    let lock = beside(checkpoint);
    let Some(held) = take(&lock, kind)? else {
        note_busy(&lock, kind);
        return Ok(None);
    };
    if !finished(checkpoint) {
        return Ok(Some(held));
    }
    // The checkpoint is gone, and the lock above made its file again.
    remove_if_finished(checkpoint);
    drop(held);
    Ok(None)
}

/// True when no process can hold `lock`, so a failed [`take`] of it hides no holder: there is no
/// lock file, or the entry is not a file. A stat error is not a confirmed absence.
pub(crate) fn no_holder(lock: &Path) -> bool {
    match lock.symlink_metadata() {
        Ok(entry) => !entry.is_file(),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Remove the lock file beside `checkpoint` when the checkpoint is gone. The caller may hold the
/// lock, because the removal runs before the lock is released, and a later `take` checks the inode
/// of the lock file. A file that cannot be removed is logged, and the prune removes it later.
pub(crate) fn remove_if_finished(checkpoint: &Path) {
    let lock = beside(checkpoint);
    if finished(checkpoint)
        && let Err(e) = std::fs::remove_file(&lock)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!("cannot remove the job lock {}: {e}", lock.display());
    }
}

/// Remove the job lock files in `dir` that no job has taken for `max_age_days`. A job holds its
/// lock for minutes, so a file this old has no holder. Fail-soft: an entry that cannot be read or
/// removed is logged and skipped.
pub(crate) fn prune(dir: &Path, max_age_days: u64) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
        Err(e) => {
            tracing::error!("cannot list {} to prune job locks: {e}", dir.display());
            return;
        }
    };
    let max_age = std::time::Duration::from_secs(max_age_days.saturating_mul(86_400));
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                tracing::error!("cannot read an entry of {}: {e}", dir.display());
                continue;
            }
        };
        let path = entry.path();
        if !is_job_lock_name(&entry.file_name()) {
            continue;
        }
        // A time in the future gives no age, so the file stays.
        let age = match entry.metadata().and_then(|meta| meta.modified()) {
            Ok(modified) => modified.elapsed().ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::error!(
                    "cannot read the age of the job lock {}: {e}",
                    path.display()
                );
                None
            }
        };
        if age.is_some_and(|age| age > max_age)
            && let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::error!("cannot remove the old job lock {}: {e}", path.display());
        }
    }
}

/// Whether `name` is a lock file of a job: `<job>-<key>.lock`.
fn is_job_lock_name(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .and_then(|n| n.strip_suffix(".lock"))
        .and_then(JobKind::split_stem)
        .is_some()
}

/// The text of the lock file. A link is refused, as in [`take`].
fn read_holder(lock: &Path) -> std::io::Result<String> {
    use std::io::Read as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    crate::paths::refuse_symlink(&mut options);
    let mut text = String::new();
    options.open(lock)?.read_to_string(&mut text)?;
    Ok(text)
}

/// The notice for a holder that started at the time in `held` (`<pid> <seconds>`) and has run for
/// longer than the deadline of `kind`. `None` for a holder that is inside the deadline, or a file
/// that holds no holder.
fn hung_notice(held: &str, now: u64, kind: JobKind) -> Option<String> {
    let (pid, since) = held.trim().split_once(' ')?;
    let (pid, since): (u32, u64) = (pid.parse().ok()?, since.parse().ok()?);
    let ran = now.checked_sub(since)?;
    (ran > kind.deadline_secs()).then(|| {
        format!(
            "llmenv: a {} job has run for {} min, so a second job did not start. Fix: stop \
             process {pid}, and a later session runs the job again.",
            kind.as_str(),
            ran / 60
        )
    })
}

#[cfg(test)]
mod run_locked_tests;

#[cfg(test)]
mod take_tests;

#[cfg(test)]
mod tests;
