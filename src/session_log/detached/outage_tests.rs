//! Tests of the once-per-session notice gate and the gone-transcript path of the record job
//! (#4295, #4304).

use super::tests::{failed, ok_body, payload_with_id};
use super::*;

fn noticed(text: &str) -> bool {
    crate::agent_notice::current()
        .unwrap_or_default()
        .contains(text)
}

/// A second failure of one session adds no notice, and another session still gets its own (#4295).
#[test]
fn a_second_failure_of_one_session_adds_no_notice() {
    let dir = tempfile::tempdir().unwrap();
    crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
    notice_failure(&failed("down"), Some(&Outage::new(dir.path(), "s1")));
    assert!(
        noticed(RECORD_FAILED_NOTICE),
        "the first failure gives the notice"
    );

    crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
    notice_failure(&failed("down"), Some(&Outage::new(dir.path(), "s1")));
    assert!(
        !noticed(RECORD_FAILED_NOTICE),
        "the second failure of the session adds none"
    );

    notice_failure(&failed("down"), Some(&Outage::new(dir.path(), "s2")));
    assert!(
        noticed(RECORD_FAILED_NOTICE),
        "another session gets its own notice"
    );
    crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
}

/// Each failure kind has its own cause and fix, so a server failure does not hide a state failure.
#[test]
fn a_state_failure_is_not_hidden_by_a_server_failure() {
    let dir = tempfile::tempdir().unwrap();
    let state = Failure {
        notice: RECORD_STATE_NOTICE,
        error: anyhow::anyhow!("config"),
    };
    crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
    crate::agent_notice::forget_containing(RECORD_STATE_NOTICE);
    notice_failure(&failed("down"), Some(&Outage::new(dir.path(), "s1")));
    notice_failure(&state, Some(&Outage::new(dir.path(), "s1")));
    assert!(noticed(RECORD_STATE_NOTICE));

    crate::agent_notice::forget_containing(RECORD_STATE_NOTICE);
    notice_failure(&state, Some(&Outage::new(dir.path(), "s1")));
    assert!(!noticed(RECORD_STATE_NOTICE), "the state failure repeats");
    crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
}

/// A job with no marker folder cannot tell a repeat from a first failure, so it gives the notice.
#[test]
fn a_failure_with_no_marker_folder_always_gives_the_notice() {
    for _ in 0..2 {
        crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
        notice_failure(&failed("down"), None);
        assert!(noticed(RECORD_FAILED_NOTICE));
    }
    crate::agent_notice::forget_containing(RECORD_FAILED_NOTICE);
}

#[tokio::test]
async fn a_successful_record_ends_the_outage_of_its_session() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let payload = payload_with_id("abc");
    let outage = Outage::new(dir.path(), &payload.session_id);
    assert!(outage.claim_server());
    assert!(!outage.claim_server(), "the marker stands");

    record_payload(&client, Some(dir.path()), &payload)
        .await
        .unwrap();

    assert!(outage.claim_server(), "the success removed the marker");
}

/// The error text that ICM sends for a record to a transcript that it does not hold.
async fn server_that_lost_the_transcript(session: &str) -> wiremock::MockServer {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    let text = format!("memory not found: {}", dispatch::record_gone_text(session));
    let body = serde_json::json!({"jsonrpc":"2.0","id":1,
        "result":{"isError":true,"content":[{"type":"text","text":text}]}});
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;
    server
}

/// #4304: a record for a transcript that ICM no longer holds removes the links to it, keeps the
/// other links, and gives the agent a notice of its own.
#[tokio::test]
async fn a_record_for_a_gone_transcript_drops_its_links_and_names_the_cause() {
    use crate::session_log::state;
    let payload = payload_with_id("abc");
    let server = server_that_lost_the_transcript(&payload.session_id).await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let map = state::state_path_in(dir.path());
    put(
        &map,
        &[("c1", payload.session_id.as_str()), ("c2", "other-icm-id")],
    );

    let error = record_payload(&client, Some(dir.path()), &payload)
        .await
        .unwrap_err();

    assert!(
        error.downcast_ref::<TranscriptGone>().is_some(),
        "{error:#}"
    );
    assert_eq!(record_failure(error).notice, TRANSCRIPT_GONE_NOTICE);
    assert_eq!(state::linked_id_at(&map, "c1").unwrap(), None);
    assert_eq!(
        state::linked_id_at(&map, "c2").unwrap(),
        Some("other-icm-id".to_owned())
    );
}

/// Any other record failure keeps the links, because the transcript may still exist.
#[tokio::test]
async fn a_record_that_fails_for_another_reason_keeps_the_links() {
    use crate::session_log::state;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
    let payload = payload_with_id("abc");
    let dir = tempfile::tempdir().unwrap();
    let map = state::state_path_in(dir.path());
    put(
        &map,
        &[("c1", payload.session_id.as_str()), ("c2", "other-icm-id")],
    );

    let error = record_payload(&client, Some(dir.path()), &payload)
        .await
        .unwrap_err();

    assert!(error.downcast_ref::<TranscriptGone>().is_none());
    assert_eq!(record_failure(error).notice, RECORD_FAILED_NOTICE);
    assert_eq!(
        state::linked_id_at(&map, "c1").unwrap(),
        Some(payload.session_id.clone())
    );
}

fn put(path: &std::path::Path, links: &[(&str, &str)]) {
    let map: std::collections::BTreeMap<&str, &str> = links.iter().copied().collect();
    std::fs::write(path, serde_json::to_string(&map).unwrap()).unwrap();
}
