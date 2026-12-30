//! The ICM tier arrays name the tools that a served `icm` reports (#2763).

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

use crate::adapter::claude_code::{ICM_DESTRUCTIVE, ICM_MUTATION, ICM_READ_ONLY};

/// A server without embeddings, as this test starts it, does not list these tools.
const NEEDS_EMBEDDINGS: &[&str] = &["icm_memory_embed_all"];

/// The tool names that `icm serve` lists, from a database in `home`.
fn served_tools(icm: &std::path::Path, home: &std::path::Path) -> BTreeSet<String> {
    let mut server = Command::new(icm)
        .arg("serve")
        .arg("--no-embeddings")
        .arg("--db")
        .arg(home.join("memories.db"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env_remove("ICM_DB_BACKEND")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = server.stdin.take().unwrap();
    for message in [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"llmenv","version":"1"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    ] {
        writeln!(stdin, "{message}").unwrap();
    }
    let stdout = server.stdout.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let reply = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(&line).ok())
            .find(|value| value["id"] == 2);
        sender.send(reply).ok();
    });
    // A server that gives no tool list in this time fails the test.
    let reply = receiver.recv_timeout(std::time::Duration::from_secs(60));
    drop(stdin);
    server.kill().unwrap();
    server.wait().unwrap();
    let reply = reply.ok().flatten().unwrap();
    reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_tier_arrays_match_the_tools_of_a_served_icm() {
    let Ok(icm) = crate::path_lookup::resolve_program("icm") else {
        // The CI job that installs `icm` sets the variable, so it cannot skip in silence.
        assert_ne!(
            std::env::var("LLMENV_REQUIRE_ICM").as_deref(),
            Ok("1"),
            "LLMENV_REQUIRE_ICM is set, and `icm` is not on PATH"
        );
        tracing::warn!("skipped: no `icm` on PATH");
        return;
    };
    let home = tempfile::tempdir().unwrap();

    let served = served_tools(&icm, home.path());

    let listed: BTreeSet<String> = [ICM_READ_ONLY, ICM_MUTATION, ICM_DESTRUCTIVE]
        .iter()
        .flat_map(|tier| tier.iter())
        .filter(|name| !NEEDS_EMBEDDINGS.contains(name))
        .map(|name| (*name).to_owned())
        .collect();
    let missing: Vec<_> = served.difference(&listed).collect();
    let gone: Vec<_> = listed.difference(&served).collect();
    assert!(
        missing.is_empty() && gone.is_empty(),
        "served and in no tier: {missing:?}; in a tier and not served: {gone:?}"
    );
}
