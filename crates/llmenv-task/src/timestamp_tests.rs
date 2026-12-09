//! A task file whose time does not parse reads as the file time, and the next save writes it (#3910).

use super::*;
use tempfile::TempDir;

/// A command that changes a task reads it through `load_task`. A created_at that does not
/// parse reads as the file time, and the save that follows writes it (#3910).
#[test]
fn load_task_heals_a_bad_time_and_the_next_save_writes_it() {
    let dir = TempDir::new().expect("test");
    std::fs::create_dir_all(tasks_dir(dir.path())).expect("test");
    let json = r#"{"slug":"bad","title":"t","created_at":"yesterday","updated_at":"2026-01-01T00:00:00Z"}"#;
    let path = task_path(dir.path(), "bad");
    std::fs::write(&path, json).expect("test");

    let task = load_task(dir.path(), "bad").expect("a bad created_at is healed");
    assert!(llmenv_util::time::validate_stored(&task.created_at).is_ok());
    assert_eq!(
        std::fs::read_to_string(&path).expect("test"),
        json,
        "a read does not write"
    );

    save_task(dir.path(), &task).expect("test");
    let saved: Task =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("test")).expect("test");
    assert_eq!(saved.created_at, task.created_at);
    assert_ne!(saved.created_at, "yesterday");
}
