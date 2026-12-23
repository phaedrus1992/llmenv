//! The lock of one detached job (#3914, #4040, #3913).
//!
//! A detached job can run twice on one checkpoint: a slow job that is past its deadline runs
//! beside its respawn, and two sessions of one project start two jobs. The job holds the system
//! lock on a file while it runs, so a second job stops at once. The holder writes its process id
//! and its start time into the file, so a second job can tell the agent about a holder that hangs.
//! The index job and the store jobs lock a file beside the checkpoint. The consolidation job locks
//! a file of its project, because each run has its own checkpoint.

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
    use sha2::{Digest, Sha256};
    let folder = checkpoint_path.parent().ok_or_else(|| {
        anyhow::anyhow!(
            "the checkpoint {} has no folder, so the {} lock has no place. Fix: pass the path of \
             a checkpoint file.",
            checkpoint_path.display(),
            kind.as_str()
        )
    })?;
    // The project name is the same from a subfolder and from a linked worktree. A name that cannot
    // be read falls back to the folder, and the job itself reports the cause.
    let key =
        crate::memory::project::session_project(cwd).unwrap_or_else(|_| cwd.display().to_string());
    let digest = Sha256::digest(key.as_bytes());
    let short = hex::encode(digest);
    Ok(folder.join(format!("{}-{}.lock", kind.as_str(), &short[..16])))
}

/// The lock that a job of the checkpoint at `path` takes while it runs, so a resume takes the same
/// one. A consolidation job locks its project, taken from the folder that the checkpoint
/// recorded. Every other job locks a file beside its checkpoint.
///
/// # Errors
/// The checkpoint folder is unknown.
pub(crate) fn of_checkpoint(
    path: &Path,
    checkpoint: &crate::hook_run::checkpoint::Checkpoint,
) -> anyhow::Result<PathBuf> {
    match (checkpoint.kind, checkpoint.cwd.as_deref()) {
        (JobKind::Consolidation, Some(cwd)) => {
            of_project(path, JobKind::Consolidation, Path::new(cwd))
        }
        _ => Ok(beside(path)),
    }
}

/// The lock at `lock` for a job of `kind`, or `None` when another job holds it, or when a finished
/// job removed or replaced the lock file after this call opened it. The lock is the system lock
/// on the open file, which the system releases when the job exits, even after a crash. The file
/// keeps the text of the last holder until the next holder writes its own.
///
/// # Errors
/// The lock file cannot be opened, the system refuses the lock for a reason other than a holder,
/// or the lock file cannot be compared with the open file.
pub(crate) fn take(lock: &Path, kind: JobKind) -> anyhow::Result<Option<File>> {
    let job = kind.as_str();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    crate::paths::refuse_symlink(&mut options);
    let file = options.open(lock).map_err(|e| {
        anyhow::anyhow!(
            "the {job} lock {} cannot be opened: {e}. Fix: check that the state folder is writable.",
            lock.display()
        )
    })?;
    match file.try_lock() {
        Ok(()) => {
            if !is_the_file_at(&file, lock)? {
                return Ok(None);
            }
            record_holder(&file, lock, job);
            Ok(Some(file))
        }
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(anyhow::anyhow!(
            "the {job} lock {} cannot be taken: {e}. Fix: check that the state folder is writable.",
            lock.display()
        )),
    }
}

