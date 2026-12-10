#![expect(clippy::expect_used, reason = "test code")]
//! Edge cases of the dry run that the review found: missing metadata, bad input, diagnostics.

use serde_json::{Value, json};

use super::tests::{THREE, api_backend, config, mock_api, reply_body, run_lines};
use super::*;

#[tokio::test]
async fn an_api_response_with_no_stop_reason_is_an_error_row() {
    let body = json!({
        "model": "claude-test-1",
        "content": [{ "type": "text", "text": "- a rule" }]
    });
    let server = mock_api(body).await;
    let (tally, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    assert!(tally.is_err(), "no case could run");
    assert_eq!(rows[0]["status"], "error");
    let error = rows[0]["error"].as_str().expect("error text");
    assert!(error.contains("stop_reason"), "{error}");
    assert_eq!(rows[0]["rules"], json!([]));
}

#[tokio::test]
async fn token_counts_the_backend_omits_are_null_not_zero() {
    let mut body = reply_body("end_turn", "- r");
    body["usage"] = json!({ "input_tokens": 4 });
    let server = mock_api(body).await;
    let (_, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    assert_eq!(rows[0]["usage"]["input_tokens"], 4);
    assert_eq!(rows[0]["usage"]["output_tokens"], Value::Null);
    assert_eq!(rows[0]["usage"]["cache_read_input_tokens"], Value::Null);
    assert_eq!(rows[0]["usage"]["cache_creation_input_tokens"], Value::Null);
}

#[tokio::test]
async fn a_usage_value_that_is_not_an_object_is_null() {
    let mut body = reply_body("end_turn", "- r");
    body["usage"] = json!(5);
    let server = mock_api(body).await;
    let (_, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    assert_eq!(rows[0]["usage"], Value::Null);
}

#[test]
fn the_cli_model_is_the_one_with_the_most_output() {
    let stdout = json!({
        "is_error": false,
        "result": "- r",
        "modelUsage": {
            "claude-haiku-helper": { "outputTokens": 3 },
            "claude-sonnet-main": { "outputTokens": 900 },
            "claude-other": { "outputTokens": 40 }
        }
    })
    .to_string();
    let reply = reply_from_cli(&stdout).expect("a success result");
    assert_eq!(reply.model.as_deref(), Some("claude-sonnet-main"));
}

#[test]
fn parse_case_refuses_an_empty_id_and_a_blank_summary() {
    let empty_id = parse_case(r#"{"id":"  ","summaries":["a","b","c"]}"#).expect_err("empty id");
    assert!(
        empty_id.message.contains("id is empty"),
        "{}",
        empty_id.message
    );
    let blank = parse_case(r#"{"id":"x","summaries":["a","","c"]}"#).expect_err("blank summary");
    assert!(blank.message.contains("blank summary"), "{}", blank.message);
    assert_eq!(blank.id.as_deref(), Some("x"));
}

#[tokio::test]
async fn a_byte_order_mark_does_not_break_the_first_line() {
    let server = mock_api(reply_body("end_turn", "- r")).await;
    let input = format!("\u{feff}{THREE}\n");
    let (tally, rows) = run_lines(10, &input, api_backend(&server.uri())).await;
    tally.expect("the case ran");
    assert_eq!(rows[0]["status"], "ok");
}

#[tokio::test]
async fn a_repeated_id_is_reported_and_both_cases_run() {
    let server = mock_api(reply_body("end_turn", "- r")).await;
    let input = format!("{THREE}\n{THREE}\n");
    let (tally, rows) = run_lines(10, &input, api_backend(&server.uri())).await;
    let tally = tally.expect("both cases ran");
    assert_eq!(rows.len(), 2);
    assert_eq!(tally.ran, 2);
    assert!(
        tally
            .issues
            .iter()
            .any(|i| i.contains("line 2") && i.contains("repeats")),
        "{:?}",
        tally.issues
    );
}

#[tokio::test]
async fn a_cut_or_refused_reply_is_a_diagnostic_but_still_ran() {
    let server = mock_api(reply_body("max_tokens", "- cut")).await;
    let (tally, _) = run_lines(10, THREE, api_backend(&server.uri())).await;
    let tally = tally.expect("a cut reply still ran");
    assert_eq!(tally.ran, 1);
    assert!(tally.issues[0].contains("max_tokens"), "{:?}", tally.issues);

    let server = mock_api(reply_body("refusal", "")).await;
    let (tally, _) = run_lines(10, THREE, api_backend(&server.uri())).await;
    let tally = tally.expect("a refused reply still ran");
    assert!(tally.issues[0].contains("refused"), "{:?}", tally.issues);
}

#[tokio::test]
async fn an_ok_reply_with_text_and_no_bullets_is_a_diagnostic() {
    let server = mock_api(reply_body("end_turn", "No rules emerge today.")).await;
    let (tally, rows) = run_lines(10, THREE, api_backend(&server.uri())).await;
    let tally = tally.expect("the case ran");
    assert_eq!(rows[0]["status"], "ok");
    assert!(
        tally.issues[0].contains("rule bullets"),
        "{:?}",
        tally.issues
    );
}

#[tokio::test]
async fn an_ok_reply_with_no_text_is_not_a_diagnostic() {
    let server = mock_api(reply_body("end_turn", "")).await;
    let (tally, _) = run_lines(10, THREE, api_backend(&server.uri())).await;
    assert!(tally.expect("the case ran").issues.is_empty());
}

struct BrokenPipe;

impl std::io::Write for BrokenPipe {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_write_failure_names_the_case() {
    let server = mock_api(reply_body("end_turn", "- r")).await;
    let err = run_with(
        &config(10),
        THREE,
        api_backend(&server.uri()),
        &mut BrokenPipe,
    )
    .await
    .expect_err("the output is closed");
    assert!(format!("{err:#}").contains("case c1"), "{err:#}");
}

#[tokio::test]
async fn a_run_where_every_case_fails_names_the_first_errors() {
    let backend = Backend::Api(Err("ANTHROPIC_API_KEY is not set".to_string()));
    let (tally, _) = run_lines(10, THREE, backend).await;
    let message = tally.expect_err("no case could run").to_string();
    assert!(message.contains("ANTHROPIC_API_KEY"), "{message}");
}
