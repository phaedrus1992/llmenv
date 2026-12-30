#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! The notice of a breaker trip from the built binary. The breaker flags of the binary are not
//! the ones of the unit tests.

use std::net::TcpListener;
use std::time::Duration;

use tempfile::TempDir;

/// A server that accepts each connection and never answers, so only the recall budget ends a call.
fn silent_server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let _open: Vec<_> = listener.incoming().collect();
    });
    port
}

fn config(port: u16) -> String {
    let user = std::env::var("USER").unwrap_or_else(|_| "runner".to_string());
    format!(
        r#"
scope:
  user:
    - id: test-user
      match:
        user: {user}
      tags: [test]
tag:
  test: ""
host:
  memhost:
    addr: "127.0.0.1"
features:
  memory:
    - server_host: memhost
      port: {port}
      when: [test]
      turn_start_budget_secs: 1
adapter:
  engine: claude-code
"#
    )
}

/// #4648: a server that is too slow shows only as cuts, until they open the breaker. The turn
/// then tells the outage, and the breaker adds no notice of its own.
#[test]
fn a_turn_that_opens_the_breaker_gives_one_outage_notice() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    std::fs::write(&config_path, config(silent_server())).unwrap();
    // One failure short of open.
    std::fs::write(
        dir.path().join("recall-breaker.json"),
        r#"{"consecutive_failures":2,"open_until_unix":0}"#,
    )
    .unwrap();

    let mut cmd = crate::support::isolated_llmenv_cmd(dir.path());
    cmd.env("LLMENV_CONFIG", &config_path)
        .args(["hook-run", "turn_start"])
        .write_stdin(r#"{"session_id":"s1","prompt":"how does the build work"}"#)
        .timeout(Duration::from_secs(25));
    // A real `codebase-memory-mcp` on PATH starts a detached indexer (#4019).
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin");
    let output = cmd.assert().success().get_output().stdout.clone();

    let stdout = String::from_utf8(output).unwrap();
    assert!(stdout.contains("fails or is slow"), "{stdout}");
    assert!(!stdout.contains("recall is skipped for"), "{stdout}");
}
