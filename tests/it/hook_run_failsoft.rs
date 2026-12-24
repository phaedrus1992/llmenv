#![expect(clippy::unwrap_used, clippy::expect_used, reason = "test scaffolding")]
//! Integration tests for the fail-soft contract of `llmenv hook-run <event>` (#187).
//!
//! Lifecycle hooks run on the agent's hot path — session start and every prompt
//! turn. The dispatcher's hard guarantee is: **it never blocks the agent.** No
//! matter what goes wrong (bad event name, no backend, malformed/SSRF-rejected
//! URL, unreachable host), the command must exit 0, emit nothing on stdout, and
//! degrade to a single `llmenv:`-prefixed warning on stderr.
//!
//! These tests drive the compiled binary (via `assert_cmd`) so they exercise the
//! real `run()` entry point end to end, including config resolution and the SSRF
//! URL guard. Backend-response parsing (JSON-RPC error bodies, missing/malformed
//! `result.content`) is covered by unit tests in `src/hook_run/mcp_client.rs`,
//! which can use the test-only client to point at a wiremock server. The
//! production CLI path's `McpHttpClient::new` allows loopback/private ranges
//! too (`SsrfPolicy::AllowPrivateNetwork`) — that's the expected topology for
//! llmenv's own ICM backend (AGENTS.md) — so these tests exercise that
//! directly rather than needing the test-only client's bypass.

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use std::time::Duration;
use tempfile::TempDir;

/// Current OS user, used to make a user scope match in test configs.
fn current_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "runner".to_string())
}

/// Write `config.yaml` into a fresh temp dir and return the dir (kept alive for
/// the test) plus its path. The dir doubles as `LLMENV_CONFIG_DIR`.
fn setup_config(content: &str) -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, content).unwrap();
    (dir, config_path)
}

/// A valid config whose active user scope carries tag `test`, with no `memory:`
/// backend. The hook resolves a scope but finds no memory MCP to talk to.
fn config_with_read_once(mode: &str) -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

features:
  read_once:
    enabled: true
    mode: {mode}
    ttl_seconds: 1200

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
        mode = mode,
    )
}

fn config_no_backend() -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
    )
}

/// A valid config whose memory backend resolves to `http://{addr}:{port}`.
/// The memory topology is the only path to a resolved backend URL — a plain
/// `mcp:` entry named `icm` is a reserved-name validation error. `addr` is the
/// `host:` table entry the `memory.server_host` points at, so it controls the
/// host portion of the resolved URL; `port` controls the port.
fn config_with_memory_addr(addr: &str, port: u16) -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

host:
  memhost:
    addr: "{addr}"

features:
  memory:
    - server_host: memhost
      port: {port}
      when: [test]

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
        addr = addr,
        port = port,
    )
}

/// The folders of the system tools, such as `git`. No llmenv companion program is in them.
#[cfg(unix)]
const SYSTEM_PATH: &str = "/usr/bin:/bin";

/// Build a `Command` for `llmenv hook-run <event>` pointed at the temp config
/// dir, with HOME-derived state redirected so the test never touches real config.
fn hook_cmd(config_dir: &std::path::Path, config_path: &std::path::Path, event: &str) -> Command {
    let mut cmd = crate::support::isolated_llmenv_cmd(config_dir);
    cmd.env("LLMENV_CONFIG", config_path)
        .arg("hook-run")
        .arg(event);
    // A real `codebase-memory-mcp` on PATH starts a detached indexer that outlives the test and
    // can hold the output pipe of another test (#4019).
    #[cfg(unix)]
    cmd.env("PATH", SYSTEM_PATH);
    cmd
}

/// Assert the fail-soft contract: exit 0, empty stdout, and a stderr warning
/// containing `stderr_needle`.
fn assert_fail_soft(mut cmd: Command, stderr_needle: &str) {
    cmd.timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")))
        .stderr(predicate::str::contains(stderr_needle));
}

/// Assert the session-start contract for a dead backend (#2358): exit 0, a stderr warning
/// containing `stderr_needle`, and the health notice on stdout so the agent sees it.
fn assert_fail_soft_with_health_notice(mut cmd: Command, stderr_needle: &str) {
    cmd.timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("MCP health check failed"))
        .stderr(predicate::str::contains(stderr_needle));
}

/// An unreachable backend fails soft. The agent sees the cause on stdout, because stderr from a
/// hook never reaches it. The other memory actions still run (#2736).
fn assert_unreachable_recall_notice(mut cmd: Command) {
    cmd.timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("MCP health check failed"))
        .stdout(predicate::str::contains("could not run 1 memory action"));
}

#[test]
fn unknown_event_exits_zero_with_notice_on_stdout() {
    // The event name is rejected before any config load. The agent reads stdout, not stderr,
    // so the notice goes there (#2748).
    let (dir, config_path) = setup_config(&config_no_backend());

    hook_cmd(dir.path(), &config_path, "not_a_real_event")
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::contains("unknown hook event"));
}

