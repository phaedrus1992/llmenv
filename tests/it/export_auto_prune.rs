#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! `llmenv export` runs the `auto_prune` pass, and the shell evaluates the stdout of `export`.
//! The prune summary must therefore stay out of stdout (#2947). The pass runs one time each day for
//! a project, and only with `prune_after` (#3420).

use std::time::Duration;

use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn reply(text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(serde_json::json!({
        "jsonrpc": "2.0", "id": 1,
        "result": {"content": [{"type": "text", "text": text}]}
    }))
}

fn config(port: u16, cache_dir: &std::path::Path, extra: &str) -> String {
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
      auto_prune: true
{extra}cache:
  cache_dir: "{cache}"
  sync_interval_minutes: 60
adapter:
  engine: claude-code
"#,
        cache = cache_dir.display()
    )
}

/// A server with one old memory of the project `proj`. It answers a blank query with `[]`, as icm
/// does (#4621).
async fn icm() -> MockServer {
    let server = MockServer::start().await;
    let old = r#"[{"id":"old-1","topic":"context-proj","summary":"s","importance":"low",
        "weight":0.01,"updated_at":"2020-01-01T00:00:00Z"}]"#;
    for (text, answer) in [
        (r#""query":"""#, "[]"),
        ("icm_memory_recall", old),
        (
            "icm_memory_list_topics",
            "Topics:\n  context-proj: 1 memories\n",
        ),
        ("", ""),
    ] {
        Mock::given(method("POST"))
            .and(body_string_contains(text))
            .respond_with(reply(answer))
            .mount(&server)
            .await;
    }
    server
}

struct Setup {
    rt: tokio::runtime::Runtime,
    server: MockServer,
    dir: tempfile::TempDir,
}

impl Setup {
    fn new(extra: &str) -> Self {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(icm());
        let dir = tempfile::tempdir().unwrap();
        let text = config(server.address().port(), &dir.path().join("cache"), extra);
        std::fs::write(dir.path().join("config.yaml"), text).unwrap();
        let project = dir.path().join("proj");
        std::fs::create_dir_all(&project).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&project)
            .status()
            .unwrap();
        assert!(init.success());
        Self { rt, server, dir }
    }

    /// Run `llmenv export`, and give its stdout and stderr.
    fn export(&self) -> (String, String) {
        let out = crate::support::isolated_llmenv_cmd(self.dir.path())
            .env("LLMENV_CONFIG", self.dir.path().join("config.yaml"))
            .current_dir(self.dir.path().join("proj"))
            .arg("export")
            .timeout(Duration::from_secs(30))
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
        (text(&out.stdout), text(&out.stderr))
    }

    fn forgets(&self) -> usize {
        let requests = self.rt.block_on(self.server.received_requests()).unwrap();
        requests
            .iter()
            .filter(|r| String::from_utf8_lossy(&r.body).contains("icm_memory_forget"))
            .count()
    }
}

#[test]
fn export_prunes_one_time_each_day_and_keeps_the_summary_out_of_stdout() {
    let setup = Setup::new("      prune_after: { low: 30d }\n");
    let (stdout, _) = setup.export();
    assert!(!stdout.contains("Prune"), "{stdout}");
    assert!(!stdout.contains("record(s)"), "{stdout}");
    assert_eq!(
        setup.forgets(),
        1,
        "the prune ran and deleted the old record"
    );
    setup.export();
    assert_eq!(
        setup.forgets(),
        1,
        "the second export of the day does not prune"
    );
}

#[test]
fn export_without_prune_after_deletes_nothing_and_names_the_key_one_time() {
    let setup = Setup::new("");
    let (stdout, stderr) = setup.export();
    assert!(!stdout.contains("prune_after"), "{stdout}");
    assert!(stderr.contains("has no `prune_after`"), "{stderr}");
    let (_, stderr) = setup.export();
    assert!(!stderr.contains("prune_after"), "{stderr}");
    assert_eq!(setup.forgets(), 0);
}
