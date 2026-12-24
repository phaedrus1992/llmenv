//! The drain leaves a job file of another kind in the queue folder.

use super::tests::{drain_all_ok, queue_many};

#[test]
fn a_checkpoint_of_another_job_kind_stays_in_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let folder = crate::hook_run::checkpoint::dir_path(dir.path());
    // A newer llmenv wrote a job kind that this version does not know.
    let foreign = folder.join("future-kind-1.json");
    std::fs::write(&foreign, r#"{"kind":"future-kind","attempts":0}"#).unwrap();

    let out = drain_all_ok(dir.path());

    assert!(foreign.exists(), "the file of another version stays");
    assert!(out.contains("Queue empty. Records written: 1."), "{out}");
    assert!(!out.contains("lost"), "{out}");
}

#[test]
fn a_damaged_file_of_another_job_kind_stays_and_is_not_a_lost_record() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let folder = crate::hook_run::checkpoint::dir_path(dir.path());
    // The kind of the file is in its name, so a file that cannot be parsed keeps its kind.
    let truncated = folder.join("consolidation-1.json");
    std::fs::write(&truncated, r#"{"kind":"consolid"#).unwrap();
    let not_utf8 = folder.join("cbm-index-1.json");
    std::fs::write(&not_utf8, [0xff, 0xfe, 0x00]).unwrap();

    let out = drain_all_ok(dir.path());

    assert!(
        truncated.exists() && not_utf8.exists(),
        "files of other kinds stay"
    );
    assert!(out.contains("Queue empty. Records written: 1."), "{out}");
    assert!(!out.contains("lost"), "{out}");
}