#[test]
fn no_memory_backend_active_exits_zero_with_warning() {
    // Valid config, active scope, but no `memory:` topology — nothing to recall.
    let (dir, config_path) = setup_config(&config_no_backend());

    assert_fail_soft(
        hook_cmd(dir.path(), &config_path, "session_start"),
        "no memory backend active",
    );
}

#[test]
fn malformed_backend_url_exits_zero_with_warning() {
    // A host addr that can't be DNS-resolved (`http://no-such-host.invalid:9`)
    // must fail-soft at client construction, not panic. The `.invalid` TLD is
    // reserved by RFC 2606 and guaranteed to never resolve.
    let (dir, config_path) = setup_config(&config_with_memory_addr("no-such-host.invalid", 9));

    assert_fail_soft_with_health_notice(
        hook_cmd(dir.path(), &config_path, "session_start"),
        "invalid memory backend URL",
    );
}

#[test]
fn loopback_url_is_allowed_not_ssrf_rejected() {
    // Loopback is the expected topology for llmenv's own same-host ICM backend
    // (AGENTS.md) and must NOT be SSRF-rejected — `McpHttpClient::new` uses
    // `SsrfPolicy::AllowPrivateNetwork`. Nothing listens on this discard port,
    // so the *connection* fails instead, but that's a plain unreachable-backend
    // fail-soft ("skipped"), not an "invalid ... SSRF" rejection.
    let (dir, config_path) = setup_config(&config_with_memory_addr("127.0.0.1", 9));

    assert_unreachable_recall_notice(hook_cmd(dir.path(), &config_path, "session_start"));
}

#[test]
fn private_network_url_is_allowed_not_ssrf_rejected() {
    // Private-range IPs are likewise the expected LAN topology for a remote
    // `icm serve` (AGENTS.md) and must not be SSRF-rejected.
    let (dir, config_path) = setup_config(&config_with_memory_addr("10.0.0.1", 8080));

    assert_unreachable_recall_notice(hook_cmd(dir.path(), &config_path, "session_start"));
}

#[test]
fn public_http_backend_is_refused_and_fails_soft() {
    // The memory backend is always rendered as `http://`, so a public IP literal is refused at
    // resolve time (#2483). The hook still exits 0, and the agent sees why. Uses the TEST-NET-1
    // documentation range (192.0.2.0/24, RFC 5737), so nothing reaches a real host.
    let (dir, config_path) = setup_config(&config_with_memory_addr("192.0.2.1", 9));
    let mut cmd = hook_cmd(dir.path(), &config_path, "session_start");
    cmd.timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("refusing cleartext http://"))
        .stdout(predicate::str::contains("https://"))
        .stderr(predicate::str::contains("session_start skipped"));
}

#[test]
fn all_events_fail_soft_without_backend() {
    // The fail-soft contract holds for every lifecycle event, not just one.
    let (dir, config_path) = setup_config(&config_no_backend());

    for event in [
        "session_start",
        "turn_start",
        "session_end",
        "pre_tool_use",
        "stop",
        "post_tool_batch",
        "post_tool_use_failure",
        "subagent_start",
        "subagent_task",
    ] {
        // The only stdout allowed is a content-less bundle notice, which is shown once (#3218).
        hook_cmd(dir.path(), &config_path, event)
            .timeout(Duration::from_secs(10))
            .assert()
            .success()
            .stdout(predicate::str::is_empty().or(predicate::str::contains("no content folder")));
    }
}

/// The agent-visible notice for a failed recall call (#2664).
const RECALL_FAILED_NOTICE: &str = "a memory recall call failed, so its records were not sent";

#[test]
fn adaptive_events_fail_soft_with_an_unreachable_backend() {
    // #2249: with a session id, these events take the adaptive flow and write
    // the recall ledger. A dead backend must exit 0. Each event gets a fresh state dir (#3896).
    for (event, payload) in [
        (
            "session_start",
            r#"{"hook_event_name":"SessionStart","session_id":"s1","source":"startup"}"#,
        ),
        (
            "turn_start",
            r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1","prompt":"hi"}"#,
        ),
        (
            "post_tool_use_failure",
            r#"{"hook_event_name":"PostToolUseFailure","session_id":"s1","tool_name":"Bash","error":"ImportError request_ctx"}"#,
        ),
        (
            "subagent_start",
            r#"{"hook_event_name":"SubagentStart","session_id":"s1","agent_id":"a1","agent_type":"Explore"}"#,
        ),
        (
            "post_tool_batch",
            r#"{"hook_event_name":"PostToolBatch","session_id":"s1","tool_calls":[]}"#,
        ),
    ] {
        let (dir, config_path) = setup_config(&config_with_memory_addr("127.0.0.1", 9));
        let assert = hook_cmd(dir.path(), &config_path, event)
            .write_stdin(payload)
            .timeout(Duration::from_secs(25))
            .assert()
            .success();
        // Session start prints the health notice on a dead backend (#2358). A failed recall
        // tells the agent so on stdout (#2664). PostToolBatch only records locally.
        match event {
            "session_start" => assert.stdout(predicate::str::contains("MCP health check failed")),
            "post_tool_batch" => assert.stdout(predicate::str::is_empty()),
            _ => assert.stdout(predicate::str::contains(RECALL_FAILED_NOTICE)),
        };
    }
}

