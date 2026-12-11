use proptest::prelude::*;

use super::*;

// -- isolated claude -p child (#2355) --

#[test]
fn claude_command_isolates_the_child_and_sets_the_guard() {
    let cmd = claude_command(std::path::Path::new("claude"), CliOutput::Text);
    let std_cmd = cmd.as_std();
    let args: Vec<&std::ffi::OsStr> = std_cmd.get_args().collect();
    let has_pair = |flag: &str, value: &str| {
        args.windows(2)
            .any(|w| w[0] == std::ffi::OsStr::new(flag) && w[1] == std::ffi::OsStr::new(value))
    };
    assert!(
        has_pair(
            "--settings",
            r#"{"disableAllHooks":true,"outputStyle":"default"}"#
        ),
        "{args:?}"
    );
    assert!(has_pair("--tools", ""), "{args:?}");
    // Dropping the setting sources would drop auth held in settings.
    assert!(!args.contains(&std::ffi::OsStr::new("--setting-sources")));
    assert!(args.contains(&std::ffi::OsStr::new("--strict-mcp-config")));
    assert!(args.contains(&std::ffi::OsStr::new("-p")));
    // `--bare` would drop OAuth auth, which this backend exists for.
    assert!(!args.contains(&std::ffi::OsStr::new("--bare")));
    let guard = std_cmd
        .get_envs()
        .find(|(k, _)| *k == std::ffi::OsStr::new(CHILD_GUARD_ENV))
        .and_then(|(_, v)| v);
    assert_eq!(guard, Some(std::ffi::OsStr::new("1")));
    let wait = std_cmd
        .get_envs()
        .find(|(k, _)| *k == std::ffi::OsStr::new("CLAUDE_CODE_MCP_STARTUP_WAIT_MS"))
        .and_then(|(_, v)| v);
    assert_eq!(wait, Some(std::ffi::OsStr::new("0")));
}

fn memory_entry(when: &str, enabled: Option<bool>) -> crate::config::Memory {
    let consolidation = enabled.map_or(String::new(), |e| {
        format!("consolidation:\n  enabled: {e}\n  max_rules_per_session: 4\n")
    });
    serde_yaml::from_str(&format!(
        "server_host: h\nport: 1\nwhen: [{when}]\n{consolidation}"
    ))
    .expect("valid Memory fixture YAML")
}

proptest! {
    // Oracle check: exactly one tag-active entry decides, and only when its
    // consolidation is enabled; with two active entries none applies.
    #[test]
    fn active_consolidation_matches_oracle(
        entries in proptest::collection::vec(
            (0u8..3, proptest::option::of(any::<bool>())),
            0..5,
        ),
        active in proptest::collection::btree_set(0u8..3, 0..3),
    ) {
        let memory: Vec<crate::config::Memory> = entries
            .iter()
            .map(|(tag, enabled)| memory_entry(&format!("t{tag}"), *enabled))
            .collect();
        let tags: std::collections::BTreeSet<String> =
            active.iter().map(|t| format!("t{t}")).collect();
        let hits: Vec<_> = entries.iter().filter(|(tag, _)| active.contains(tag)).collect();
        let expected = hits.len() == 1 && hits[0].1.unwrap_or(false);
        prop_assert_eq!(active_consolidation(&memory, &tags).is_some(), expected);
    }
}

#[test]
fn active_consolidation_uses_the_tag_active_entry() {
    let tags = std::collections::BTreeSet::from(["on".to_string()]);
    let memory = vec![
        memory_entry("off", Some(true)),
        memory_entry("on", Some(true)),
    ];
    let cc = active_consolidation(&memory, &tags).expect("active entry consolidates");
    assert_eq!(cc.max_rules_per_session, 4);
}

#[test]
fn active_consolidation_none_when_disabled_absent_or_inactive() {
    let tags = std::collections::BTreeSet::from(["on".to_string()]);
    assert!(active_consolidation(&[memory_entry("on", Some(false))], &tags).is_none());
    assert!(active_consolidation(&[memory_entry("on", None)], &tags).is_none());
    assert!(active_consolidation(&[memory_entry("off", Some(true))], &tags).is_none());
    assert!(active_consolidation(&[], &tags).is_none());
}

// -- request ids (#2397) --

fn ok_body(text: &str) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,
        "result":{"content":[{"type":"text","text":text}]}})
}

async fn store_calls(server: &wiremock::MockServer) -> Vec<serde_json::Value> {
    server
        .received_requests()
        .await
        .expect("recorded")
        .iter()
        .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .filter(|b| b["params"]["name"] == "icm_memory_store")
        .collect()
}

