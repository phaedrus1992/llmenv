#![expect(clippy::expect_used, reason = "test code")]

use serde_json::{Value, json};

use super::*;

pub(super) const THREE: &str = r#"{"id":"c1","summaries":["a","b","c"]}"#;

pub(super) fn config(max_rules: u32) -> crate::config::ConsolidationConfig {
    crate::config::ConsolidationConfig {
        enabled: false,
        backend: crate::config::ConsolidationBackend::AnthropicApi,
        max_rules_per_session: max_rules,
    }
}

pub(super) fn api_backend(url: &str) -> Backend {
    Backend::Api(Ok(ApiEndpoint {
        url: url.to_string(),
        key: "sk-test".to_string(),
        model: "claude-test-1".to_string(),
    }))
}

pub(super) fn reply_body(stop: &str, text: &str) -> Value {
    json!({
        "model": "claude-test-1",
        "stop_reason": stop,
        "content": [{ "type": "text", "text": text }],
        "usage": {
            "input_tokens": 11,
            "output_tokens": 7,
            "cache_read_input_tokens": 3,
            "cache_creation_input_tokens": 2
        }
    })
}

pub(super) async fn mock_api(body: Value) -> wiremock::MockServer {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;
    server
}

pub(super) async fn run_lines(
    max_rules: u32,
    input: &str,
    backend: Backend,
) -> (anyhow::Result<Tally>, Vec<Value>) {
    let mut out = Vec::new();
    let tally = run_with(&config(max_rules), input, backend, &mut out).await;
    let rows = String::from_utf8(out)
        .expect("utf8 output")
        .lines()
        .map(|l| serde_json::from_str(l).expect("each output line is JSON"))
        .collect();
    (tally, rows)
}

#[test]
fn parse_case_reads_id_and_summaries() {
    let case = parse_case(THREE).expect("valid case");
    assert_eq!(case.id, "c1");
    assert_eq!(case.summaries, ["a", "b", "c"]);
}