#[test]
fn an_adaptive_turn_reports_a_dead_backend_on_stderr() {
    let (dir, config_path) = setup_config(&config_with_memory_addr("127.0.0.1", 9));
    hook_cmd(dir.path(), &config_path, "turn_start")
        .write_stdin(r#"{"hook_event_name":"UserPromptSubmit","session_id":"s1","prompt":"hi"}"#)
        .timeout(Duration::from_secs(20))
        .assert()
        .success()
        .stdout(predicate::str::contains(RECALL_FAILED_NOTICE))
        .stderr(predicate::str::contains(
            "llmenv: memory turn_start recall skipped: all",
        ));
}

#[test]
fn pre_tool_use_without_read_once_config_passes_through() {
    let (dir, config_path) = setup_config(&config_no_backend());
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")));
}

#[test]
fn pre_tool_use_with_read_once_warn_config_passes_through() {
    let (dir, config_path) = setup_config(&config_with_read_once("warn"));
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")));
}

#[test]
fn pre_tool_use_with_read_once_deny_config_passes_through() {
    let (dir, config_path) = setup_config(&config_with_read_once("deny"));
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")));
}

/// Helper: a synthetic PreToolUse payload for a Read tool call.
fn read_hook_payload(file_path: &str, session_id: &str) -> String {
    serde_json::json!({
        "hook_event_name": "PreToolUse",
        "session_id": session_id,
        "tool_name": "Read",
        "tool_input": {
            "file_path": file_path,
        },
    })
    .to_string()
}

#[test]
fn pre_tool_use_read_twice_warn_mode() {
    let (dir, config_path) = setup_config(&config_with_read_once("warn"));

    // Create a real file in its own temp dir so both subprocess calls see it.
    let test_file_dir = TempDir::new().unwrap();
    let file_path = test_file_dir.path().join("read_twice_warn.txt");
    fs::write(&file_path, b"content for warn mode test").unwrap();

    let session_id = "test-warn-twice";
    let payload = read_hook_payload(file_path.to_str().unwrap(), session_id);

    // First read — passes through, empty stdout
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")));

    // Second read — warns, non-empty stdout with advisory JSON
    let output = hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "warn mode second read should exit 0"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        !stdout.is_empty(),
        "warn mode second read should produce output"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("warn mode output should be valid JSON");
    let ctx = parsed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("");
    assert!(
        ctx.contains("already read"),
        "warn mode advisory should mention re-read; got: {ctx}"
    );
}

#[test]
fn pre_tool_use_read_twice_deny_mode() {
    let (dir, config_path) = setup_config(&config_with_read_once("deny"));

    let test_file_dir = TempDir::new().unwrap();
    let file_path = test_file_dir.path().join("read_twice_deny.txt");
    fs::write(&file_path, b"content for deny mode test").unwrap();

    let session_id = "test-deny-twice";
    let payload = read_hook_payload(file_path.to_str().unwrap(), session_id);

    // First read — passes through, empty stdout
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")));

    // Second read — denied, stdout should be a deny JSON envelope
    let output = hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "deny mode second read should exit 0"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        !stdout.is_empty(),
        "deny mode second read should produce output"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("deny mode output should be valid JSON");
    let deny = &parsed["hookSpecificOutput"];
    assert_eq!(
        deny["permissionDecision"].as_str(),
        Some("deny"),
        "should have permissionDecision=deny"
    );
    assert_eq!(
        deny["hookEventName"].as_str(),
        Some("PreToolUse"),
        "should have hookEventName=PreToolUse"
    );
    // `permissionDecisionReason` is the field Claude Code reads and shows to
    // the model on a deny. This asserted `deniedReason` — a name the engine
    // ignores — so the reason never reached Claude and the test agreed.
    let reason = deny["permissionDecisionReason"].as_str().unwrap_or("");
    assert!(
        reason.contains("already read"),
        "deny reason should mention re-read; got: {reason}"
    );
}

/// Like `config_with_read_once`, but also enables a file session-log sink at
/// Debug level — the level `PreToolUse`/`EventKind::ToolUse` events log at.
fn config_with_read_once_and_debug_session_log(mode: &str) -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

features:
  read_once:
    enabled: true
    mode: {mode}
    ttl_seconds: 1200

session_log:
  file:
    enabled: true
    level: debug
  transcript:
    enabled: false

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
        mode = mode,
    )
}

