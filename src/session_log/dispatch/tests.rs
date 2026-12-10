use super::*;
use crate::session_log::event::{EventKind, EventScope, SessionLogEvent};
use std::time::Duration;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn text_result(text: &str) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,
        "result":{"content":[{"type":"text","text":text}]}})
}

#[tokio::test]
async fn start_session_parses_returned_id() {
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result("sess-42")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let id = start_session(
        &client,
        "claude_code",
        Some("llmenv"),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    assert_eq!(id, "sess-42");
}

#[tokio::test]
async fn start_session_extracts_session_id_from_json_object() {
    // ICM returns `{"session_id":"..."}`, not a bare ULID.
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result(
            r#"{"session_id":"01KXE1FNZCF1A0EAHK5X207RBW"}"#,
        )))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let id = start_session(
        &client,
        "claude_code",
        Some("llmenv"),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    assert_eq!(id, "01KXE1FNZCF1A0EAHK5X207RBW");
}

#[test]
fn a_bare_id_keeps_only_its_first_line() {
    assert_eq!(
        session_id_from_reply("sess-42\n[ICM: 10 tool calls since last store.]").unwrap(),
        "sess-42"
    );
    assert_eq!(session_id_from_reply("12345").unwrap(), "12345");
    // ICM's create-session text is `ok:<ulid>`. The status prefix is not part of the id (#4304).
    assert_eq!(
        session_id_from_reply("ok:01M8ZTMTZ3BK42RQH3AGX8G1CH").unwrap(),
        "01M8ZTMTZ3BK42RQH3AGX8G1CH"
    );
    assert_eq!(session_id_from_reply("").unwrap(), "");
}

#[test]
fn a_json_object_with_no_session_id_names_the_reply() {
    let err = session_id_from_reply(r#"{"id":"x"}"#).unwrap_err();
    assert!(err.to_string().contains("no `session_id` string"), "{err}");
    let err = session_id_from_reply(r#"{"session_id":42}"#).unwrap_err();
    assert!(err.to_string().contains("no `session_id` string"), "{err}");
}

#[tokio::test]
async fn start_session_accepts_a_reply_with_a_hint_line() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result(
            "{\"session_id\":\"01M7JV17C1MPXQ7DHRX184B2QD\"}\n[ICM: 550 tool calls since last store.]",
        )))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let id = start_session(
        &client,
        "claude_code",
        Some("llmenv"),
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    assert_eq!(id, "01M7JV17C1MPXQ7DHRX184B2QD");
}

#[test]
fn a_damaged_json_reply_is_an_error_and_not_an_id() {
    for reply in [r#"{"session_id":"01KXE"#, r#"["01KXE"]"#, "{"] {
        let err = session_id_from_reply(reply).unwrap_err();
        assert!(
            err.to_string().contains("not a JSON object"),
            "{reply}: {err}"
        );
    }
}

proptest::proptest! {
    /// A reply that does not start like JSON is a bare id: its trimmed first line.
    #[test]
    fn a_bare_reply_gives_its_first_line(
        first in "[0-9A-Za-z_-][ -~]{0,30}",
        tail in "(\\n[ -~]{0,40}){0,3}",
    ) {
        // The `ok:` status has its own properties below.
        proptest::prop_assume!(!first.starts_with("ok:"));
        let reply = format!("{first}{tail}");
        proptest::prop_assert_eq!(
            session_id_from_reply(&reply).unwrap(),
            first.trim().to_owned()
        );
    }

    /// The `ok:` status before a plain id is not part of the id, and only one is removed (#4304).
    #[test]
    fn the_ok_status_is_removed_once(id in "[0-9A-Za-z]{1,26}") {
        proptest::prop_assert_eq!(
            session_id_from_reply(&format!("ok:{id}")).unwrap(),
            id.clone()
        );
        proptest::prop_assert_eq!(
            session_id_from_reply(&format!("ok:ok:{id}")).unwrap(),
            format!("ok:{id}")
        );
    }

    /// The `ok:` status before a JSON object reaches the JSON check without it (#4304).
    #[test]
    fn the_ok_status_before_an_object_is_removed(id in "[0-9A-Z]{8,26}") {
        let reply = format!("ok:{{\"session_id\":\"{id}\"}}");
        proptest::prop_assert_eq!(session_id_from_reply(&reply).unwrap(), id);
    }

    /// An object with no string `session_id` is an error, whatever its other keys hold.
    #[test]
    fn an_object_without_a_string_id_is_an_error(
        key in "[a-z]{1,8}",
        number in 0u32..1000,
    ) {
        proptest::prop_assume!(key != "session_id");
        let reply = serde_json::json!({ key: number, "session_id": number }).to_string();
        proptest::prop_assert!(session_id_from_reply(&reply).is_err());
    }

    /// Whatever text follows the JSON object, the id is the one in the object.
    #[test]
    fn text_after_the_object_never_changes_the_id(
        id in "[0-9A-Z]{8,26}",
        tail in "(\\n[^\\x00]{0,60})?",
    ) {
        let reply = format!("{{\"session_id\":\"{id}\"}}{tail}");
        proptest::prop_assert_eq!(session_id_from_reply(&reply).unwrap(), id);
    }
}

