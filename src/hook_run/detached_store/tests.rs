#[cfg(unix)]
#[test]
fn an_unreadable_checkpoint_survives_an_unparseable_payload() {
    // A checkpoint that cannot be read may succeed on a retry, so its file must stay (#2779).
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cp.json");
    std::os::unix::fs::symlink(&path, &path).unwrap();
    let result = run_icm_store_with("{not json", Some(&path), |_| Ok(()));
    assert!(result.is_err());
    assert!(
        std::fs::symlink_metadata(&path).is_ok(),
        "the checkpoint must not be deleted"
    );
}

use super::*;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn ok_body() -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,
        "result":{"content":[{"type":"text","text":"stored"}]}})
}

fn payload(id: &str) -> serde_json::Value {
    serde_json::json!({
        "content": "c", "topic": "web-fetch", "importance": "low",
        REQUEST_ID_FIELD: id, REQUEST_KEY_FIELD: "sess-1",
    })
}

async fn calls(server: &MockServer) -> Vec<serde_json::Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter_map(|r| serde_json::from_slice(&r.body).ok())
        .filter(|b: &serde_json::Value| b["method"] == "tools/call")
        .collect()
}

#[test]
fn a_truncated_payload_runs_the_job_from_its_checkpoint_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let inputs = serde_json::json!({ "content": "c" });
    let cp = checkpoint::Checkpoint::new(checkpoint::JobKind::IcmStore, inputs.clone(), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    run_icm_store_with("{\"content\": \"", Some(&file), |args| {
        assert_eq!(args, inputs);
        Ok(())
    })
    .unwrap();
    assert!(!file.exists(), "success deletes the file");
}

#[test]
fn a_payload_that_does_not_parse_and_has_no_checkpoint_is_an_error() {
    let err = run_icm_store_with("not json", None, |_| Ok(())).unwrap_err();
    assert!(err.to_string().contains("expected"), "{err}");
}

/// #4040: a respawn that finds the lock held stops, and the first job settles the checkpoint.
#[test]
fn a_second_store_job_on_one_checkpoint_stops_while_the_first_runs() {
    use crate::hook_run::job_lock;
    let dir = tempfile::tempdir().unwrap();
    let cp =
        checkpoint::Checkpoint::new(checkpoint::JobKind::IcmStore, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let _holder = job_lock::take(&job_lock::beside(&file), checkpoint::JobKind::IcmStore)
        .unwrap()
        .unwrap();

    // The payload does not parse, so a job that did not stop would fail or delete the file.
    run_icm_store("not json", Some(&file)).unwrap();

    assert!(file.exists(), "a stopped job leaves the checkpoint");
}

#[test]
fn a_failed_store_keeps_its_checkpoint_and_a_successful_one_deletes_it() {
    let dir = tempfile::tempdir().unwrap();
    let cp =
        checkpoint::Checkpoint::new(checkpoint::JobKind::IcmStore, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    run_icm_store_with("{}", Some(&file), |_| anyhow::bail!("backend down")).unwrap_err();
    assert!(
        file.exists(),
        "a failure a later run may fix keeps the file"
    );
    run_icm_store_with("{}", Some(&file), |_| Ok(())).unwrap();
    assert!(!file.exists(), "success deletes the file");
}

// #4338: a server that is slower than the call timeout opens the write breaker, and the next
// store makes no call.
#[tokio::test]
async fn slow_stores_open_the_write_breaker_and_the_next_store_makes_no_call() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(ok_body())
                .set_delay(Duration::from_millis(400)),
        )
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_millis(50)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for n in 0..3 {
        let err = store_once(&client, Some(dir.path()), payload(&format!("slow-{n}")))
            .await
            .unwrap_err();
        assert!(
            crate::hook_run::recall_breaker::write::is_server_slow(&err),
            "{err:#}"
        );
    }
    // The client timeout is shorter than the handshake delay, so each slow store sent one
    // request.
    let before = server.received_requests().await.unwrap().len();
    assert_eq!(before, 3);
    let err = store_once(&client, Some(dir.path()), payload("after"))
        .await
        .unwrap_err();
    assert!(
        err.is::<crate::hook_run::recall_breaker::Skipped>(),
        "{err:#}"
    );
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        before,
        "an open breaker makes no request"
    );
}

// #4338: a resume counts an attempt before it starts the job. A job that stops on a slow
// server or an open breaker gives that attempt back, so an outage does not use up the job.
#[test]
fn a_job_that_stops_on_a_slow_server_gives_back_its_resume_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let mut cp =
        checkpoint::Checkpoint::new(checkpoint::JobKind::IcmStore, serde_json::json!({}), None);
    cp.attempts = 2;
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let attempts = |file: &Path| {
        checkpoint::list(dir.path())
            .into_iter()
            .find_map(|e| match e {
                checkpoint::Entry::Ready(p, c) if p == file => Some(c.attempts),
                _ => None,
            })
    };

    run_icm_store_with("{}", Some(&file), |_| {
        Err(anyhow::Error::new(crate::hook_run::recall_breaker::Skipped))
    })
    .unwrap_err();
    assert_eq!(attempts(&file), Some(1), "a skip gives the attempt back");

    run_icm_store_with("{}", Some(&file), |_| anyhow::bail!("HTTP 400")).unwrap_err();
    assert_eq!(
        attempts(&file),
        Some(1),
        "a plain failure keeps the attempt it had"
    );
}