// #864: enabling read_once must not silently drop Debug-level session-log
// capture for PreToolUse events when a Debug-level sink is also enabled —
// both must fire, mirroring the #231 fix for the task-tracker Stop hook.
#[test]
fn pre_tool_use_read_twice_warn_with_debug_session_log_writes_log_and_advisory() {
    let (dir, config_path) = setup_config(&config_with_read_once_and_debug_session_log("warn"));

    let test_file_dir = TempDir::new().unwrap();
    let file_path = test_file_dir.path().join("read_twice_with_log.txt");
    fs::write(&file_path, b"content for session-log test").unwrap();

    let session_id = "test-read-once-session-log";
    let payload = read_hook_payload(file_path.to_str().unwrap(), session_id);

    // First read — passes through, empty stdout, but still logged at Debug.
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success()
        .stdout(predicate::str::is_empty().or(predicate::str::contains("content folder")));

    // Second read — warns, non-empty stdout with advisory JSON, AND still logged.
    let output = hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "warn mode second read should exit 0"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        !stdout.is_empty(),
        "warn mode second read should produce output"
    );
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("warn mode output should be valid JSON");
    let ctx = parsed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("");
    assert!(
        ctx.contains("already read"),
        "warn mode advisory should mention re-read; got: {ctx}"
    );

    let log_path = dir.path().join("session-log.jsonl");
    let log_content = fs::read_to_string(&log_path).expect("session-log.jsonl must exist");
    let tool_use_count = log_content.matches("\"tool_use\"").count();
    assert_eq!(
        tool_use_count, 2,
        "session log must record both PreToolUse events when read_once is \
         also enabled; got: {log_content}"
    );
}

/// Like `config_with_read_once_and_debug_session_log`, but the `memory:`
/// backend points at an unresolvable host. `read_once` computes its
/// decision first; the memory-client construction failure that follows
/// (`McpHttpClient::new`, #187's "invalid memory backend URL" fail-soft
/// path) is the "unrelated pipeline error" — independent of read_once,
/// and independent of tag/bundle-name validation (#1035 sanitizes those
/// at ingest, so an invalid tag/bundle name in config no longer reaches
/// the recall-query pipeline to force a failure there).
fn config_with_read_once_debug_log_and_broken_memory_backend(mode: &str) -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

host:
  memhost:
    addr: "no-such-host.invalid"

bundle:
  - name: test-bundle
    when: [test]

features:
  read_once:
    enabled: true
    mode: {mode}
    ttl_seconds: 1200
  memory:
    - server_host: memhost
      port: 9
      when: [test]

session_log:
  file:
    enabled: true
    level: debug
  transcript:
    enabled: false

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
        mode = mode,
    )
}

// #867: a read_once advisory/deny that's already been computed must not be
// silently discarded if an unrelated pipeline error (e.g. an unresolvable
// memory backend host) fires before it's appended to `out` — the caller
// degrades any `Err` from `run_inner` to "warn on stderr, nothing on
// stdout", which would otherwise defeat the already-decided read_once
// result.
#[test]
fn pre_tool_use_read_twice_warn_survives_pipeline_error_after_decision() {
    let (dir, config_path) = setup_config(
        &config_with_read_once_debug_log_and_broken_memory_backend("warn"),
    );

    let test_file_dir = TempDir::new().unwrap();
    let file_path = test_file_dir.path().join("read_twice_pipeline_error.txt");
    fs::write(&file_path, b"content for pipeline-error test").unwrap();

    let session_id = "test-read-once-pipeline-error";
    let payload = read_hook_payload(file_path.to_str().unwrap(), session_id);

    // First read — read_once records the file as read regardless of what the
    // (broken) pipeline does afterward.
    hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success();

    // Second read — read_once computes a non-empty "already read" advisory,
    // then the pipeline fails constructing the memory client. The advisory
    // must still reach stdout instead of being swallowed by the pipeline
    // error.
    let output = hook_cmd(dir.path(), &config_path, "pre_tool_use")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "second read must still exit 0 despite the pipeline error"
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        !stdout.is_empty(),
        "read_once advisory must not be discarded by an unrelated pipeline error"
    );
    let parsed: serde_json::Value = serde_json::from_str(stdout.trim())
        .expect("read_once advisory should still be valid JSON despite the pipeline error");
    let ctx = parsed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("");
    assert!(
        ctx.contains("already read"),
        "advisory should still mention re-read; got: {ctx}"
    );
}

/// A valid config with a file session-log sink enabled at Info level (the
/// level `SessionEnd`/`EventKind::LifecycleEnd` events log at), no memory
/// backend, and no other features.
fn config_with_file_session_log() -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

session_log:
  file:
    enabled: true
    level: info
  transcript:
    enabled: false

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
    )
}

// #866: the SessionEnd dedup early-return (skip the redundant Store when the
// context chunk is unchanged since the last SessionEnd) must not also skip
// session-log capture -- same bug class as #864/#231, this time for the
// dedup fast path.
#[test]
fn session_end_dedup_skip_still_writes_session_log() {
    let (dir, config_path) = setup_config(&config_with_file_session_log());

    let payload = serde_json::json!({
        "hook_event_name": "SessionEnd",
        "session_id": "test-session-end-dedup",
    })
    .to_string();

    // First SessionEnd -- no prior dedup snapshot, proceeds normally and logs.
    hook_cmd(dir.path(), &config_path, "session_end")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success();

    // Second SessionEnd with an identical context chunk -- the dedup fast
    // path fires (skipping the redundant store), but session-log capture
    // must still happen.
    hook_cmd(dir.path(), &config_path, "session_end")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success();

    let log_path = dir.path().join("session-log.jsonl");
    let log_content = fs::read_to_string(&log_path).expect("session-log.jsonl must exist");
    let lifecycle_end_count = log_content.matches("\"lifecycle_end\"").count();
    assert_eq!(
        lifecycle_end_count, 2,
        "session log must record both SessionEnd events even when the dedup \
         skip fires on the second one; got: {log_content}"
    );
}