#[tokio::test]
async fn start_session_rejects_id_with_whitespace() {
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result("sess 42")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let err = start_session(
        &client,
        "claude_code",
        Some("llmenv"),
        &serde_json::json!({}),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("malformed session id"));
}

#[tokio::test]
async fn start_session_rejects_id_with_control_character() {
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result("sess\x0042")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let err = start_session(
        &client,
        "claude_code",
        Some("llmenv"),
        &serde_json::json!({}),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("malformed session id"));
}

#[tokio::test]
async fn start_session_rejects_non_ascii_id() {
    // Zero-width space (U+200B): not caught by is_whitespace()/is_control(),
    // but is_ascii() rejects it.
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result("sess\u{200B}42")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let err = start_session(
        &client,
        "claude_code",
        Some("llmenv"),
        &serde_json::json!({}),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("malformed session id"));
}

#[tokio::test]
async fn record_posts_without_error() {
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result("ok")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let ev = SessionLogEvent {
        ts: "t".into(),
        kind: EventKind::Prompt,
        scope: EventScope::AgentSession,
        role: "user".into(),
        tool_name: None,
        tokens: None,
        level: None,
        content: "hi".into(),
        fields: serde_json::json!({}),
        trace_fields: None,
    };
    record(&client, "sess-42", &ev).await.unwrap();
}

#[tokio::test]
async fn verify_session_succeeds_when_icm_returns_the_session() {
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(text_result("[]")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    assert_eq!(
        verify_session(&client, "sess-42").await.unwrap(),
        Liveness::Live
    );
}

/// ICM reports a tool failure as a successful reply with `isError: true`.
fn tool_error(text: &str) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,
        "result":{"isError":true,"content":[{"type":"text","text":text}]}})
}

async fn verify_with_tool_error(text: &str, session_id: &str) -> anyhow::Result<Liveness> {
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tool_error(text)))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    verify_session(&client, session_id).await
}

#[tokio::test]
async fn verify_session_reports_gone_for_the_text_icm_really_sends() {
    // icm-mcp tool_transcript_show: format!("session {session_id} not found")
    let got = verify_with_tool_error("session stale-session not found", "stale-session").await;
    assert_eq!(got.unwrap(), Liveness::Gone);
}

#[tokio::test]
async fn verify_session_keeps_the_link_for_any_other_tool_error() {
    let got = verify_with_tool_error("get_session failed: disk I/O error", "sess-1").await;
    assert!(got.is_err(), "another tool error must not read as gone");
}

#[tokio::test]
async fn verify_session_ignores_a_not_found_for_a_different_session() {
    let got = verify_with_tool_error("session other-id not found", "sess-1").await;
    assert!(
        got.is_err(),
        "a not-found for another id must not read as gone"
    );
}

#[tokio::test]
async fn verify_session_errors_when_icm_is_unreachable() {
    // A transport failure must not read as "gone": the caller keeps the link.
    let _guard = llmenv_util::testkit::port_guard();
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    assert!(verify_session(&client, "sess-42").await.is_err());
}

/// The two ICM tools word an unknown session differently: `icm_transcript_show` says
/// `session <id> not found`, and `icm_transcript_record` says `memory not found: session <id> does
/// not exist` (#4304).
#[test]
fn each_tool_has_its_own_text_for_an_unknown_session() {
    assert!("session abc not found".contains(&session_gone_text("abc")));
    assert!("memory not found: session abc does not exist".contains(&record_gone_text("abc")));
    assert!(!"session abc not found".contains(&record_gone_text("abc")));
    // The id is part of the text, so the error of another session does not match.
    assert!(!"memory not found: session other does not exist".contains(&record_gone_text("abc")));
}
