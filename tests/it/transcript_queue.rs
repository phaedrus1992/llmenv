#![expect(clippy::expect_used, reason = "test scaffolding")]
//! The transcript queue with a memory server that does not answer: a hook queues the event, the
//! sender keeps it, and `llmenv doctor` names the server that it waits for.

use std::path::Path;

use crate::support::isolated_llmenv_cmd;

/// A config with one memory server on a port that nothing listens on.
fn write_config(dir: &Path) {
    std::fs::write(
        dir.join("config.yaml"),
        "host:\n  memhost:\n    addr: 127.0.0.1\n\
         features:\n  memory:\n    - server_host: memhost\n      port: 1\n      when: [t]\n",
    )
    .expect("write config");
}

fn llmenv(dir: &Path, args: &[&str], stdin: &str) -> std::process::Output {
    isolated_llmenv_cmd(dir)
        .env("LLMENV_EXTRA_TAGS", "t")
        .args(args)
        .write_stdin(stdin)
        .output()
        .expect("run llmenv")
}

#[test]
fn an_event_for_a_silent_server_waits_in_the_queue_and_doctor_names_it() {
    let dir = tempfile::TempDir::new().expect("temp dir");
    write_config(dir.path());
    let payload = r#"{"session_id":"s1","prompt":"hello","hook_event_name":"UserPromptSubmit"}"#;

    let hook = llmenv(dir.path(), &["hook-run", "user_prompt_submit"], payload);
    assert!(hook.status.success(), "{hook:?}");
    let drain = llmenv(dir.path(), &["session-log-drain"], "");
    assert!(drain.status.success(), "{drain:?}");

    let doctor = llmenv(dir.path(), &["doctor"], "");
    let stderr = String::from_utf8_lossy(&doctor.stderr);
    assert!(
        stderr.contains("events wait for 127.0.0.1"),
        "doctor must name the server: {stderr}"
    );
}