/// #2355: the `claude -p` child that consolidation starts carries
/// `LLMENV_CONSOLIDATION_CHILD`. The guard blocks only the consolidation
/// start, so the rest of `hook-run` (here, the session log) still works under
/// a stray value.
#[test]
fn consolidation_guard_leaves_other_hook_work_running() {
    let (dir, config_path) = setup_config(&config_with_file_session_log());
    let payload = serde_json::json!({
        "hook_event_name": "SessionEnd",
        "session_id": "test-consolidation-guard",
    })
    .to_string();

    hook_cmd(dir.path(), &config_path, "session_end")
        .env("LLMENV_CONSOLIDATION_CHILD", "1")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success();

    let log = fs::read_to_string(dir.path().join("session-log.jsonl"))
        .expect("the session log must still be written under the guard");
    assert!(log.contains("\"lifecycle_end\""), "{log}");
}

fn config_with_codebase_memory() -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

features:
  codebase_memory:
    - when: [test]

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
    )
}

// #365: SessionStart with an active codebase_memory scope must not block or
// fail even when the codebase-memory-mcp binary isn't installed (fail-soft
// contract — the spawn attempt itself must never surface as a hook failure).
#[test]
fn session_start_with_codebase_memory_exits_zero_without_binary() {
    let (dir, config_path) = setup_config(&config_with_codebase_memory());
    hook_cmd(dir.path(), &config_path, "session_start")
        .timeout(Duration::from_secs(10))
        .assert()
        .success();
}

/// Put a fake `codebase-memory-mcp` with the given shell body first on `PATH`.
#[cfg(unix)]
fn with_fake_cbm(cmd: &mut Command, bin_dir: &std::path::Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let script = bin_dir.join("codebase-memory-mcp");
    fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    cmd.env("PATH", format!("{}:{SYSTEM_PATH}", bin_dir.display()));
}

// #2358: a codebase-memory server that exits at once is named on stdout, with its fix.
#[cfg(unix)]
#[test]
fn session_start_names_a_dead_codebase_memory_server() {
    let (dir, config_path) = setup_config(&config_with_codebase_memory());
    let bin = TempDir::new().unwrap();
    let mut cmd = hook_cmd(dir.path(), &config_path, "session_start");
    with_fake_cbm(&mut cmd, bin.path(), "exit 1");
    cmd.timeout(Duration::from_secs(20))
        .assert()
        .success()
        .stdout(predicate::str::contains("MCP health check failed"))
        .stdout(predicate::str::contains("codebase-memory-mcp"))
        .stdout(predicate::str::contains("cbm-daemon-internal"));
}

// #2358: a healthy server adds nothing to the session start output.
#[cfg(unix)]
#[test]
fn session_start_is_silent_when_codebase_memory_answers() {
    let (dir, config_path) = setup_config(&config_with_codebase_memory());
    let bin = TempDir::new().unwrap();
    let mut cmd = hook_cmd(dir.path(), &config_path, "session_start");
    let reply = r#"{"jsonrpc":"2.0","id":0,"result":{}}"#;
    with_fake_cbm(
        &mut cmd,
        bin.path(),
        &format!("read line\nprintf '%s\\n' '{reply}'"),
    );
    cmd.timeout(Duration::from_secs(20))
        .assert()
        .success()
        .stdout(predicate::str::contains("MCP health check failed").not());
}

/// A fake server that records each `allow-root <path>` call in `log` and lists no roots. An
/// empty record is unconfined, so the session has nothing to report.
#[cfg(unix)]
fn recording_cbm(log: &std::path::Path, add_status: i32) -> String {
    format!(
        "if [ \"$1\" = allow-root ]; then\n\
         if [ \"$2\" = --list ]; then echo 'allowed roots:'; exit 0; fi\n\
         echo \"$2\" >> '{}'\n\
         echo 'refused by the fake server' >&2\n\
         exit {add_status}\n\
         fi\n\
         read line\nprintf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{}}}}'",
        log.display()
    )
}

/// A fake server that lists one recorded root and answers the MCP handshake.
#[cfg(unix)]
fn listing_cbm(root: &str) -> String {
    format!(
        "if [ \"$1\" = allow-root ]; then echo 'allowed roots:'; echo '{root}'; exit 0; fi\n\
         read line\nprintf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{}}}}'"
    )
}

// #2916: SessionStart only reads the server's roots. It never records one.
#[cfg(unix)]
#[test]
fn session_start_never_runs_allow_root() {
    let (dir, config_path) = setup_config(&config_with_codebase_memory());
    let bin = TempDir::new().unwrap();
    let log = bin.path().join("roots.log");
    let mut cmd = hook_cmd(dir.path(), &config_path, "session_start");
    cmd.current_dir(dir.path());
    with_fake_cbm(&mut cmd, bin.path(), &recording_cbm(&log, 0));
    cmd.timeout(Duration::from_secs(20))
        .assert()
        .success()
        .stdout(predicate::str::contains("cannot index").not());
    assert!(
        !log.exists(),
        "SessionStart ran allow-root: {:?}",
        fs::read_to_string(&log)
    );
}