/// Whether `lock` still names the open `file`. A finished job removes its lock file, and a job that
/// opened the old file before then would hold a lock that no later job can see.
///
/// # Errors
/// The lock file cannot be checked for a reason other than its absence. The job is not held by
/// another job then, so the caller must not report it as held.
fn is_the_file_at(file: &File, lock: &Path) -> anyhow::Result<bool> {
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
fn record_holder(mut file: &File, lock: &Path, job: &str) {
    use std::io::Write as _;
    let written = file
        .set_len(0)
        .and_then(|()| writeln!(file, "{} {}", std::process::id(), now_secs()));
    if let Err(e) = written {
        tracing::warn!(
            "cannot record the holder in the {job} lock {}: {e}",
            lock.display()
        );
        // A stale process id from an earlier holder must not stay in the file, because the
        // hung-holder notice tells the agent to stop that process.
        if let Err(e) = file.set_len(0) {
            tracing::warn!("cannot clear the {job} lock {}: {e}", lock.display());
        }
    }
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
pub(crate) fn take_unfinished(checkpoint: &Path, kind: JobKind) -> anyhow::Result<Option<File>> {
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
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let max_age = std::time::Duration::from_secs(max_age_days.saturating_mul(86_400));
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_job_lock_name(&entry.file_name()) {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok());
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
    let Some(name) = name.to_str().and_then(|n| n.strip_suffix(".lock")) else {
        return false;
    };
    [
        JobKind::Consolidation,
        JobKind::IcmStore,
        JobKind::SessionLogRecord,
        JobKind::CbmIndex,
    ]
    .iter()
    .any(|kind| {
        name.strip_prefix(kind.as_str())
            .is_some_and(|rest| rest.starts_with('-'))
    })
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
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    const KIND: JobKind = JobKind::CbmIndex;

    fn lock_of(dir: &Path, name: &str) -> PathBuf {
        beside(&dir.join(name))
    }

    #[test]
    fn a_stat_error_on_the_lock_file_is_an_error_and_not_a_held_lock() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "cbm-index-abc.json");
        let file = File::create(&lock).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o000)).unwrap();
        let cannot_stat = std::fs::metadata(&lock).is_err();

        let outcome = is_the_file_at(&file, &lock);

        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(cannot_stat, "this test cannot run as root");
        let text = format!("{:#}", outcome.unwrap_err());
        assert!(text.contains("cannot be compared"), "{text}");
        assert!(text.contains("Fix:"), "{text}");
    }

    #[test]
    fn a_lock_file_that_a_finished_job_removed_is_not_logged_as_a_fault() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "cbm-index-abc.json");
        let file = File::create(&lock).unwrap();
        std::fs::remove_file(&lock).unwrap();

        assert!(!is_the_file_at(&file, &lock).unwrap());
    }

    #[test]
    fn a_lock_file_removed_while_held_gives_the_next_job_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let job = dir.path().join("cbm-index-abc.json");
        let held = take_unfinished(&job, KIND).unwrap();
        assert!(held.is_none(), "a job file that is gone gives no lock");
        let lock = beside(&job);
        let first = take(&lock, KIND).unwrap().unwrap();

        remove_if_finished(&job);

        // The checkpoint is gone, so the lock file is gone too, and the next job gets a new file.
        assert!(!lock.exists());
        let second = take(&lock, KIND).unwrap();
        assert!(second.is_some(), "the new file is free");
        drop(first);
    }

    #[test]
    fn a_second_job_cannot_take_the_lock_until_the_first_ends() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "cbm-index-abc.json");
        let first = take(&lock, KIND).unwrap();
        assert!(first.is_some());
        assert!(
            take(&lock, KIND).unwrap().is_none(),
            "held by the first job"
        );
        drop(first);
        assert!(
            take(&lock, KIND).unwrap().is_some(),
            "free after the first job"
        );
    }

    #[test]
    fn the_holder_writes_its_process_id_and_start_time() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "cbm-index-abc.json");
        let _held = take(&lock, KIND).unwrap().unwrap();
        let text = std::fs::read_to_string(&lock).unwrap();
        let (pid, since) = text.trim().split_once(' ').unwrap();
        assert_eq!(pid, std::process::id().to_string());
        assert!(since.parse::<u64>().unwrap() <= now_secs());
    }

    #[test]
    fn only_a_holder_past_the_deadline_is_called_hung() {
        let deadline = KIND.deadline_secs();
        assert_eq!(hung_notice("42 1000", 1_000 + deadline - 1, KIND), None);
        assert_eq!(
            hung_notice("42 1000", 1_000 + deadline, KIND),
            None,
            "exactly at the deadline"
        );
        let text = hung_notice("42 1000", 1_000 + deadline + 61, KIND).unwrap();
        assert!(
            text.contains("process 42") && text.contains("cbm-index job"),
            "{text}"
        );
        assert!(text.contains("Fix:"), "{text}");
    }

    #[test]
    fn a_file_with_no_holder_or_a_future_start_gives_no_notice() {
        for held in ["", "garbage", "x 1", "1 y", "42 9999999"] {
            assert_eq!(hung_notice(held, 100, KIND), None, "{held:?}");
        }
    }

    proptest::proptest! {
        #[test]
        fn hung_notice_never_panics_on_any_text(held in ".*", now: u64) {
            let _ = hung_notice(&held, now, KIND);
        }

        #[test]
        fn a_holder_is_hung_exactly_when_it_ran_past_the_deadline(
            pid: u32, since: u64, now: u64,
        ) {
            let notice = hung_notice(&format!("{pid} {since}"), now, KIND);
            let hung = now >= since && now - since > KIND.deadline_secs();
            proptest::prop_assert_eq!(notice.is_some(), hung);
            if let Some(text) = notice {
                proptest::prop_assert!(text.contains(&format!("process {pid}")), "{}", text);
            }
        }
    }

    #[test]
    fn a_second_job_names_a_holder_that_ran_past_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "cbm-index-hung.json");
        std::fs::write(&lock, "4242 1000").unwrap();
        note_busy(&lock, KIND);
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains("stop process 4242"), "{notices}");
    }

    #[test]
    fn the_holder_text_is_read_from_the_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("a.lock");
        std::fs::write(&lock, "7 8").unwrap();
        assert_eq!(read_holder(&lock).unwrap(), "7 8");
        assert!(read_holder(&dir.path().join("missing.lock")).is_err());
    }

    #[test]
    fn two_checkpoints_do_not_share_a_lock() {
        let dir = tempfile::tempdir().unwrap();
        let a = take(&lock_of(dir.path(), "cbm-index-a.json"), KIND).unwrap();
        let b = take(&lock_of(dir.path(), "cbm-index-b.json"), KIND).unwrap();
        assert!(a.is_some() && b.is_some());
    }

    #[test]
    fn a_lock_path_that_is_a_folder_fails_with_the_job_and_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "cbm-index-abc.json");
        std::fs::create_dir(&lock).unwrap();
        let err = take(&lock, KIND).unwrap_err().to_string();
        assert!(err.contains("cbm-index lock"), "{err}");
        assert!(err.contains(&lock.display().to_string()), "{err}");
    }

    /// #4040: a respawn that starts while the first job runs stops, and the first job settles the
    /// checkpoint.
    #[test]
    fn a_job_stops_while_another_holds_the_lock_and_runs_after_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let checkpoint = dir.path().join("icm-store-1.json");
        std::fs::write(&checkpoint, "{}").unwrap();
        let lock = beside(&checkpoint);
        let first = take(&lock, JobKind::IcmStore).unwrap().unwrap();
        let ran = std::cell::Cell::new(false);
        let blocked = run_locked(&lock, JobKind::IcmStore, Some(&checkpoint), || {
            ran.set(true)
        });
        assert!(blocked.unwrap().is_none());
        assert!(!ran.get(), "the job must not run beside the holder");
        assert!(
            checkpoint.exists(),
            "a stopped job leaves the checkpoint alone"
        );
        drop(first);
        let after = run_locked(&lock, JobKind::IcmStore, Some(&checkpoint), || {
            ran.set(true)
        });
        assert!(after.unwrap().is_some());
        assert!(ran.get());
    }

    /// A job that gets the lock after the first job finished the checkpoint does not run again.
    #[test]
    fn a_job_stops_when_its_checkpoint_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let checkpoint = dir.path().join("icm-store-2.json");
        let ran = std::cell::Cell::new(false);
        let result = run_locked(
            &beside(&checkpoint),
            JobKind::IcmStore,
            Some(&checkpoint),
            || {
                ran.set(true);
            },
        );
        assert!(result.unwrap().is_none());
        assert!(!ran.get());
    }

    /// A job with no checkpoint runs, because the lock alone decides.
    #[test]
    fn a_job_with_no_checkpoint_runs_under_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let lock = lock_of(dir.path(), "icm-store-3.json");
        let result = run_locked(&lock, JobKind::IcmStore, None, || 7);
        assert_eq!(result.unwrap(), Some(7));
    }

    /// #3913: two runs of one project have two checkpoints and one lock.
    #[test]
    fn two_checkpoints_of_one_project_share_the_consolidation_lock() {
        let dir = tempfile::tempdir().unwrap();
        let a = of_project(
            &dir.path().join("consolidation-a.json"),
            JobKind::Consolidation,
            dir.path(),
        );
        let b = of_project(
            &dir.path().join("consolidation-b.json"),
            JobKind::Consolidation,
            dir.path(),
        );
        assert_eq!(a.unwrap(), b.unwrap());
    }

    #[test]
    fn the_project_lock_sits_in_the_checkpoint_folder_and_names_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let lock = of_project(
            &dir.path().join("c.json"),
            JobKind::Consolidation,
            dir.path(),
        )
        .unwrap();
        assert_eq!(lock.parent().unwrap(), dir.path());
        let name = lock.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("consolidation-") && name.ends_with(".lock"),
            "{name}"
        );
    }

    #[test]
    fn a_checkpoint_with_no_folder_has_no_project_lock() {
        let err = of_project(Path::new(""), JobKind::Consolidation, Path::new("/"))
            .unwrap_err()
            .to_string();
        assert!(err.contains("Fix:"), "{err}");
    }

    /// A resume counts an attempt before it starts the job, and a job that stops on a held lock
    /// gives it back, so a busy lock never makes a job give up.
    #[test]
    fn a_stopped_job_gives_back_its_resume_attempt() {
        use crate::hook_run::checkpoint::{self, Checkpoint};
        let dir = tempfile::tempdir().unwrap();
        let mut cp = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
        cp.attempts = 2;
        let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
        let _holder = take(&beside(&file), JobKind::IcmStore).unwrap().unwrap();

        run_locked(&beside(&file), JobKind::IcmStore, Some(&file), || ()).unwrap();

        assert_eq!(checkpoint::load(&file).unwrap().attempts, 1);
    }

    #[test]
    fn a_first_run_that_stops_does_not_go_below_zero_attempts() {
        use crate::hook_run::checkpoint::{self, Checkpoint};
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint::new(JobKind::IcmStore, serde_json::json!({}), None);
        let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
        let _holder = take(&beside(&file), JobKind::IcmStore).unwrap().unwrap();
        run_locked(&beside(&file), JobKind::IcmStore, Some(&file), || ()).unwrap();
        assert_eq!(checkpoint::load(&file).unwrap().attempts, 0);
    }

    /// A job that finishes its checkpoint removes its own lock file with it.
    #[test]
    fn a_job_that_finishes_its_checkpoint_removes_its_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let checkpoint = dir.path().join("icm-store-4.json");
        std::fs::write(&checkpoint, "{}").unwrap();
        let lock = beside(&checkpoint);
        run_locked(&lock, JobKind::IcmStore, Some(&checkpoint), || {
            crate::hook_run::checkpoint::complete(&checkpoint).unwrap();
        })
        .unwrap();
        assert!(!lock.exists());
    }

    /// A job that fails keeps its checkpoint, so it keeps its lock file too.
    #[test]
    fn a_job_that_keeps_its_checkpoint_keeps_its_lock_file() {
        let dir = tempfile::tempdir().unwrap();
        let checkpoint = dir.path().join("icm-store-5.json");
        std::fs::write(&checkpoint, "{}").unwrap();
        let lock = beside(&checkpoint);
        run_locked(&lock, JobKind::IcmStore, Some(&checkpoint), || ()).unwrap();
        assert!(lock.exists());
    }

    /// A lock file that was replaced while a job opened it is not a lock.
    #[test]
    fn a_lock_file_that_was_replaced_after_the_open_is_not_taken() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("icm-store-6.lock");
        let file = std::fs::File::create(&lock).unwrap();
        assert!(is_the_file_at(&file, &lock).unwrap());
        std::fs::remove_file(&lock).unwrap();
        std::fs::File::create(&lock).unwrap();
        assert!(!is_the_file_at(&file, &lock).unwrap());
        std::fs::remove_file(&lock).unwrap();
        assert!(
            !is_the_file_at(&file, &lock).unwrap(),
            "a removed file is not the lock"
        );
    }

    #[test]
    fn prune_removes_only_old_job_locks() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("consolidation-aaaa.lock");
        let fresh = dir.path().join("icm-store-bbbb.lock");
        let other = dir.path().join("resume.lock");
        let checkpoint = dir.path().join("icm-store-cccc.json");
        for path in [&old, &fresh, &other, &checkpoint] {
            std::fs::write(path, "").unwrap();
        }
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(10 * 86_400);
        for path in [&old, &other] {
            std::fs::File::open(path)
                .unwrap()
                .set_modified(long_ago)
                .unwrap();
        }
        prune(dir.path(), 7);
        assert!(!old.exists(), "an old job lock goes");
        assert!(fresh.exists(), "a new job lock stays");
        assert!(other.exists(), "a lock of another kind stays");
        assert!(checkpoint.exists(), "a checkpoint is not a lock");
    }

    /// A caller that runs the job itself gets the lock, or `None` when another job holds it or
    /// the checkpoint is gone (#4231).
    #[test]
    fn take_unfinished_stops_on_a_held_lock_and_on_a_gone_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let checkpoint = dir.path().join("session-log-record-1.json");
        std::fs::write(&checkpoint, "{}").unwrap();
        let kind = JobKind::SessionLogRecord;
        let first = take_unfinished(&checkpoint, kind).unwrap();
        assert!(first.is_some());
        assert!(
            take_unfinished(&checkpoint, kind).unwrap().is_none(),
            "held"
        );
        drop(first);
        std::fs::remove_file(&checkpoint).unwrap();
        assert!(
            take_unfinished(&checkpoint, kind).unwrap().is_none(),
            "gone"
        );
        assert!(
            !beside(&checkpoint).exists(),
            "no lock file stays for a gone checkpoint"
        );
        remove_if_finished(&checkpoint);
    }

    #[test]
    fn remove_if_finished_keeps_the_lock_file_of_a_live_checkpoint() {
        let dir = tempfile::tempdir().unwrap();
        let checkpoint = dir.path().join("session-log-record-2.json");
        std::fs::write(&checkpoint, "{}").unwrap();
        std::fs::write(beside(&checkpoint), "").unwrap();
        remove_if_finished(&checkpoint);
        assert!(beside(&checkpoint).exists());
    }
}