#[test]
fn parse_case_refuses_fewer_than_min_records() {
    let err = parse_case(r#"{"id":"short","summaries":["a","b"]}"#).expect_err("two is too few");
    assert_eq!(err.id.as_deref(), Some("short"));
    assert!(err.message.contains("2 summaries"), "{}", err.message);
    assert!(
        err.message.contains(&MIN_RECORDS.to_string()),
        "{}",
        err.message
    );
}

#[test]
fn parse_case_accepts_exactly_min_records() {
    assert!(parse_case(THREE).is_ok());
}

#[test]
fn parse_case_refuses_malformed_json_and_missing_fields() {
    assert!(parse_case("not json").is_err());
    assert!(parse_case(r#"{"id":"x"}"#).is_err());
    assert!(parse_case(r#"{"summaries":["a","b","c"]}"#).is_err());
    assert!(parse_case(r#"{"id":"x","summaries":"abc"}"#).is_err());
}

#[test]
fn status_maps_each_stop_reason() {
    assert_eq!(status_for(Some("end_turn")), Status::Ok);
    assert_eq!(status_for(Some("stop_sequence")), Status::Ok);
    assert_eq!(status_for(Some("max_tokens")), Status::Truncated);
    assert_eq!(status_for(Some("refusal")), Status::Refused);
    assert_eq!(status_for(Some("pause_turn")), Status::Error);
    assert_eq!(status_for(None), Status::Ok);
}

#[test]
fn cli_reply_reads_result_model_stop_reason_and_usage() {
    let stdout = json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "- one rule",
        "stop_reason": "end_turn",
        "usage": {
            "input_tokens": 2,
            "output_tokens": 5,
            "cache_read_input_tokens": 649,
            "cache_creation_input_tokens": 22829
        },
        "modelUsage": { "claude-sonnet-5-5": { "inputTokens": 2 } }
    })
    .to_string();
    let reply = reply_from_cli(&stdout).expect("a success result");
    assert_eq!(reply.text, "- one rule");
    assert_eq!(reply.model.as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(reply.stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(
        reply.usage,
        Some(Usage {
            input_tokens: Some(2),
            output_tokens: Some(5),
            cache_read_input_tokens: Some(649),
            cache_creation_input_tokens: Some(22829),
        })
    );
}

#[test]
fn cli_reply_leaves_missing_metadata_null() {
    let reply = reply_from_cli(r#"{"is_error":false,"result":"- r"}"#).expect("result only");
    assert_eq!(reply.model, None);
    assert_eq!(reply.stop_reason, None);
    assert_eq!(reply.usage, None);
}

#[test]
fn cli_reply_refuses_an_error_result_and_bad_json() {
    let err = reply_from_cli(r#"{"is_error":true,"result":"credit balance too low"}"#)
        .expect_err("an error result fails");
    assert!(err.to_string().contains("credit balance too low"), "{err}");
    assert!(reply_from_cli("plain text, not JSON").is_err());
    assert!(reply_from_cli(r#"{"is_error":false}"#).is_err());
}

#[tokio::test]
async fn api_case_reports_rules_model_usage_and_status() {
    let server = mock_api(reply_body("end_turn", "- first\n- second")).await;
    let (tally, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    tally.expect("one case ran");
    let row = &rows[0];
    assert_eq!(row["id"], "c1");
    assert_eq!(row["rules"], json!(["first", "second"]));
    assert_eq!(row["raw_reply"], "- first\n- second");
    assert_eq!(row["backend"], "anthropic-api");
    assert_eq!(row["model"], "claude-test-1");
    assert_eq!(row["stop_reason"], "end_turn");
    assert_eq!(row["usage"]["input_tokens"], 11);
    assert_eq!(row["usage"]["output_tokens"], 7);
    assert_eq!(row["usage"]["cache_read_input_tokens"], 3);
    assert_eq!(row["usage"]["cache_creation_input_tokens"], 2);
    assert_eq!(row["status"], "ok");
    assert_eq!(row["error"], Value::Null);
    assert!(row["latency_s"].as_f64().expect("latency is a number") >= 0.0);
}

#[tokio::test]
async fn api_case_caps_rules_at_max_rules() {
    let server = mock_api(reply_body("end_turn", "- a\n- b\n- c")).await;
    let (_, rows) = run_lines(2, THREE, api_backend(&server.uri())).await;
    assert_eq!(rows[0]["rules"], json!(["a", "b"]));
}

#[tokio::test]
async fn api_max_tokens_stop_is_truncated_and_keeps_the_reply() {
    let server = mock_api(reply_body("max_tokens", "- cut off")).await;
    let (tally, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    tally.expect("a truncated case still ran");
    assert_eq!(rows[0]["status"], "truncated");
    assert_eq!(rows[0]["raw_reply"], "- cut off");
    assert_eq!(rows[0]["stop_reason"], "max_tokens");
}

#[tokio::test]
async fn api_refusal_stop_is_refused() {
    let server = mock_api(reply_body("refusal", "")).await;
    let (tally, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    tally.expect("a refused case still ran");
    assert_eq!(rows[0]["status"], "refused");
    assert_eq!(rows[0]["rules"], json!([]));
}

#[tokio::test]
async fn api_http_error_is_an_error_row_with_null_metadata() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(500).set_body_string("overloaded"))
        .mount(&server)
        .await;
    let (tally, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    assert!(tally.is_err(), "no case could run");
    assert_eq!(rows[0]["status"], "error");
    assert!(
        rows[0]["error"]
            .as_str()
            .expect("error text")
            .contains("500")
    );
    assert_eq!(rows[0]["model"], Value::Null);
    assert_eq!(rows[0]["stop_reason"], Value::Null);
    assert_eq!(rows[0]["usage"], Value::Null);
    assert_eq!(rows[0]["raw_reply"], Value::Null);
}

#[tokio::test]
async fn a_failed_case_does_not_stop_the_run() {
    let server = mock_api(reply_body("end_turn", "- r")).await;
    let input = format!(
        "{}\n{}\n{}\n",
        r#"{"id":"short","summaries":["a"]}"#, "not json", THREE
    );
    let (tally, rows) = run_lines(10, &input, api_backend(&server.uri())).await;
    assert_eq!(tally.expect("one case ran").ran, 1);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["status"], "error");
    assert_eq!(rows[0]["id"], "short");
    assert_eq!(rows[1]["status"], "error");
    assert_eq!(rows[1]["id"], Value::Null);
    assert!(
        rows[1]["error"]
            .as_str()
            .expect("error text")
            .contains("line 2")
    );
    assert_eq!(rows[2]["status"], "ok");
    let received = server.received_requests().await.expect("requests recorded");
    assert_eq!(received.len(), 1, "only the valid case calls the backend");
}

#[tokio::test]
async fn blank_lines_are_skipped() {
    let server = mock_api(reply_body("end_turn", "- r")).await;
    let input = format!("\n{THREE}\n\n");
    let (_, rows) = run_lines(10, &input, api_backend(&server.uri())).await;
    assert_eq!(rows.len(), 1);
}

#[tokio::test]
async fn empty_input_is_an_error() {
    let (tally, rows) = run_lines(10, "\n", Backend::Cli).await;
    let err = tally.expect_err("no cases").to_string();
    assert!(err.contains("no cases"), "{err}");
    assert!(rows.is_empty());
}

#[tokio::test]
async fn a_backend_setup_error_fails_every_case_and_the_run() {
    let backend = Backend::Api(Err("ANTHROPIC_API_KEY is not set".to_string()));
    let (tally, rows) = run_lines(10, THREE, backend).await;
    assert!(tally.is_err());
    assert_eq!(rows[0]["status"], "error");
    assert!(
        rows[0]["error"]
            .as_str()
            .expect("error text")
            .contains("ANTHROPIC_API_KEY")
    );
}

#[tokio::test]
async fn the_request_carries_the_built_prompt() {
    let server = mock_api(reply_body("end_turn", "")).await;
    let (_, _) = run_lines(7, THREE, api_backend(&server.uri())).await;
    let received = server.received_requests().await.expect("requests recorded");
    let body: Value = serde_json::from_slice(&received[0].body).expect("JSON body");
    assert_eq!(body["model"], "claude-test-1");
    let prompt = body["messages"][0]["content"]
        .as_str()
        .expect("prompt text");
    assert_eq!(
        prompt,
        build_prompt(7, &["a".into(), "b".into(), "c".into()])
    );
}