/// The notice list is shared by every test of a process. A test that asserts on the store-rule
/// notice, and a test that raises it, take this turn.
static STORE_NOTICE_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

// #4338: an open write breaker stops the rule loop. Each later rule would skip too, so the
// run ends with no store call and no notice for each rule.
#[tokio::test]
async fn an_open_write_breaker_stops_the_rule_loop_without_a_notice_per_rule() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let _turn = STORE_NOTICE_TURN.lock().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body("[]")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let dir = tempfile::tempdir().expect("tempdir");
    let until = crate::hook_run::session_state::unix_now() + 100;
    std::fs::write(
        crate::hook_run::recall_breaker::write::path_in(dir.path()),
        format!(r#"{{"consecutive_failures":0,"open_until_unix":{until}}}"#),
    )
    .expect("write the breaker state");
    crate::agent_notice::forget_containing("consolidation could not store a rule");
    let run = RunScope {
        project: "proj-open",
        run_id: "run-1",
    };
    let rules = ["Rule one about formatting", "Rule two about commits"];
    let counts = store_new_rules(&client, Some(dir.path()), &run, &rules).await;
    assert_eq!(counts, (0, 0));
    assert!(
        store_calls(&server).await.is_empty(),
        "an open breaker makes no store call"
    );
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        !notices.contains("consolidation could not store a rule"),
        "{notices}"
    );
}

#[tokio::test]
async fn a_resumed_batch_stores_each_rule_once_with_a_request_keyword() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body("[]")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let dir = tempfile::tempdir().expect("tempdir");
    let rules = [
        "Run the formatter before every commit",
        "Pin action versions to a SHA",
    ];
    let run = RunScope {
        project: "proj",
        run_id: "run-1",
    };
    let first = store_new_rules(&client, Some(dir.path()), &run, &rules).await;
    let resumed = store_new_rules(&client, Some(dir.path()), &run, &rules).await;
    assert_eq!(first, (2, 0));
    assert_eq!(
        resumed,
        (2, 0),
        "the resumed run still reports its rules as handled"
    );
    let stored = store_calls(&server).await;
    assert_eq!(stored.len(), 2, "the resumed run must store nothing new");
    let later = RunScope {
        project: "proj",
        run_id: "run-2",
    };
    let relearned = store_new_rules(&client, Some(dir.path()), &later, &rules).await;
    assert_eq!(
        relearned,
        (2, 0),
        "a later run may store a rule that was forgotten from ICM"
    );
    assert_eq!(store_calls(&server).await.len(), 4);

    let keyword = &stored[0]["params"]["arguments"]["keywords"][0];
    assert!(
        keyword.as_str().expect("keyword").starts_with("request:"),
        "{keyword}"
    );
}

proptest! {
    /// Memory summaries recalled from ICM are arbitrary text as far as
    /// this function is concerned. No input should make the
    /// `.replace()` chain panic.
    #[test]
    fn build_prompt_never_panics(
        max_rules_per_session in 0u32..1000,
        summaries in proptest::collection::vec(".{0,50}", 0..5),
    ) {
        let _ = build_prompt(max_rules_per_session, &summaries);
    }

    /// Every placeholder the prompt template declares (`{max_rules}`,
    /// `{summaries}`) must be fully consumed by the `.replace()` chain —
    /// none should survive into the built prompt.
    #[test]
    fn build_prompt_consumes_all_declared_placeholders(
        max_rules_per_session in 0u32..1000,
        junk in "[^{}]{0,10}",
    ) {
        let out = build_prompt(max_rules_per_session, &[junk]);
        for token in ["{max_rules}", "{summaries}"] {
            prop_assert!(!out.contains(token), "placeholder {token} left unconsumed in {out:?}");
        }
    }

    /// The *substituted* values must be correct, not just that the
    /// placeholders are gone (that's the "consumed" test above). The
    /// `max_rules_per_session` number must render literally, and the
    /// summaries must appear joined by the same `\n---\n` delimiter
    /// `build_prompt` uses internally (#862).
    #[test]
    fn build_prompt_substitutes_correct_values(
        max_rules_per_session in 0u32..1000,
        summaries in proptest::collection::vec(".{0,50}", 0..5),
    ) {
        let out = build_prompt(max_rules_per_session, &summaries);
        prop_assert!(
            out.contains(&max_rules_per_session.to_string()),
            "max_rules value {max_rules_per_session} missing from {out:?}"
        );
        let joined = summaries.join("\n---\n");
        prop_assert!(
            out.contains(&joined),
            "joined summaries {joined:?} missing from {out:?}"
        );
    }
}

mod phases;
