#![expect(clippy::unwrap_used, reason = "test code")]

use super::*;

const KIND: JobKind = JobKind::CbmIndex;

fn lock_of(dir: &Path, name: &str) -> PathBuf {
    beside(&dir.join(name))
}

#[test]
fn take_opens_again_when_the_file_is_removed_before_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let lock = lock_of(dir.path(), "cbm-index-r.json");
    let mut opens = 0;

    let held = take_after_open(&lock, KIND, || {
        opens += 1;
        if opens == 1 {
            std::fs::remove_file(&lock).unwrap();
        }
    })
    .unwrap();

    assert!(held.is_some(), "the second open holds the file that counts");
    assert_eq!(opens, 2);
}

#[test]
fn take_gives_up_on_a_file_that_is_removed_each_time() {
    let dir = tempfile::tempdir().unwrap();
    let lock = lock_of(dir.path(), "cbm-index-s.json");
    let mut opens = 0;

    let held = take_after_open(&lock, KIND, || {
        opens += 1;
        std::fs::remove_file(&lock).unwrap();
    })
    .unwrap();

    assert!(held.is_none());
    assert_eq!(opens, TAKE_TRIES);
}

#[test]
fn a_released_lock_names_no_holder() {
    let dir = tempfile::tempdir().unwrap();
    let lock = lock_of(dir.path(), "cbm-index-t.json");

    drop(take(&lock, KIND).unwrap().unwrap());

    assert_eq!(std::fs::read_to_string(&lock).unwrap(), "");
}

#[test]
fn complete_keeps_the_lock_of_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("consolidation-abc.json");
    std::fs::write(&job, "{}").unwrap();
    let project = of_project(&job, JobKind::Consolidation, dir.path()).unwrap();
    std::fs::write(&project, "").unwrap();
    std::fs::write(beside(&job), "").unwrap();

    crate::hook_run::checkpoint::complete(&job).unwrap();

    assert!(!beside(&job).exists());
    assert!(project.exists(), "the lock of a project is shared");
}

proptest::proptest! {
    #[test]
    fn the_prune_accepts_the_lock_names_that_the_jobs_make(
        key in "[0-9a-f]{16}",
        project in "[a-z]{1,12}",
    ) {
        let folder = Path::new("/state/checkpoints");
        for kind in [
            JobKind::Consolidation,
            JobKind::IcmStore,
            JobKind::SessionLogRecord,
            JobKind::CbmIndex,
        ] {
            let job = folder.join(format!("{}-{key}.json", kind.as_str()));
            for lock in [beside(&job), of_key(&job, kind, &project).unwrap()] {
                proptest::prop_assert!(is_job_lock_name(lock.file_name().unwrap()));
            }
            let other = format!("new-{}-{key}.lock", kind.as_str());
            proptest::prop_assert!(!is_job_lock_name(other.as_ref()));
        }
    }
}