// #2916: a declared root that the server lacks is named on stdout, with the command for the user.
#[cfg(unix)]
#[test]
fn session_start_names_a_declared_root_the_server_lacks() {
    let declared = std::env::temp_dir();
    let config = config_with_codebase_memory().replace(
        "    - when: [test]",
        &format!(
            "    - when: [test]\n      allowed_roots: [\"{}\"]",
            declared.display()
        ),
    );
    let (dir, config_path) = setup_config(&config);
    let bin = TempDir::new().unwrap();
    let mut cmd = hook_cmd(dir.path(), &config_path, "session_start");
    cmd.current_dir(dir.path());
    with_fake_cbm(&mut cmd, bin.path(), &listing_cbm("/nonexistent-root-2916"));
    cmd.timeout(Duration::from_secs(20))
        .assert()
        .success()
        .stdout(predicate::str::contains("cannot index"))
        .stdout(predicate::str::contains("allow-root"))
        .stdout(predicate::str::contains("llmenv never runs"));
}

// #2916: an index_repository call outside the recorded roots is denied, and the reason names the
// command the user runs.
#[cfg(unix)]
#[test]
fn pre_tool_use_denies_an_index_outside_the_recorded_roots() {
    let (dir, config_path) = setup_config(&config_with_codebase_memory());
    let bin = TempDir::new().unwrap();
    let mut cmd = hook_cmd(dir.path(), &config_path, "pre_tool_use");
    cmd.current_dir(dir.path());
    with_fake_cbm(
        &mut cmd,
        bin.path(),
        &listing_cbm(&std::env::temp_dir().display().to_string()),
    );
    let payload = r#"{"hook_event_name":"PreToolUse","tool_name":"mcp__codebase-memory-mcp__index_repository","tool_input":{"repo_path":"/usr"}}"#;
    cmd.timeout(Duration::from_secs(20))
        .write_stdin(payload)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "outside the codebase-memory allowed roots",
        ))
        .stdout(predicate::str::contains("allow-root"));
}

/// A config whose host scope matches `hostname`, so this host owns the ICM server.
fn config_with_local_memory_server(port: u16, hostname: &str) -> String {
    format!(
        r#"
scope:
  network: []
  host:
    - id: me
      match:
        hostname: "{hostname}"
      tags: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

host:
  me:
    addr: "127.0.0.1"

features:
  memory:
    - server_host: me
      port: {port}
      listen_host: "127.0.0.1"
      when: [test]

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
        port = port,
        hostname = hostname,
    )
}

/// A stand-in `mcp-proxy`: serves HTTP on `--host`/`--port` and answers every POST with 200.
#[cfg(unix)]
const FAKE_MCP_PROXY: &str = r#"#!/usr/bin/env python3
import http.server, sys
a = sys.argv
host, port = a[a.index("--host") + 1], int(a[a.index("--port") + 1])
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length", 0)))
        self.send_response(200)
        self.send_header("mcp-session-id", "s")
        self.send_header("content-length", "2")
        self.end_headers()
        self.wfile.write(b"{}")
    def log_message(self, *args):
        pass
http.server.HTTPServer((host, port), H).serve_forever()
"#;

/// Kills the proxy that the hook started, so the test leaves no process behind.
#[cfg(unix)]
struct ProxyReaper(std::path::PathBuf);

#[cfg(unix)]
impl Drop for ProxyReaper {
    fn drop(&mut self) {
        if let Ok(pid) = fs::read_to_string(&self.0) {
            let _ = std::process::Command::new("kill")
                .args(["-9", pid.trim()])
                .status();
        }
    }
}

/// A free port in 20000-29999. The hook's stand-in proxy binds the port itself, so the test
/// cannot keep a listener. Other tests bind port 0, which the kernel serves from the ephemeral
/// range above 32768, so they cannot take this port in the gap (#2824).
#[cfg(unix)]
fn free_port_outside_the_ephemeral_range() -> u16 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    (0..1000)
        .map(|_| {
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let offset = (std::process::id().wrapping_mul(37).wrapping_add(n)) % 10_000;
            u16::try_from(20_000 + offset).unwrap()
        })
        .find(|port| std::net::TcpListener::bind(("127.0.0.1", *port)).is_ok())
        .expect("no free port in 20000-29999")
}