#[test]
fn a_first_run_that_stops_on_a_slow_server_keeps_attempt_one() {
    let dir = tempfile::tempdir().unwrap();
    let cp =
        checkpoint::Checkpoint::new(checkpoint::JobKind::IcmStore, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    run_icm_store_with("{}", Some(&file), |_| {
        Err(anyhow::Error::new(crate::hook_run::recall_breaker::Skipped))
    })
    .unwrap_err();
    let attempts = checkpoint::list(dir.path())
        .into_iter()
        .find_map(|e| match e {
            checkpoint::Entry::Ready(p, c) if p == file => Some(c.attempts),
            _ => None,
        });
    assert_eq!(
        attempts,
        Some(1),
        "no resume counted attempt 1, so none is given back"
    );
}

#[tokio::test]
async fn the_same_payload_stores_once_and_carries_the_request_keyword() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    store_once(&client, Some(dir.path()), payload("abc"))
        .await
        .unwrap();
    store_once(&client, Some(dir.path()), payload("abc"))
        .await
        .unwrap();
    let sent = calls(&server).await;
    assert_eq!(sent.len(), 1, "the second run must make no call");
    let args = &sent[0]["params"]["arguments"];
    assert_eq!(args["keywords"], serde_json::json!(["request:abc"]));
    assert!(
        args.get(REQUEST_ID_FIELD).is_none(),
        "internal fields never reach ICM"
    );
    assert!(args.get(REQUEST_KEY_FIELD).is_none());
}

#[tokio::test]
async fn a_failed_call_records_nothing_and_is_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(wiremock::matchers::body_string_contains("tools/call"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    assert!(
        store_once(&client, Some(dir.path()), payload("abc"))
            .await
            .is_err()
    );
    assert!(
        store_once(&client, Some(dir.path()), payload("abc"))
            .await
            .is_err()
    );
    assert_eq!(
        calls(&server).await.len(),
        2,
        "a failure must not mark the id as stored"
    );
}

#[tokio::test]
async fn a_payload_without_an_id_is_stored_every_time() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let old = serde_json::json!({"content": "c", "topic": "web-fetch"});
    store_once(&client, Some(dir.path()), old.clone())
        .await
        .unwrap();
    store_once(&client, Some(dir.path()), old).await.unwrap();
    let sent = calls(&server).await;
    assert_eq!(sent.len(), 2);
    assert!(sent[0]["params"]["arguments"].get("keywords").is_none());
}

// #1133: this child's only report channel is its (now log-redirected)
// stderr. An `error!` survives a narrower `RUST_LOG` filter that would drop a `warn!`.
//
// The malformed-payload rejection is asserted in the same test on purpose:
// `tracing` caches a callsite's interest globally on first hit, so a
// sibling test reaching this `error!` outside any subscriber would make the
// capture order-dependent.
#[test]
fn run_icm_store_rejects_malformed_payload_json_with_a_notice() {
    let err = run_icm_store("not json", None).unwrap_err();

    assert!(err.to_string().to_lowercase().contains("expected"));
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("a memory was not stored in ICM") && notices.contains("Fix:"),
        "the failure must reach the agent as a notice: {notices}"
    );
}

fn failed_call(tool: &str, error: &str) -> serde_json::Value {
    serde_json::json!({
        "tool_name": tool,
        "error": error,
        "tool_input": {"content": "note", "topic": "t"},
        "session_id": "s1",
    })
}

#[test]
fn only_a_store_that_did_not_reach_the_server_is_saved() {
    let dir = tempfile::tempdir().unwrap();
    let store = "mcp__icm__icm_memory_store";
    for refused in [
        failed_call(store, "missing required field: content"),
        failed_call("mcp__icm__icm_memory_recall", "ECONNRESET: closed"),
        failed_call("mcp__work__icm_memory_store", "ECONNRESET: closed"),
    ] {
        save_failed_store(&refused, || Some(dir.path().into()));
    }
    assert!(checkpoint::list(dir.path()).is_empty());
    // The text that Claude Code gives for a server that is down.
    let down = "ECONNREFUSED: Unable to connect. Is the computer able to access the url?";
    save_failed_store(&failed_call(store, down), || Some(dir.path().into()));
    assert_eq!(checkpoint::list(dir.path()).len(), 1);
    let later = checkpoint::now_secs() + 3600;
    assert_eq!(
        checkpoint::resume_saved_stores(dir.path(), later, |_, _| Ok(())),
        1
    );
}

#[test]
fn the_sender_runs_a_job_that_failed_one_time_an_hour_at_most() {
    let dir = tempfile::tempdir().unwrap();
    let args = serde_json::json!({ RAW_ARGS_FIELD: {"content": "note"} });
    let job = checkpoint::Checkpoint::new(checkpoint::JobKind::IcmStore, args, None);
    checkpoint::write(dir.path(), &job).unwrap();
    let run = |after: u64| {
        let now = checkpoint::now_secs() + after;
        checkpoint::resume_saved_stores(dir.path(), now, |_, _| Ok(()))
    };
    assert_eq!(run(600), 0);
    assert_eq!(run(7200), 1);
}

#[tokio::test]
async fn a_saved_store_goes_to_icm_with_the_arguments_of_the_agent() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let args = serde_json::json!({"content": "note", "topic": "t"});
    let job = serde_json::json!({ RAW_ARGS_FIELD: args });
    store_once(&client, None, job).await.unwrap();
    let sent = calls(&server).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["params"]["arguments"], args);
}
