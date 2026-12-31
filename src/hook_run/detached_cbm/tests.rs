#![allow(clippy::unwrap_used)]

use super::*;
use crate::hook_run::checkpoint::{Checkpoint, JobKind};

fn written(dir: &Path) -> std::path::PathBuf {
    let inputs = serde_json::to_value(IndexInputs {
        project_root: "/repo".into(),
        index_path: None,
        mem_budget_mb: None,
        result_path: None,
    })
    .unwrap();
    checkpoint::write(dir, &Checkpoint::new(JobKind::CbmIndex, inputs, None))
        .unwrap()
        .unwrap()
}

fn shell(script: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new("sh");
    cmd.args(["-c", script]);
    cmd
}

// A job whose checkpoint a finished job removed stops without running the indexer (#3914).
#[test]
fn a_job_stops_when_its_checkpoint_was_settled_while_it_waited() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(dir.path());
    std::fs::remove_file(&path).unwrap();
    let ran = dir.path().join("indexer-ran");
    let script = format!("touch {}", ran.display());
    run_cbm_index_with(&path, |_, _, _| shell(&script)).unwrap();
    assert!(!ran.exists(), "the indexer must not start");
    assert!(
        !job_lock::beside(&path).exists(),
        "a job that stops on a gone checkpoint leaves no lock file"
    );
}

// #3914: a job that finds the lock of its project taken does not start the indexer, and it
// leaves the checkpoint for the running job.
#[test]
fn a_job_stops_when_another_job_of_the_project_holds_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = written(dir.path());
    let ran = dir.path().join("indexer-ran");
    let held = job_lock::take(&job_lock::beside(&path), checkpoint::JobKind::CbmIndex).unwrap();
    assert!(held.is_some());
    let script = format!("touch {}", ran.display());
    run_cbm_index_with(&path, |_, _, _| shell(&script)).unwrap();
    assert!(!ran.exists(), "the indexer must not start");
    assert!(path.exists(), "the checkpoint stays for the running job");
    drop(held);
    run_cbm_index_with(&path, |_, _, _| shell(&script)).unwrap();
    assert!(ran.exists(), "the indexer starts once the lock is free");
    assert!(!path.exists(), "a finished job settles its checkpoint");
}

proptest::proptest! {
    #[test]
    fn index_inputs_survive_serialization(
        root in ".{0,40}", index in proptest::option::of(".{0,40}"),
        budget in proptest::option::of(proptest::prelude::any::<u32>()),
        result in proptest::option::of(".{0,40}"),
    ) {
        let inputs = IndexInputs {
            project_root: root,
            index_path: index,
            mem_budget_mb: budget,
            result_path: result,
        };
        let back: IndexInputs =
            serde_json::from_value(serde_json::to_value(&inputs).unwrap()).unwrap();
        proptest::prop_assert_eq!(back, inputs);
    }
}

#[test]
fn the_real_entry_point_reports_an_indexer_that_fails() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = serde_json::to_value(IndexInputs {
        project_root: "/definitely/not/a/project/root".into(),
        index_path: None,
        mem_budget_mb: None,
        result_path: None,
    })
    .unwrap();
    let file = checkpoint::write(
        dir.path(),
        &Checkpoint::new(JobKind::CbmIndex, inputs, None),
    )
    .unwrap()
    .unwrap();
    // Either codebase-memory-mcp is missing, or it rejects the path: both are errors.
    assert!(run_cbm_index(&file).is_err());
    assert!(file.exists());
}

/// #4233: a checkpoint that cannot be read names the checkpoint, and an indexer that fails
/// names the indexer. Neither notice holds a part of the error.
#[test]
fn the_failure_notice_names_the_part_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let broken = dir.path().join("broken.json");
    std::fs::write(&broken, "not json at all").unwrap();
    let from_checkpoint = run_cbm_index_with(&broken, |_, _, _| shell("exit 0")).unwrap_err();
    assert_eq!(failure_notice(&from_checkpoint), STATE_NOTICE);

    let file = written(dir.path());
    let from_indexer = run_cbm_index_with(&file, |_, _, _| shell("exit 3")).unwrap_err();
    assert_eq!(failure_notice(&from_indexer), INDEX_FAILED_NOTICE);

    record_failure(&from_indexer);
    let text = crate::agent_notice::current().unwrap_or_default();
    assert!(text.contains(INDEX_FAILED_NOTICE), "{text}");
    assert!(!text.contains("exited with"), "no error text: {text}");
}

#[test]
fn exit_zero_completes_the_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let file = written(dir.path());
    run_cbm_index_with(&file, |_, _, _| shell("exit 0")).unwrap();
    assert!(!file.exists());
}

#[test]
fn a_non_zero_exit_leaves_the_checkpoint_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let file = written(dir.path());
    let err = run_cbm_index_with(&file, |_, _, _| shell("exit 3")).unwrap_err();
    assert!(err.to_string().contains("exited"), "{err}");
    assert!(file.exists());
}

#[test]
fn the_indexer_gets_the_project_root_and_index_path_from_the_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = serde_json::to_value(IndexInputs {
        project_root: "/repo".into(),
        index_path: Some("/idx".into()),
        mem_budget_mb: Some(4096),
        result_path: None,
    })
    .unwrap();
    let file = checkpoint::write(
        dir.path(),
        &Checkpoint::new(JobKind::CbmIndex, inputs, None),
    )
    .unwrap()
    .unwrap();
    let mut seen = None;
    run_cbm_index_with(&file, |root, idx, budget| {
        seen = Some((root.to_path_buf(), idx.map(str::to_string), budget));
        shell("exit 0")
    })
    .unwrap();
    assert_eq!(
        seen,
        Some(("/repo".into(), Some("/idx".to_string()), Some(4096)))
    );
}

