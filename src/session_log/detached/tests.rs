use super::*;
use crate::session_log::event::{EventKind, EventScope};

fn ev() -> SessionLogEvent {
    SessionLogEvent {
        ts: "t".into(),
        kind: EventKind::Scope,
        scope: EventScope::AgentSession,
        role: "system".into(),
        tool_name: None,
        tokens: None,
        level: None,
        content: "hi".into(),
        fields: serde_json::json!({}),
        trace_fields: None,
    }
}

#[test]
fn spawn_record_writes_a_checkpoint_and_passes_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let child = spawn_record_in(Some(dir.path()), "sess-1", &ev());
    let listed = checkpoint::list(dir.path());
    let [checkpoint::Entry::Ready(path, cp)] = &listed[..] else {
        panic!("expected one checkpoint: {listed:?}");
    };
    assert_eq!(cp.kind, JobKind::SessionLogRecord);
    assert_eq!(cp.inputs["session_id"], "sess-1");
    assert!(!cp.inputs["request_id"].as_str().unwrap().is_empty());
    let cmd = record_command("llmenv".into(), Some(path));
    let args: Vec<_> = cmd
        .get_args()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(args[..2], ["session-log-record", "--checkpoint"]);
    if let Some(mut child) = child {
        reap(&mut child, std::time::Duration::from_secs(5));
    }
}

/// A record call that failed, as `run_record_inner` builds one.
pub(super) fn failed(cause: &str) -> Failure {
    Failure {
        notice: RECORD_FAILED_NOTICE,
        error: anyhow::anyhow!(cause.to_string()),
    }
}

#[test]
fn a_failed_record_keeps_its_checkpoint_and_a_successful_one_deletes_it() {
    let dir = tempfile::tempdir().unwrap();
    let cp = checkpoint::Checkpoint::new(JobKind::SessionLogRecord, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let json = serde_json::to_string(&payload_with_id("abc")).unwrap();
    run_record_with(&json, Some(&file), |_| Err(failed("down"))).unwrap_err();
    assert!(file.exists());
    run_record_with(&json, Some(&file), |_| Ok(())).unwrap();
    assert!(!file.exists());
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    run_record_with("not json", Some(&file), |_| Ok(())).unwrap_err();
    assert!(!file.exists(), "an unparseable payload cannot be retried");
}

#[test]
fn spawn_record_returns_immediately_without_panicking() {
    // The child (re-invoking the current, test-harness executable with
    // args it doesn't understand) is expected to exit non-zero almost
    // instantly; spawn_record never waits on it, so this call itself must
    // return promptly regardless of what the child does. Use a generous
    // 5-second timeout to tolerate high parallel test load while still
    // catching any actual blocking behavior.
    let start = std::time::Instant::now();
    let child = spawn_record("sess-1", &ev());
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "spawn_record must not block on the child"
    );
    // Reap: production deliberately never waits (the child is
    // process-group-detached), but this test process is still its OS
    // parent — leaving it un-waited leaks a zombie for the rest of the
    // cargo-test run (#1095).
    if let Some(mut child) = child {
        reap(&mut child, std::time::Duration::from_secs(5));
    }
}

/// Wait for `child` to exit, bounded by `timeout`; force-kill and wait
/// again if it doesn't exit in time. Used only to keep test-spawned
/// children from outliving the test run (#1095).
fn reap(child: &mut std::process::Child, timeout: std::time::Duration) {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return;
            }
        }
    }
}

// #1133: this child's only report channel is its (now log-redirected)
// stderr, and the default `EnvFilter` with `RUST_LOG` unset is ERROR-only —
// a `warn!` here was dropped before it could reach that log. Perversely,
// this is the one child that could otherwise have recorded the failure.
//
// The malformed-payload rejection is asserted in the same test on purpose:
// `tracing` caches a callsite's interest globally on first hit, so a
// sibling test reaching this `error!` outside any subscriber would make the
// capture order-dependent.
#[test]
fn run_record_rejects_malformed_payload_json_with_a_notice() {
    let err = run_record_gated("not json", None, None).unwrap_err();

    assert!(err.to_string().to_lowercase().contains("expected"));
    // The agent gets the fixed notice from `main`. It holds no part of the error, so a payload
    // cannot leak into another project's session (#3507).
    let notice = crate::agent_notice::DETACHED_JOB_NOTICE;
    assert!(notice.contains("Fix:"), "{notice}");
    assert!(!notice.contains(&err.to_string()), "{notice}");
}

