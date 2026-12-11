//! Tests of the checkpoint phases of a consolidation run (#2396).

use super::*;

// -- checkpoint phases (#2396) --

fn cc() -> crate::config::ConsolidationConfig {
    crate::config::ConsolidationConfig {
        enabled: true,
        backend: crate::config::ConsolidationBackend::default(),
        max_rules_per_session: 5,
    }
}

fn summarized_checkpoint(dir: &std::path::Path) -> std::path::PathBuf {
    use crate::hook_run::checkpoint::{Checkpoint, JobKind, write};
    let mut cp = Checkpoint::new(
        JobKind::Consolidation,
        serde_json::json!({ "cwd": "/p" }),
        None,
    );
    cp.phase = "summarized".into();
    cp.inputs["summary"] = serde_json::json!("- Run the formatter before every commit");
    write(dir, &cp).expect("write").expect("path")
}

async fn mount_icm(server: &wiremock::MockServer, store_ok: bool) {
    use wiremock::matchers::{body_string_contains, method};
    use wiremock::{Mock, ResponseTemplate};
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body("[]")))
        .mount(server)
        .await;
    if !store_ok {
        Mock::given(method("POST"))
            .and(body_string_contains("icm_memory_store"))
            .respond_with(ResponseTemplate::new(500))
            .with_priority(1)
            .mount(server)
            .await;
    }
}

#[test]
fn the_summary_counts_failed_rules_only_when_some_failed() {
    let ok = summary(9, 2, "Claude", (1, 1, 0));
    assert_eq!(
        ok,
        "consolidation: distilled 9 memory records into 2 semantic rule(s) (backend: \
         \"Claude\", rules stored: 1, duplicates skipped: 1)"
    );
    let failed = summary(9, 3, "Claude", (1, 1, 1));
    assert!(
        failed.ends_with("duplicates skipped: 1, failed: 1, tried again on the next run; the notices name each cause)"),
        "{failed}"
    );
}

#[tokio::test]
async fn distill_asks_for_json_and_stops_fail_soft_on_a_text_reply() {
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    let server = wiremock::MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body("--- a ---\n")))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let Distilled::Stop { msg, settled } = distill(&cc(), &client, "proj", None).await else {
        unreachable!("a text reply must stop the run");
    };
    assert!(!settled, "an unreadable reply is retried on a later run");
    assert!(msg.contains("recall reply unreadable"), "{msg}");
    assert!(msg.contains("Fix: upgrade icm to 0.11.5 or later"), "{msg}");
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("could not read the reply of the memory server"),
        "the agent is told: {notices}"
    );
    // #4233: the error chain stays in the log.
    assert!(
        !notices.contains("invalid type"),
        "no error text: {notices}"
    );
    let asked = server.received_requests().await.expect("recorded");
    assert!(
        asked
            .iter()
            .any(|r| String::from_utf8_lossy(&r.body).contains(r#""format":"json""#)),
        "the recall must ask for JSON"
    );
}

/// #4237: a recall that fails gives a fixed notice, and the error text stays in the log line.
#[tokio::test]
async fn a_failed_recall_gives_a_notice_with_no_error_text() {
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    let server = wiremock::MockServer::start().await;
    let error = serde_json::json!({"jsonrpc":"2.0","id":1,
        "error":{"code":-32000,"message":"cause-4237-recall"}});
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(error))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let Distilled::Stop { msg, settled } = distill(&cc(), &client, "proj", None).await else {
        unreachable!("a failed recall must stop the run");
    };
    assert!(!settled);
    assert!(
        msg.contains("cause-4237-recall"),
        "the log line keeps it: {msg}"
    );
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("could not recall the memories from the memory server"),
        "the agent is told: {notices}"
    );
    assert!(
        !notices.contains("cause-4237-recall"),
        "no error text: {notices}"
    );
}

/// #4237: a model call that fails gives a fixed notice, and the error text stays in the log.
/// The call fails at the missing key, so the test skips when the key is set.
#[tokio::test]
async fn a_failed_model_call_gives_a_notice_with_no_error_text() {
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    if std::env::var_os("ANTHROPIC_API_KEY").is_some() {
        return;
    }
    let records: Vec<serde_json::Value> = (0..MIN_RECORDS + 1)
        .map(|n| {
            serde_json::json!({"id": format!("r{n}"), "topic": "t",
                "summary": format!("rule {n}"), "importance": "high"})
        })
        .collect();
    let reply = serde_json::to_string(&records).expect("json");
    let server = wiremock::MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body(&reply)))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let mut config = cc();
    config.backend = crate::config::ConsolidationBackend::AnthropicApi;
    let Distilled::Stop { msg, settled } = distill(&config, &client, "proj", None).await else {
        unreachable!("a failed model call must stop the run");
    };
    assert!(!settled);
    assert!(msg.contains("ANTHROPIC_API_KEY is not set"), "{msg}");
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("could not get a reply from the model"),
        "the agent is told: {notices}"
    );
    assert!(
        !notices.contains("ANTHROPIC_API_KEY is not set"),
        "no error text: {notices}"
    );
}

async fn recalls_of_fifty(server: &wiremock::MockServer) -> usize {
    server
        .received_requests()
        .await
        .expect("recorded")
        .iter()
        .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .filter(|b| {
            b["params"]["name"] == "icm_memory_recall"
                && b["params"]["arguments"]["limit"] == 50
                && b["params"]["arguments"]["max_tokens"] == 32_000
        })
        .count()
}

#[tokio::test]
async fn a_resume_after_the_model_step_skips_recall_and_the_model_and_settles() {
    let server = wiremock::MockServer::start().await;
    mount_icm(&server, true).await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let dir = tempfile::tempdir().expect("tempdir");
    let file = summarized_checkpoint(dir.path());
    let msg = run(&cc(), &client, "proj", Some(dir.path()), Some(&file))
        .await
        .expect("run");
    assert!(msg.contains("1 semantic rule"), "{msg}");
    assert_eq!(
        recalls_of_fifty(&server).await,
        0,
        "a resume must not recall again"
    );
    assert_eq!(store_calls(&server).await.len(), 1);
    assert!(
        !file.exists(),
        "every rule is handled, so the checkpoint goes"
    );
}

#[tokio::test]
async fn a_failed_store_keeps_the_checkpoint_at_summarized_with_its_summary() {
    let _turn = STORE_NOTICE_TURN.lock().await;
    let server = wiremock::MockServer::start().await;
    mount_icm(&server, false).await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).expect("client");
    let dir = tempfile::tempdir().expect("tempdir");
    let file = summarized_checkpoint(dir.path());
    run(&cc(), &client, "proj", Some(dir.path()), Some(&file))
        .await
        .expect("run");
    let kept = crate::hook_run::checkpoint::load(&file).expect("kept");
    assert_eq!(kept.phase, "summarized");
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("llmenv: consolidation"),
        "the agent is told: {notices}"
    );
    assert!(
        kept.inputs["summary"]
            .as_str()
            .expect("summary")
            .contains("formatter")
    );
}