/// Run session start on a host that owns ICM, with nothing listening and the given stand-in
/// `mcp-proxy` first on `PATH`. The hook starts that stand-in when it finds ICM down.
#[cfg(unix)]
fn session_start_on_the_icm_host(fake_proxy: &str) -> assert_cmd::assert::Assert {
    use std::os::unix::fs::PermissionsExt;
    let port = free_port_outside_the_ephemeral_range();
    let hostname = rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .to_ascii_lowercase();
    let (dir, config_path) = setup_config(&config_with_local_memory_server(port, &hostname));
    let _reaper = ProxyReaper(dir.path().join("llmenv").join("mcp-proxy.pid"));
    let bin = TempDir::new().unwrap();
    let script = bin.path().join("mcp-proxy");
    fs::write(&script, fake_proxy).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    // The proxy start gives mcp-proxy the absolute path of `icm` (#2948), so a host with no `icm`
    // installed needs a stand-in too. The stand-in proxy never runs it.
    let icm = bin.path().join("icm");
    fs::write(&icm, "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(&icm, fs::Permissions::from_mode(0o755)).unwrap();
    let old_path = std::env::var("PATH").unwrap_or_default();
    hook_cmd(dir.path(), &config_path, "session_start")
        .env("PATH", format!("{}:{old_path}", bin.path().display()))
        .timeout(Duration::from_secs(30))
        .assert()
        .success()
}

// #2358: a stopped proxy on the host that owns ICM is restarted at session start, so no
// notice is needed.
#[cfg(unix)]
#[test]
fn session_start_restarts_a_stopped_proxy_on_the_icm_host() {
    session_start_on_the_icm_host(FAKE_MCP_PROXY)
        .stdout(predicate::str::contains("MCP health check failed").not());
}

// #2358 review: a restart that starts a proxy which still does not answer must leave ICM in the
// notice, with the reason from the second probe.
#[cfg(unix)]
#[test]
fn session_start_still_reports_icm_when_the_restarted_proxy_does_not_answer() {
    let broken = FAKE_MCP_PROXY.replace("self.send_response(200)", "self.send_response(500)");
    assert_ne!(broken, FAKE_MCP_PROXY);
    session_start_on_the_icm_host(&broken)
        .stdout(predicate::str::contains("MCP health check failed"))
        .stdout(predicate::str::contains("icm"))
        .stdout(predicate::str::contains("500"));
}

fn config_with_task_tracker() -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

features:
  task_tracker:
    enabled: true

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
    )
}

fn config_with_task_tracker_and_file_session_log() -> String {
    format!(
        r#"
scope:
  network: []
  host: []
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]

tag:
  test: ""

bundle:
  - name: test-bundle
    when: [test]

features:
  task_tracker:
    enabled: true

session_log:
  file:
    enabled: true
    level: info
  transcript:
    enabled: false

cache:
  sync_interval_minutes: 60

adapter:
  engine: claude-code
"#,
        user = current_user(),
    )
}

// #231: enabling task_tracker must not silently drop Stop-event session
// logging when a session-log sink is also enabled — both must fire.
#[test]
fn stop_with_task_tracker_and_file_session_log_writes_log_and_reminder() {
    let (dir, config_path) = setup_config(&config_with_task_tracker_and_file_session_log());

    crate::support::isolated_llmenv_cmd(dir.path())
        .env("LLMENV_CONFIG", &config_path)
        .env("CLAUDE_CODE_SESSION_ID", "test-stop-with-log")
        .args(["task", "session", "start", "sprint"])
        .assert()
        .success();
    crate::support::isolated_llmenv_cmd(dir.path())
        .env("LLMENV_CONFIG", &config_path)
        .env("CLAUDE_CODE_SESSION_ID", "test-stop-with-log")
        .args(["task", "add", "Wrap up the release notes"])
        .assert()
        .success();
    crate::support::isolated_llmenv_cmd(dir.path())
        .env("LLMENV_CONFIG", &config_path)
        .env("CLAUDE_CODE_SESSION_ID", "test-stop-with-log")
        .args(["task", "start", "wrap-up-the-release"])
        .assert()
        .success();

    let payload = serde_json::json!({
        "hook_event_name": "Stop",
        "session_id": "test-stop-with-log",
        "last_assistant_message": "done for now",
    })
    .to_string();
    let output = hook_cmd(dir.path(), &config_path, "stop")
        .env("LLMENV_STATE_DIR", dir.path())
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .output()
        .unwrap();
    assert!(output.status.success(), "stop hook must exit 0");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("Wrap up the release notes"),
        "stdout must carry the task-tracker reminder; got: {stdout}"
    );

    let log_path = dir.path().join("session-log.jsonl");
    let log_content = fs::read_to_string(&log_path).expect("session-log.jsonl must exist");
    assert!(
        log_content.contains("\"Stop\"") || log_content.contains("stop"),
        "session log must still record the Stop event when task_tracker is \
         also enabled; got: {log_content}"
    );
}

#[test]
fn stop_with_task_tracker_enabled_exits_zero() {
    let (dir, config_path) = setup_config(&config_with_task_tracker());
    let payload = serde_json::json!({
        "hook_event_name": "Stop",
        "session_id": "test-stop",
        "last_assistant_message": "done for now",
    })
    .to_string();
    hook_cmd(dir.path(), &config_path, "stop")
        .write_stdin(payload.as_str())
        .timeout(Duration::from_secs(10))
        .assert()
        .success();
}

