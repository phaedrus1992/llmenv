use super::*;

fn ctx() -> ScopeContext {
    ScopeContext {
        tags: vec!["rust".into()],
        bundles: vec![],
        project: Some("llmenv".into()),
        cwd: "/tmp".into(),
        adapter: "claude-code".into(),
        llmenv_version: "3.0.0".into(),
        claude_code_version: String::new(),
    }
}

fn file_only_cfg(path: &std::path::Path) -> SessionLog {
    SessionLog {
        file: Some(llmenv_config::FileSinkConfig {
            enabled: true,
            level: LogLevel::Info,
            path: Some(path.to_string_lossy().into_owned()),
        }),
        transcript: Some(llmenv_config::TranscriptSinkConfig {
            enabled: false,
            level: LogLevel::Info,
            retention_days: None,
            queue: false,
        }),
        max_content_bytes: None,
    }
}

fn jsonl_lines(path: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn session_start_file_only_writes_lifecycle_and_scope() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session-log.jsonl");
    handle_session_log(HookEvent::SessionStart, &file_only_cfg(&path), None, &ctx());
    let lines = jsonl_lines(&path);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["kind"], "lifecycle_start");
    assert_eq!(lines[1]["kind"], "scope");
    assert!(
        lines[1]["content"]
            .as_str()
            .unwrap()
            .contains("llmenv-tag:rust")
    );
}

#[test]
fn session_end_file_only_writes_lifecycle_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session-log.jsonl");
    handle_session_log(HookEvent::SessionEnd, &file_only_cfg(&path), None, &ctx());
    let lines = jsonl_lines(&path);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "lifecycle_end");
}

#[test]
fn disabled_sinks_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session-log.jsonl");
    let cfg = SessionLog {
        file: Some(llmenv_config::FileSinkConfig {
            enabled: false,
            level: LogLevel::Info,
            path: Some(path.to_string_lossy().into_owned()),
        }),
        transcript: Some(llmenv_config::TranscriptSinkConfig {
            enabled: false,
            level: LogLevel::Info,
            retention_days: None,
            queue: false,
        }),
        max_content_bytes: None,
    };
    handle_session_log(HookEvent::SessionStart, &cfg, None, &ctx());
    assert!(!path.exists());
}