#[test]
fn the_indexer_stdout_goes_to_the_result_file() {
    let dir = tempfile::tempdir().unwrap();
    let result = dir.path().join("result.json");
    let inputs = serde_json::to_value(IndexInputs {
        project_root: "/repo".into(),
        index_path: None,
        mem_budget_mb: None,
        result_path: Some(result.display().to_string()),
    })
    .unwrap();
    let file = checkpoint::write(
        dir.path(),
        &Checkpoint::new(JobKind::CbmIndex, inputs, None),
    )
    .unwrap()
    .unwrap();
    run_cbm_index_with(&file, |_, _, _| shell("echo '{\"status\":\"ok\"}'")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&result).unwrap().trim(),
        r#"{"status":"ok"}"#
    );
}

fn with_result(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let result = dir.join("result.json");
    let inputs = serde_json::to_value(IndexInputs {
        project_root: "/repo".into(),
        index_path: None,
        mem_budget_mb: None,
        result_path: Some(result.display().to_string()),
    })
    .unwrap();
    let file = checkpoint::write(dir, &Checkpoint::new(JobKind::CbmIndex, inputs, None))
        .unwrap()
        .unwrap();
    (file, result)
}

#[test]
fn a_failed_run_still_publishes_its_result() {
    let dir = tempfile::tempdir().unwrap();
    let (file, result) = with_result(dir.path());
    std::fs::write(&result, "the old result").unwrap();
    let script = "echo '{\"status\":\"error\"}'; exit 3";
    assert!(run_cbm_index_with(&file, |_, _, _| shell(script)).is_err());
    assert_eq!(
        std::fs::read_to_string(&result).unwrap().trim(),
        r#"{"status":"error"}"#
    );
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".pending"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn an_indexer_that_cannot_start_keeps_the_last_result() {
    let dir = tempfile::tempdir().unwrap();
    let (file, result) = with_result(dir.path());
    std::fs::write(&result, "the old result").unwrap();
    let missing = || std::process::Command::new("llmenv-no-such-indexer");
    assert!(run_cbm_index_with(&file, |_, _, _| missing()).is_err());
    assert_eq!(std::fs::read_to_string(&result).unwrap(), "the old result");
    assert!(!pending_result_path(&result).exists());
}

#[test]
fn a_stale_pending_result_that_cannot_be_removed_is_recorded_in_this_process() {
    let dir = tempfile::tempdir().unwrap();
    // A folder at the pending path cannot be removed as a file.
    let pending = dir.path().join("index.json.123.pending");
    std::fs::create_dir(&pending).unwrap();
    let result = dir.path().join("index.json");

    publish_result(&pending, &result, false);

    let text = crate::agent_notice::current().unwrap_or_default();
    assert!(text.contains("stale pending index result"), "{text}");
    assert!(text.contains("index.json.123.pending"), "{text}");
    assert!(text.contains("Fix:"), "{text}");
}

#[test]
fn a_pending_result_that_is_already_gone_is_not_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let pending = dir.path().join("index.json.456.pending");

    publish_result(&pending, &dir.path().join("index.json"), false);

    let text = crate::agent_notice::current().unwrap_or_default();
    assert!(!text.contains("index.json.456.pending"), "{text}");
}

#[test]
fn the_last_result_stays_until_the_indexer_exits() {
    let dir = tempfile::tempdir().unwrap();
    let (file, result) = with_result(dir.path());
    std::fs::write(&result, "the old result").unwrap();
    let seen = std::cell::RefCell::new(String::new());
    let watch = format!("cat '{}' > /dev/null; echo '{{}}'", result.display());
    run_cbm_index_with(&file, |_, _, _| {
        // While the indexer is being built the old result is still in place.
        *seen.borrow_mut() = std::fs::read_to_string(&result).unwrap();
        shell(&watch)
    })
    .unwrap();
    assert_eq!(*seen.borrow(), "the old result");
    assert_eq!(std::fs::read_to_string(&result).unwrap().trim(), "{}");
}

#[test]
fn a_result_file_is_owner_only_and_replaces_a_symlink_instead_of_following_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("victim");
    std::fs::write(&target, "keep me").unwrap();
    let link = dir.path().join("result.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let file = crate::hook_run::create_result_file(&link).unwrap();
    drop(file);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep me");
    let meta = std::fs::symlink_metadata(&link).unwrap();
    assert!(meta.is_file());
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
}

#[test]
fn a_checkpoint_from_before_the_result_file_still_loads() {
    let value = serde_json::json!({ "project_root": "/repo", "index_path": null });
    let inputs: IndexInputs = serde_json::from_value(value).unwrap();
    assert_eq!((inputs.mem_budget_mb, inputs.result_path), (None, None));
}

#[test]
fn a_checkpoint_without_a_project_root_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let cp = Checkpoint::new(JobKind::CbmIndex, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    assert!(run_cbm_index_with(&file, |_, _, _| shell("exit 0")).is_err());
    assert!(file.exists());
}

/// A result that cannot take the place of the last one is told, and the pending file stays.
#[test]
fn a_result_that_cannot_be_saved_raises_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let pending = dir.path().join("result.pending");
    std::fs::write(&pending, "new").unwrap();
    // A file cannot replace a folder, so the rename fails.
    let result = dir.path().join("result");
    std::fs::create_dir(&result).unwrap();

    publish_result(&pending, &result, true);

    crate::agent_notice::assert_noticed(&["cannot save the index result"]);
    assert!(pending.exists());
}