/// The record goes to the ICM transcript, so a record call that fails points at the memory server.
/// A payload or a checkpoint that cannot be read never reaches the server, so that failure points
/// at the local parts instead. Neither notice names the file sink, which this job never reads
/// (#4216).
#[test]
fn a_record_failure_notice_names_the_stage_that_failed() {
    let json = serde_json::to_string(&payload_with_id("abc")).unwrap();

    let failure = run_record_with(&json, None, |_| Err(failed("down"))).unwrap_err();
    assert_eq!(failure.notice, RECORD_FAILED_NOTICE);
    assert!(failure.notice.contains("check the memory server"));

    let failure = run_record_with("not json", None, |_| Ok(())).unwrap_err();
    assert_eq!(failure.notice, RECORD_STATE_NOTICE);
    assert!(failure.notice.contains("check the llmenv installation"));
    assert!(!failure.notice.contains("session_log.file.path"));
}

/// The notice reaches the agent. It is a fixed text, so the cause of the failure stays in the log
/// and a payload cannot leak into another project's session (#3507).
#[test]
fn an_unreadable_record_tells_the_agent_where_to_look() {
    crate::agent_notice::forget_containing(RECORD_STATE_NOTICE);
    run_record_gated("not json", None, None).unwrap_err();
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(notices.contains(RECORD_STATE_NOTICE), "{notices}");
}

/// A record that cannot start is a failure of the installation, not of the memory server.
#[test]
fn a_record_that_cannot_start_names_the_installation() {
    super::record_lost("the record job cannot start");
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("check the llmenv installation"),
        "{notices}"
    );
}

#[test]
fn record_payload_roundtrips_session_id_and_event() {
    let payload = RecordPayload {
        session_id: "sess-1".to_string(),
        event: ev(),
        request_id: "abc".to_string(),
    };
    let json = serde_json::to_string(&payload).unwrap();
    let back: RecordPayload = serde_json::from_str(&json).unwrap();
    assert_eq!(back.session_id, "sess-1");
    assert_eq!(back.event, ev());
    assert_eq!(back.request_id, "abc");
}

proptest::proptest! {
    #[test]
    fn record_payload_survives_serialization(
        session in ".{0,30}", id in "[0-9a-f]{0,16}", content in ".{0,60}",
    ) {
        let mut event = ev();
        event.content = content;
        let payload = RecordPayload { session_id: session, event, request_id: id };
        let back: RecordPayload =
            serde_json::from_str(&serde_json::to_string(&payload).unwrap()).unwrap();
        proptest::prop_assert_eq!(back.session_id, payload.session_id);
        proptest::prop_assert_eq!(back.request_id, payload.request_id);
        proptest::prop_assert_eq!(back.event, payload.event);
    }
}

#[test]
fn a_payload_from_an_older_llmenv_parses_with_an_empty_request_id() {
    let json = serde_json::json!({"session_id": "s", "event": ev()}).to_string();
    let back: RecordPayload = serde_json::from_str(&json).unwrap();
    assert!(back.request_id.is_empty());
}

#[test]
fn record_request_id_follows_session_time_kind_and_content() {
    let base = record_request_id("s1", &ev(), "n");
    assert_eq!(base, record_request_id("s1", &ev(), "n"));
    assert_ne!(base, record_request_id("s2", &ev(), "n"));
    let mut later = ev();
    later.ts = "t2".into();
    assert_ne!(base, record_request_id("s1", &later, "n"));
    let mut other = ev();
    other.content = "bye".into();
    assert_ne!(base, record_request_id("s1", &other, "n"));
    assert_ne!(
        base,
        record_request_id("s1", &ev(), "m"),
        "two identical events in one second are two records"
    );
}

#[test]
fn the_request_id_lands_in_the_record_metadata() {
    let with = with_request_id(&ev(), "abc");
    let args = crate::session_log::transcript::record_args("s", &with);
    assert!(
        args["metadata"]
            .as_str()
            .unwrap()
            .contains("\"request_id\":\"abc\"")
    );
    let none = with_request_id(&ev(), "");
    assert!(none.fields.get("request_id").is_none());
}

