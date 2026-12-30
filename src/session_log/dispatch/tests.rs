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
