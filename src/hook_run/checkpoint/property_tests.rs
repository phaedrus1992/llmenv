//! Properties of the checkpoint file and its path check.

use super::tests::cp;
use super::*;

proptest::proptest! {
    #[test]
    fn a_written_checkpoint_loads_as_it_was(
        input in "[ -~]{0,40}",
        attempts in 0_u32..10,
        started_at in proptest::num::u64::ANY,
        created_at in proptest::num::u64::ANY,
        cwd in proptest::option::of("/[a-z]{1,12}"),
        lock_key in proptest::option::of("[a-z]{1,12}"),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let mut job = cp(JobKind::IcmStore, 1);
        job.inputs = serde_json::json!({ "text": input });
        (job.attempts, job.started_at, job.created_at) = (attempts, started_at, created_at);
        (job.cwd, job.lock_key) = (cwd, lock_key);

        let path = write(dir.path(), &job).unwrap().unwrap();

        proptest::prop_assert_eq!(load(&path).unwrap(), job);
    }

    #[test]
    fn only_a_json_file_directly_in_the_folder_is_a_checkpoint_path(
        name in "[a-z]{1,8}(\\.json|\\.lock|)",
        folder in proptest::sample::select(vec!["checkpoints", "checkpoints/sub", "other"]),
        is_file in proptest::bool::ANY,
    ) {
        let state = tempfile::tempdir().unwrap();
        let path = state.path().join(folder).join(&name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if is_file {
            std::fs::write(&path, "{}").unwrap();
        } else {
            std::fs::create_dir(&path).unwrap();
        }

        let accepted = validated_path(state.path(), &path).is_ok();

        let good = folder == "checkpoints" && name.ends_with(".json") && is_file;
        proptest::prop_assert_eq!(accepted, good);
    }
}

#[test]
fn a_checkpoint_with_no_creation_time_loads_as_zero() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(dir.path(), &cp(JobKind::IcmStore, 1))
        .unwrap()
        .unwrap();
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("created_at");
    std::fs::write(&path, value.to_string()).unwrap();

    assert_eq!(load(&path).unwrap().created_at, 0);
}