#[test]
fn session_start_names_a_dead_backend_on_stdout_with_the_fix() {
    let (dir, config_path) = setup_config(&config_with_memory_addr("127.0.0.1", 9));
    hook_cmd(dir.path(), &config_path, "session_start")
        .write_stdin(r#"{"hook_event_name":"SessionStart","session_id":"s1","source":"startup"}"#)
        .timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("icm"))
        .stdout(predicate::str::contains("llmenv export"))
        .stdout(predicate::str::contains("does not serve memory"));
}

// #2358 review: a config that stops the managed servers from resolving must not turn the
// health check off in silence. Two different active codebase-memory entries are ambiguous. Two
// equal entries are one entry, as export merges them.
#[test]
fn session_start_says_when_the_health_check_could_not_run() {
    let config = config_with_codebase_memory().replace(
        "  codebase_memory:\n    - when: [test]\n",
        "  codebase_memory:\n    - when: [test]\n    - when: [test]\n      mem_budget_mb: 512\n",
    );
    assert!(config.matches("when: [test]").count() >= 2, "{config}");
    let (dir, config_path) = setup_config(&config);
    hook_cmd(dir.path(), &config_path, "session_start")
        .timeout(Duration::from_secs(20))
        .assert()
        .success()
        .stdout(predicate::str::contains("MCP health check could not run"));
}

/// A stand-in ICM endpoint: it answers `initialize`, then fails every other request with a 500.
#[cfg(unix)]
const FAKE_ICM_FAILING_CALLS: &str = r#"#!/usr/bin/env python3
import http.server, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("content-length", 0)))
        if b'"initialize"' in body:
            self.send_response(200)
            self.send_header("mcp-session-id", "s")
            self.send_header("content-length", "2")
            self.end_headers()
            self.wfile.write(b"{}")
        elif b"notifications/initialized" in body:
            self.send_response(202)
            self.send_header("content-length", "0")
            self.end_headers()
        else:
            self.send_response(500)
            self.send_header("content-length", "16")
            self.end_headers()
            self.wfile.write(b"upstream failure")
    def log_message(self, *args):
        pass
server = http.server.HTTPServer(("127.0.0.1", 0), H)
print(server.server_address[1], flush=True)
server.serve_forever()
"#;

/// Start the failing fake ICM server and return it with the port it bound. The server picks its
/// own port, so no parallel test can take it between a bind and a reuse (#2824).
#[cfg(unix)]
fn spawn_failing_icm(script_dir: &TempDir) -> (ChildGuard, u16) {
    use std::io::BufRead as _;
    let script = script_dir.path().join("fake_icm.py");
    fs::write(&script, FAKE_ICM_FAILING_CALLS).unwrap();
    let mut server = std::process::Command::new("python3")
        .arg(&script)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let port = line.trim().parse().unwrap();
    (ChildGuard(server), port)
}

/// Kills the fake server when the test ends.
#[cfg(unix)]
struct ChildGuard(std::process::Child);

#[cfg(unix)]
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// #2358 review: with a notice for one server, a memory error from a different cause must
// still reach the agent, not only stderr.
#[cfg(unix)]
#[test]
fn session_start_shows_the_memory_error_when_another_server_needs_a_notice() {
    let script_dir = TempDir::new().unwrap();
    let (_guard, port) = spawn_failing_icm(&script_dir);
    let config = config_with_memory_addr("127.0.0.1", port).replace(
        "      when: [test]\n\ncache:",
        "      when: [test]\n  codebase_memory:\n    - when: [test]\n\ncache:",
    );
    assert!(config.contains("codebase_memory"), "{config}");
    let (dir, config_path) = setup_config(&config);
    let bin = TempDir::new().unwrap();
    let mut cmd = hook_cmd(dir.path(), &config_path, "session_start");
    with_fake_cbm(&mut cmd, bin.path(), "exit 1");
    cmd.timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("codebase-memory-mcp"))
        .stdout(predicate::str::contains("could not run 1 memory action"))
        .stdout(predicate::str::contains("icm_wake_up returned HTTP 500"));
}

// A failing memory call reaches the agent as a notice, so a session does not run without memory
// and without a sign of it (#2358). The stderr warning stays for a terminal reader.
#[cfg(unix)]
#[test]
fn session_start_reports_a_failing_memory_call_to_the_agent() {
    let script_dir = TempDir::new().unwrap();
    let (_guard, port) = spawn_failing_icm(&script_dir);
    let (dir, config_path) = setup_config(&config_with_memory_addr("127.0.0.1", port));
    hook_cmd(dir.path(), &config_path, "session_start")
        .timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("could not run 1 memory action"))
        .stdout(predicate::str::contains("icm_wake_up returned HTTP 500"));
}

/// A configured backend with an invalid URL is an agent notice, not only a stderr line. Hook
/// stderr never reaches the agent (#3129).
#[test]
fn an_invalid_memory_backend_url_is_a_notice_on_stdout() {
    let (dir, config_path) = setup_config(&config_with_memory_addr("no-such-host.invalid", 9));

    hook_cmd(dir.path(), &config_path, "session_start")
        .timeout(Duration::from_secs(25))
        .assert()
        .success()
        .stdout(predicate::str::contains("memory session_start skipped"));
}
