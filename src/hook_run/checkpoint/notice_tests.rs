//! Agent notices for a background job that does not restart.

use super::*;
use crate::hook_run::checkpoint::tests::cp;

fn notices() -> String {
    crate::agent_notice::current().unwrap_or_default()
}

#[test]
fn a_job_whose_checkpoint_cannot_be_saved_names_the_fix() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the checkpoint folder should be stops the save.
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"x").unwrap();
    let path = blocker.join("job.json");
    {
        let mut failed = RestartFailures::new();
        let started = restart(
            &path,
            &cp(JobKind::Consolidation, 0),
            1,
            &mut |_, _| Ok(()),
            &mut failed,
        );
        assert!(!started);
    }
    assert!(
        notices().contains("because the checkpoint cannot be saved"),
        "{}",
        notices()
    );
}

#[test]
fn a_job_whose_spawn_fails_names_the_job_and_the_fix() {
    let dir = tempfile::tempdir().unwrap();
    // The checkpoint exists, as it does for a job that a pass lists.
    let path = dir.path().join("job.json");
    let checkpoint = cp(JobKind::Consolidation, 0);
    save(&path, &checkpoint).unwrap();
    let spawn = &mut |_: &Checkpoint, _: &Path| Err(anyhow::anyhow!("no spawner"));
    {
        let mut failed = RestartFailures::new();
        let started = restart(&path, &checkpoint, 1, spawn, &mut failed);
        assert!(!started);
    }
    assert!(
        notices().contains("because the start failed"),
        "{}",
        notices()
    );
    // The error chain stays in the log, because the notice spools to another project (#3507).
    assert!(!notices().contains("no spawner"), "{}", notices());
    assert!(notices().contains("job.json"), "{}", notices());
}

// #4197: five jobs that cannot start give one notice with the count and the first cause. The
// path and the cause of each job stay in the log.
#[test]
fn several_jobs_that_cannot_start_give_one_notice() {
    let dir = tempfile::tempdir().unwrap();
    crate::agent_notice::forget_containing("job-4197-");
    {
        let mut failed = RestartFailures::new();
        for n in 0..5 {
            let path = dir.path().join(format!("job-4197-{n}.json"));
            let checkpoint = cp(JobKind::IcmStore, n);
            save(&path, &checkpoint).unwrap();
            let spawn = &mut |_: &Checkpoint, _: &Path| Err(anyhow::anyhow!("no spawner {n}"));
            assert!(!restart(&path, &checkpoint, 1, spawn, &mut failed));
        }
    }
    let notices = notices();
    let ours: Vec<&str> = notices
        .lines()
        .filter(|line| line.contains("job-4197-"))
        .collect();
    assert_eq!(ours.len(), 1, "{notices}");
    assert!(
        ours[0].contains("5 background jobs not resumed"),
        "{}",
        ours[0]
    );
    assert!(ours[0].contains("Fix:"), "{}", ours[0]);
}

#[test]
fn the_give_up_notice_counts_the_jobs_and_names_the_folder_and_the_fix() {
    let folder = Path::new("/state/checkpoints");
    let one = describe::gave_up_notice(&[JobKind::IcmStore], folder);
    assert!(
        one.contains("1 background job (icm-store) gave up after 3 attempts"),
        "{one}"
    );
    let kinds = [
        JobKind::IcmStore,
        JobKind::Consolidation,
        JobKind::IcmStore,
        JobKind::IcmStore,
    ];
    let many = describe::gave_up_notice(&kinds, folder);
    assert!(
        many.contains("4 background jobs (consolidation, icm-store) gave up"),
        "{many}"
    );
    assert!(many.contains("/state/checkpoints"), "{many}");
    assert!(many.contains("llmenv doctor"), "{many}");
    assert!(many.contains("llmenv doctor --replay-jobs"), "{many}");
}

// #4182: three jobs that used all their attempts give one notice, not one line for each.
#[test]
fn several_given_up_jobs_give_one_notice_and_keep_their_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut paths = Vec::new();
    for seed in [31, 32, 33] {
        let mut capped = cp(JobKind::IcmStore, seed);
        capped.started_at = 1;
        capped.attempts = MAX_ATTEMPTS;
        paths.push(write(dir.path(), &capped).unwrap().unwrap());
    }
    let resumed = resume_pending(dir.path(), 1 + 100_000, |_, _| Ok(()));
    assert_eq!(resumed, 0);
    let text = notices();
    assert!(
        text.contains("3 background jobs (icm-store) gave up after 3 attempts"),
        "{text}"
    );
    for path in &paths {
        assert!(
            path.exists(),
            "a given-up checkpoint must stay: {}",
            path.display()
        );
        assert!(
            !text.contains(&path.display().to_string()),
            "no line for each file: {text}"
        );
    }
}

// #4182: the loop goes on after the resume cap, so a job that gave up later in the list is
// counted, and the cap notice says how many jobs wait.
#[test]
fn a_given_up_job_after_the_resume_cap_is_still_counted() {
    let dir = tempfile::tempdir().unwrap();
    for seed in 100..121 {
        let mut stale = cp(JobKind::IcmStore, seed);
        stale.started_at = 1;
        stale.attempts = 1;
        write(dir.path(), &stale).unwrap();
    }
    for seed in [201, 202] {
        let mut capped = cp(JobKind::IcmStore, seed);
        capped.started_at = 1;
        capped.attempts = MAX_ATTEMPTS;
        write(dir.path(), &capped).unwrap();
    }
    let resumed = resume_pending(dir.path(), 1 + 100_000, |_, _| Ok(()));
    assert_eq!(resumed, MAX_RESUMED_PER_START);
    let text = notices();
    assert!(
        text.contains("2 background jobs (icm-store) gave up"),
        "{text}"
    );
    assert!(text.contains("so 1 wait for the next session"), "{text}");
}

/// #4233: a checkpoint that cannot be written gives a fixed notice, and none of the error.
#[test]
fn a_checkpoint_that_cannot_be_written_gives_a_notice_with_no_error_text() {
    let dir = tempfile::tempdir().unwrap();
    // A file where the checkpoint folder should be stops the write.
    std::fs::write(dir.path().join("checkpoints"), b"x").unwrap();

    let path = begin(
        Some(dir.path()),
        JobKind::IcmStore,
        &serde_json::json!({"a": 1}),
        None,
    );

    assert!(path.is_none());
    let text = notices();
    let ours: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("a job checkpoint is not written"))
        .collect();
    assert!(!ours.is_empty(), "{text}");
    assert!(ours[0].contains("Fix:"), "{}", ours[0]);
    assert!(!ours[0].contains("os error"), "no error text: {}", ours[0]);
    assert!(!ours[0].contains("Not a directory"), "{}", ours[0]);
}

#[test]
fn an_earlier_index_checkpoint_that_cannot_be_checked_is_not_taken_for_absent() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let inputs = serde_json::json!({ "root": "/r-stat-4558" });
    let earlier = begin(Some(dir.path()), JobKind::CbmIndex, &inputs, None).unwrap();
    let folder = earlier.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000)).unwrap();
    // A user that ignores permissions (root) can read the folder, so the case cannot arise.
    let readable = std::fs::read_dir(&folder).is_ok();

    // The folder lets nobody in, so the file can be neither read nor found.
    let _ = begin(Some(dir.path()), JobKind::CbmIndex, &inputs, None);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(
        !readable,
        "this test needs a user that the folder permissions apply to, so it cannot run as root"
    );
    let notices = notices();
    let path = earlier.display().to_string();
    assert!(
        notices.contains("earlier code index checkpoint") && notices.contains(&path),
        "{notices}"
    );
}
