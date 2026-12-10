#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! `llmenv consolidate --dry-run` runs the real consolidation prompt and backend on fixed
//! summaries. It makes no ICM call, so a mock ICM server must see no request (#4306).

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::Duration;

use wiremock::MockServer;

/// A `claude` that records its arguments and prints the JSON of `claude -p --output-format json`.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_CLAUDE_ARGS"
cat > /dev/null
if [ "${FAKE_CLAUDE_MODE:-}" = error ]; then
  echo '{"is_error":true,"result":"credit balance too low"}'
  exit 1
fi
cat <<'JSON'
{"is_error":false,"result":"- Keep rules short\n- Run the tests","stop_reason":"end_turn","usage":{"input_tokens":9,"output_tokens":4,"cache_read_input_tokens":1,"cache_creation_input_tokens":2},"modelUsage":{"claude-fake-1":{}}}
JSON
"#;

fn config(port: u16, cache_dir: &Path) -> String {
    let user = std::env::var("USER").unwrap_or_else(|_| "runner".to_string());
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
    addr: "127.0.0.1"
features:
  memory:
    - server_host: memhost
      port: {port}
      when: [test]
      consolidation:
        backend: claude-cli
        max_rules_per_session: 1
cache:
  cache_dir: "{cache}"
  sync_interval_minutes: 60
adapter:
  engine: claude-code
"#,
        cache = cache_dir.display()
    )
}

struct Setup {
    dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
    server: MockServer,
}

impl Setup {
    fn new() -> Self {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(MockServer::start());
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.yaml"),
            config(server.address().port(), &dir.path().join("cache")),
        )
        .unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let claude = bin.join("claude");
        std::fs::write(&claude, FAKE_CLAUDE).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir, rt, server }
    }

    fn dry_run(&self, input: &str) -> std::process::Output {
        self.dry_run_in_mode(input, "ok")
    }

    fn dry_run_in_mode(&self, input: &str, mode: &str) -> std::process::Output {
        let cases = self.dir.path().join("cases.jsonl");
        std::fs::write(&cases, input).unwrap();
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        crate::support::isolated_llmenv_cmd(self.dir.path())
            .env("LLMENV_CONFIG", self.dir.path().join("config.yaml"))
            .env("PATH", path)
            .env("FAKE_CLAUDE_ARGS", self.dir.path().join("args.txt"))
            .env("FAKE_CLAUDE_MODE", mode)
            .current_dir(self.dir.path())
            .args(["consolidate", "--dry-run", "--input"])
            .arg(&cases)
            .timeout(Duration::from_secs(60))
            .output()
            .unwrap()
    }
}

fn lines(out: &std::process::Output) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn a_dry_run_prints_one_row_per_case_and_calls_no_icm() {
    let setup = Setup::new();
    let out = setup.dry_run(concat!(
        r#"{"id":"good","summaries":["a","b","c"]}"#,
        "\n",
        r#"{"id":"short","summaries":["a","b"]}"#,
        "\n",
    ));
    assert!(out.status.success(), "{out:?}");

    let rows = lines(&out);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0]["id"], "good");
    assert_eq!(rows[0]["status"], "ok");
    assert_eq!(rows[0]["backend"], "claude-cli");
    assert_eq!(rows[0]["model"], "claude-fake-1");
    assert_eq!(rows[0]["stop_reason"], "end_turn");
    assert_eq!(rows[0]["usage"]["input_tokens"], 9);
    assert_eq!(
        rows[0]["rules"],
        serde_json::json!(["Keep rules short"]),
        "max_rules_per_session is 1"
    );
    assert_eq!(rows[1]["id"], "short");
    assert_eq!(rows[1]["status"], "error");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("short"),
        "diagnostics name the failed case: {stderr}"
    );

    let args = std::fs::read_to_string(setup.dir.path().join("args.txt")).unwrap();
    assert!(
        args.contains("--output-format\njson"),
        "dry run asks for JSON: {args}"
    );

    let requests = setup.rt.block_on(setup.server.received_requests()).unwrap();
    assert!(requests.is_empty(), "no ICM call is made: {requests:?}");
}

#[test]
fn a_run_where_no_case_can_run_exits_non_zero() {
    let setup = Setup::new();
    let out = setup.dry_run("{\"id\":\"short\",\"summaries\":[\"a\"]}\n");
    assert!(!out.status.success(), "{out:?}");
    let rows = lines(&out);
    assert_eq!(rows[0]["status"], "error");
}

#[test]
fn the_dry_run_flag_is_required() {
    let setup = Setup::new();
    let out = crate::support::isolated_llmenv_cmd(setup.dir.path())
        .args(["consolidate", "--input", "cases.jsonl"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--dry-run"));
}

#[test]
fn a_claude_error_on_stdout_reaches_the_case_error() {
    let setup = Setup::new();
    let out = setup.dry_run_in_mode(
        &format!("{}\n", r#"{"id":"c","summaries":["a","b","c"]}"#),
        "error",
    );
    assert!(!out.status.success(), "no case could run: {out:?}");
    let rows = lines(&out);
    assert_eq!(rows[0]["status"], "error");
    let error = rows[0]["error"].as_str().unwrap();
    assert!(error.contains("credit balance too low"), "{error}");
}
