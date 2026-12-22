#![expect(clippy::unwrap_used, reason = "test scaffolding")]
//! The `llmenv memory` commands and the growth section of `llmenv doctor`, run as a user runs them,
//! against a server that answers as icm does (#4410, #4621).

use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A `claude` that answers each prompt with one short summary.
const FAKE_CLAUDE: &str = "#!/bin/sh\ncat > /dev/null\necho 'short summary'\n";

fn config(port: u16, cache_dir: &std::path::Path) -> String {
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
session_log:
  transcript:
    enabled: true
cache:
  cache_dir: "{cache}"
  sync_interval_minutes: 60
adapter:
  engine: claude-code
"#,
        cache = cache_dir.display()
    )
}

/// Four old memories of the topic `context-proj`.
fn records() -> String {
    let records: Vec<_> = (0..4)
        .map(|n| {
            serde_json::json!({
                "id": format!("r{n}"),
                "topic": "context-proj",
                "summary": format!("a long text about the work on part {n} of the project"),
                "importance": "high",
                "weight": 0.5,
                "created_at": "2020-01-01T00:00:00Z",
                "updated_at": "2020-01-01T00:00:00Z",
            })
        })
        .collect();
    serde_json::to_string(&records).unwrap()
}

async fn icm(topics: &str) -> MockServer {
    let server = MockServer::start().await;
    for (tool, answer) in [
        ("icm_memory_list_topics", topics),
        ("icm_memory_recall", &records()),
        (
            "icm_memory_consolidate",
            "Consolidated topic: context-proj (2 memories replaced, summary id s1)",
        ),
        ("icm_memory_store", "Stored memory: new-1"),
        (
            "icm_transcript_stats",
            r#"{"total_messages":400001,"oldest":null}"#,
        ),
        ("", ""),
    ] {
        Mock::given(method("POST"))
            .and(body_string_contains(tool))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "jsonrpc": "2.0", "id": 1,
                "result": {"content": [{"type": "text", "text": answer}]}
            })))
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
    fn new() -> Self {
        Self::with_topics("Topics:\n  context-proj: 4 memories\n")
    }

    fn with_topics(topics: &str) -> Self {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let server = rt.block_on(icm(topics));
        let dir = tempfile::tempdir().unwrap();
        let text = config(server.address().port(), &dir.path().join("cache"));
        std::fs::write(dir.path().join("config.yaml"), text).unwrap();
        for folder in ["proj", "bin"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        let claude = dir.path().join("bin/claude");
        std::fs::write(&claude, FAKE_CLAUDE).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { rt, server, dir }
    }

    /// Run llmenv in the project folder. It gives whether the run passed, and the whole output.
    fn run(&self, args: &[&str]) -> (bool, String) {
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let out = crate::support::isolated_llmenv_cmd(self.dir.path())
            .env("LLMENV_CONFIG", self.dir.path().join("config.yaml"))
            .env("PATH", path)
            .current_dir(self.dir.path().join("proj"))
            .args(args)
            .timeout(Duration::from_secs(60))
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (
            out.status.success(),
            String::from_utf8_lossy(&text).into_owned(),
        )
    }

    fn calls(&self, tool: &str) -> usize {
        let requests = self.rt.block_on(self.server.received_requests()).unwrap();
        requests
            .iter()
            .filter(|r| String::from_utf8_lossy(&r.body).contains(tool))
            .count()
    }

    /// The one backup file of the state folder.
    fn backup(&self) -> std::path::PathBuf {
        let dir = std::fs::read_dir(self.dir.path().join("memory-backups")).unwrap();
        let files: Vec<_> = dir.map(|f| f.unwrap().path()).collect();
        assert_eq!(files.len(), 1, "{files:?}");
        files[0].clone()
    }
}

const TOPIC: [&str; 5] = ["memory", "consolidate", "context-proj", "--chunk-size", "2"];

#[test]
fn a_merge_changes_nothing_until_apply_and_yes_are_given() {
    let setup = Setup::new();
    let (ok, text) = setup.run(&TOPIC);
    assert!(ok, "{text}");
    assert!(text.contains("2 records become this summary"), "{text}");
    assert!(text.contains("Nothing was changed. Give --apply"), "{text}");

    // The test has no terminal, so nobody can answer the question.
    let (ok, text) = setup.run(&[&TOPIC[..], &["--apply"]].concat());
    assert!(!ok && text.contains("Fix: give --yes"), "{text}");
    assert_eq!(setup.calls("icm_memory_consolidate"), 0);

    let (ok, text) = setup.run(&[&TOPIC[..], &["--apply", "--yes"]].concat());
    assert!(ok, "{text}");
    assert_eq!(setup.calls("icm_memory_consolidate"), 2);
    assert!(text.contains("To bring the records back"), "{text}");
    assert!(setup.backup().exists());
}

#[test]
fn a_topic_with_few_old_records_is_not_merged() {
    let setup = Setup::new();
    let (ok, text) = setup.run(&["memory", "consolidate", "context-proj"]);
    assert!(ok && text.contains("too few old records"), "{text}");
    let (ok, text) = setup.run(&["memory", "consolidate", "context-other"]);
    assert!(!ok && text.contains("has no topic"), "{text}");
}

#[test]
fn a_restore_needs_the_server_of_the_backup() {
    let setup = Setup::new();
    let write = |server: &str| {
        let path = setup.dir.path().join("b.json");
        let backup = serde_json::json!({
            "version": 1,
            "server": server,
            "records": [{"id": "gone", "topic": "context-proj", "summary": "x", "importance": "low"}],
        });
        std::fs::write(&path, backup.to_string()).unwrap();
        path.display().to_string()
    };
    let other = write("http://192.0.2.1:9092/");
    let (ok, text) = setup.run(&["memory", "consolidate", "--restore", &other]);
    assert!(!ok && text.contains("http://192.0.2.1:9092/"), "{text}");
    assert_eq!(setup.calls("icm_memory_store"), 0);

    let args = [
        "memory",
        "consolidate",
        "--restore",
        &other,
        "--other-server",
    ];
    let (ok, text) = setup.run(&args);
    assert!(ok && text.contains("Stored 1 of 1 records"), "{text}");
    assert_eq!(setup.calls("icm_memory_store"), 1);
}

#[test]
fn list_and_diff_read_the_memories_of_the_project() {
    let setup = Setup::new();
    let (ok, text) = setup.run(&["memory", "list"]);
    assert!(ok && text.contains("part 3 of the project"), "{text}");
    let (ok, text) = setup.run(&["memory", "diff"]);
    assert!(ok && text.contains("No previous snapshot"), "{text}");
    let (ok, text) = setup.run(&["memory", "diff"]);
    assert!(ok && text.contains("No changes since"), "{text}");
}

#[test]
fn doctor_warns_when_the_memory_store_grows_too_large() {
    let setup = Setup::with_topics("Topics:\n  context-proj: 101 memories\n");
    let (_, text) = setup.run(&["doctor"]);
    assert!(text.contains("Memory growth:"), "{text}");
    assert!(
        text.contains("ICM holds 400001 transcript messages"),
        "{text}"
    );
    assert!(
        text.contains("The largest: context-proj (101). Fix: run `llmenv memory consolidate"),
        "{text}"
    );
}
