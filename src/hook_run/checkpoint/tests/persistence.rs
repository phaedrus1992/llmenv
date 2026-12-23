//! What a checkpoint file keeps: the fields that a save writes and a load reads, and the job lock
//! file that a completed job leaves behind.

use super::*;

fn any_kind() -> impl Strategy<Value = JobKind> {
    prop_oneof![
        Just(JobKind::Consolidation),
        Just(JobKind::IcmStore),
        Just(JobKind::SessionLogRecord),
        Just(JobKind::CbmIndex),
    ]
}

proptest! {
    /// A checkpoint that `write` saves loads back with every field equal: the kind, the key, the
    /// phase, the inputs, both times, the attempts, the session id and the working directory.
    #[test]
    fn a_saved_checkpoint_loads_back_equal(
        kind in any_kind(),
        phase in "[a-z]{1,12}",
        text in "[ -~]{0,40}",
        number in any::<u32>(),
        times in (any::<u64>(), any::<u64>()),
        attempts in any::<u32>(),
        session in proptest::option::of("[a-z0-9-]{1,20}"),
        cwd in proptest::option::of("[ -~]{1,40}"),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let inputs = serde_json::json!({ "text": text, "number": number });
        let mut saved = Checkpoint::new(kind, inputs, session.as_deref());
        saved.phase = phase;
        (saved.started_at, saved.created_at) = times;
        saved.attempts = attempts;
        saved.cwd = cwd;

        let path = write(dir.path(), &saved).unwrap().unwrap();

        prop_assert_eq!(load(&path).unwrap(), saved);
    }
}

#[test]
fn a_file_from_a_build_without_the_creation_time_or_the_folder_loads_with_zero_and_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("icm-store-old.json");
    let old = r#"{"kind":"icm-store","key":"old","phase":"started","inputs":{},
        "started_at":7,"attempts":1,"session_id":null}"#;
    std::fs::write(&path, old).unwrap();

    let loaded = load(&path).unwrap();

    assert_eq!((loaded.created_at, loaded.cwd), (0, None));
}

#[test]
fn inputs_at_the_cap_are_saved_and_load_back_and_inputs_above_it_get_no_file() {
    let dir = tempfile::tempdir().unwrap();
    // The inputs text is `{"t":"..."}`, which adds 8 bytes to the string.
    let at_cap = serde_json::json!({ "t": "a".repeat(MAX_INPUT_BYTES - 8) });
    let over = serde_json::json!({ "t": "a".repeat(MAX_INPUT_BYTES - 7) });
    assert_eq!(at_cap.to_string().len(), MAX_INPUT_BYTES);

    let saved = Checkpoint::new(JobKind::IcmStore, at_cap, None);
    let path = write(dir.path(), &saved).unwrap().unwrap();

    assert_eq!(load(&path).unwrap(), saved);
    assert!(
        write(dir.path(), &Checkpoint::new(JobKind::IcmStore, over, None))
            .unwrap()
            .is_none()
    );
}

#[test]
fn completing_a_job_removes_the_lock_file_of_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let job = dir.path().join("session-log-record-abc.json");
    std::fs::write(&job, "{}").unwrap();
    let lock = crate::hook_run::job_lock::beside(&job);
    std::fs::write(&lock, "").unwrap();

    complete(&job).unwrap();

    assert!(!job.exists() && !lock.exists());
}
