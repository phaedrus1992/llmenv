#![expect(clippy::expect_used, reason = "test scaffolding")]
//! #4483: `plugin-sync` records the version of each plugin and warns on a new major version.

use std::fs;
use std::path::{Path, PathBuf};

use crate::support::isolated_llmenv_cmd;

fn write_version(market: &Path, version: &str) {
    let plugin = market.join("plugins/tool/.claude-plugin");
    fs::create_dir_all(&plugin).expect("create plugin folder");
    let manifest = format!(r#"{{"name":"tool","version":"{version}"}}"#);
    fs::write(plugin.join("plugin.json"), manifest).expect("write plugin.json");
}

/// A config with one path marketplace that holds the plugin `tool`.
fn setup(dir: &Path) -> PathBuf {
    let market = dir.join("market");
    fs::create_dir_all(market.join(".claude-plugin")).expect("create marketplace");
    fs::write(
        market.join(".claude-plugin/marketplace.json"),
        r#"{"name":"local","plugins":[{"name":"tool","source":"./plugins/tool"}]}"#,
    )
    .expect("write marketplace.json");
    let config = format!(
        "cache:\n  cache_dir: {cache}\nscope:\n  user:\n    - id: me\n      match:\n        \
         user: {user}\n      tags: [test]\nmarketplace:\n  - name: local\n    source: {market}\n\
         plugin-collection:\n  - name: work\n    when: [test]\n    plugins: [\"local:tool\"]\n",
        cache = dir.join("cache").display(),
        market = market.display(),
        user = std::env::var("USER").expect("USER is set"),
    );
    fs::write(dir.join("config.yaml"), config).expect("write config");
    market
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = isolated_llmenv_cmd(dir)
        .args(args)
        .output()
        .expect("run llmenv");
    let text = String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned();
    assert!(out.status.success(), "llmenv {args:?} failed: {text}");
    text
}

#[test]
fn plugin_sync_warns_when_a_plugin_gets_a_new_major_version() {
    let tmp = tempfile::TempDir::new().expect("temp dir");
    let market = setup(tmp.path());

    write_version(&market, "5.9.2");
    let first = run(tmp.path(), &["plugin-sync"]);
    assert!(!first.contains("WARNING"), "{first}");
    let listed = run(tmp.path(), &["status", "plugins"]);
    assert!(listed.contains("tool@local 5.9.2"), "{listed}");

    write_version(&market, "6.0.0");
    let second = run(tmp.path(), &["plugin-sync"]);
    assert!(second.contains("tool@local  5.9.2 -> 6.0.0"), "{second}");
}

#[test]
fn the_warning_reaches_the_next_session_one_time() {
    let tmp = tempfile::TempDir::new().expect("temp dir");
    let market = setup(tmp.path());
    write_version(&market, "1.0.0");
    run(tmp.path(), &["plugin-sync"]);
    write_version(&market, "2.0.0");
    run(tmp.path(), &["plugin-sync"]);
    let session = |dir: &Path| {
        let out = isolated_llmenv_cmd(dir)
            .args(["hook-run", "--engine", "claude_code", "session_start"])
            .write_stdin(
                r#"{"hook_event_name":"SessionStart","session_id":"s","source":"startup"}"#,
            )
            .output()
            .expect("run llmenv");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let first = session(tmp.path());
    assert!(first.contains("tool@local  1.0.0 -> 2.0.0"), "{first}");
    let second = session(tmp.path());
    assert!(!second.contains("crossed a major"), "{second}");
}