pub(super) fn ok_body() -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","id":1,
        "result":{"content":[{"type":"text","text":"ok"}]}})
}

async fn tool_calls(server: &wiremock::MockServer) -> usize {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
        .filter(|b| b["method"] == "tools/call")
        .count()
}

pub(super) fn payload_with_id(id: &str) -> RecordPayload {
    RecordPayload {
        session_id: "01KXE1FNZCF1A0EAHK5X207RBW".to_string(),
        event: ev(),
        request_id: id.to_string(),
    }
}

#[tokio::test]
async fn the_same_payload_records_once() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    record_payload(&client, Some(dir.path()), &payload_with_id("abc"))
        .await
        .unwrap();
    record_payload(&client, Some(dir.path()), &payload_with_id("abc"))
        .await
        .unwrap();
    assert_eq!(tool_calls(&server).await, 1);
}

#[tokio::test]
async fn a_failed_record_is_retried() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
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
        record_payload(&client, Some(dir.path()), &payload_with_id("abc"))
            .await
            .is_err()
    );
    assert!(
        record_payload(&client, Some(dir.path()), &payload_with_id("abc"))
            .await
            .is_err()
    );
    assert_eq!(tool_calls(&server).await, 2);
}

/// #4040: a record job that finds the lock of its checkpoint held stops, and the first job settles
/// the checkpoint.
#[test]
fn a_second_record_job_on_one_checkpoint_stops_while_the_first_runs() {
    use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
    use crate::hook_run::job_lock;
    let dir = tempfile::tempdir().unwrap();
    let cp = Checkpoint::new(JobKind::SessionLogRecord, serde_json::json!({}), None);
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let _holder = job_lock::take(&job_lock::beside(&file), JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();

    // The payload does not parse, so a job that did not stop would fail.
    run_record_gated("not json", Some(&file), None).unwrap();

    assert!(file.exists(), "a stopped job leaves the checkpoint");
}

// #4338: the per-event record child is the default transcript path. A server that is slower than
// the call timeout must open the write breaker, so later children make no call.
#[tokio::test]
async fn slow_records_open_the_write_breaker_and_the_next_record_makes_no_call() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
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
        let id = format!("slow-{n}");
        let err = record_guarded(&client, Some(dir.path()), &payload_with_id(&id))
            .await
            .unwrap_err();
        assert!(
            crate::hook_run::recall_breaker::write::is_server_slow(&err),
            "{err:#}"
        );
    }
    // The client timeout is shorter than the handshake delay, so each slow record sent one
    // request.
    let before = server.received_requests().await.unwrap().len();
    assert_eq!(before, 3);
    let err = record_guarded(&client, Some(dir.path()), &payload_with_id("after"))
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

// #4338: a resume counts an attempt before it starts the job. A job that stops on a slow server or
// an open breaker gives that attempt back.
#[test]
fn a_record_that_stops_on_a_slow_server_gives_back_its_resume_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let mut cp =
        checkpoint::Checkpoint::new(JobKind::SessionLogRecord, serde_json::json!({}), None);
    cp.attempts = 2;
    let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
    let json = serde_json::to_string(&payload_with_id("abc")).unwrap();
    let attempts = || {
        checkpoint::list(dir.path())
            .into_iter()
            .find_map(|e| match e {
                checkpoint::Entry::Ready(p, c) if p == file => Some(c.attempts),
                _ => None,
            })
    };

    run_record_with(&json, Some(&file), |_| Err(skipped())).unwrap_err();
    assert_eq!(attempts(), Some(1), "a skip gives the attempt back");

    run_record_with(&json, Some(&file), |_| Err(failed("HTTP 400"))).unwrap_err();
    assert_eq!(
        attempts(),
        Some(1),
        "a plain failure keeps the attempt it had"
    );
}

/// A record call that the open write breaker skipped.
fn skipped() -> Failure {
    Failure {
        notice: RECORD_FAILED_NOTICE,
        error: anyhow::Error::new(crate::hook_run::recall_breaker::Skipped),
    }
}

#[test]
fn a_skipped_record_gives_the_agent_no_notice() {
    assert!(!needs_notice(&skipped()));
    assert!(needs_notice(&failed("down")));
}
