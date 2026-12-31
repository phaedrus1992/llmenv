#![expect(clippy::unwrap_used, reason = "test code")]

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

/// #4699: the lock name stays the same after the folder of the job is deleted.
#[test]
fn a_checkpoint_keeps_its_lock_name_when_its_folder_is_gone() {
    use crate::hook_run::checkpoint::Checkpoint;
    let dir = tempfile::tempdir().unwrap();
    let mut job = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
    let path = dir.path().join("consolidation-a.json");
    let before = of_checkpoint(&path, &job).unwrap();
    job.cwd = Some("/nonexistent/gone".into());
    assert_eq!(of_checkpoint(&path, &job).unwrap(), before);
}

#[test]
fn a_project_that_cannot_be_read_gives_no_lock_key() {
    use crate::hook_run::checkpoint::Checkpoint;
    let mut job = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
    job.cwd = Some("/".into());
    assert_eq!(key_of(&job), None);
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

/// #4657: a holder text that cannot be cleared stops the job, so no notice names an old process.
#[test]
fn a_holder_text_that_cannot_be_cleared_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let lock = dir.path().join("cbm-index-a.lock");
    std::fs::write(&lock, "1 1").unwrap();
    // A file that is open for reading only refuses the write and the clear.
    let file = std::fs::File::open(&lock).unwrap();
    assert!(record_holder(&file, &lock, "cbm-index").is_err());
}
