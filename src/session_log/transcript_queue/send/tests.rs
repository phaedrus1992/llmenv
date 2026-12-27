use wiremock::matchers::body_string_contains;
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::session_log::transcript_queue::append::{MAX_QUEUE_BYTES, append};
use crate::session_log::transcript_queue::line::tests::line;
use crate::session_log::transcript_queue::stem;

const KEY: &str = "k1";

/// One MCP tool reply.
struct Reply {
    text: String,
    is_error: bool,
}

impl Respond for Reply {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "jsonrpc": "2.0", "id": 1,
            "result": {
                "content": [{"type": "text", "text": self.text}],
                "isError": self.is_error,
            },
        }))
    }
}

fn reply(text: &str) -> Reply {
    Reply {
        text: text.to_string(),
        is_error: false,
    }
}

async fn mount(server: &MockServer, needle: &str, response: impl Respond + 'static) {
    Mock::given(body_string_contains(needle))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn healthy() -> MockServer {
    let server = MockServer::start().await;
    mount(&server, "initialize", reply("")).await;
    mount(
        &server,
        "icm_transcript_start_session",
        reply(r#"{"session_id":"T1"}"#),
    )
    .await;
    mount(&server, "icm_transcript_record", reply("recorded")).await;
    server
}

async fn down() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(wiremock::matchers::method("POST"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    server
}

fn put(state: &Path, session: &str, key: &str, content: &str) {
    let mut line = line(content);
    line.session = session.to_string();
    line.event.role = "user".to_string();
    line.event.ts = crate::session_log::event::now_rfc3339();
    append(state, &stem(session, key), line, MAX_QUEUE_BYTES).unwrap();
}

async fn send(state: &Path, servers: &[(&str, &MockServer)], now: i64) -> usize {
    let servers = servers
        .iter()
        .map(|(key, server)| {
            let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2)).unwrap();
            ((*key).to_string(), client)
        })
        .collect();
    let sender = Sender {
        state_dir: state,
        servers: &servers,
        old_links: state.join("transcript-sessions.json"),
        now,
        pause: Duration::ZERO,
        budget: Duration::from_secs(60),
        group_age: Duration::ZERO,
    };
    sender.run().await.unwrap().0
}

fn now() -> i64 {
    crate::hook_run::session_state::unix_now()
}

/// The bodies of the calls of one tool.
async fn calls(server: &MockServer, tool: &str) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| String::from_utf8_lossy(&r.body).into_owned())
        .filter(|body| body.contains(tool))
        .collect()
}

fn files(state: &Path) -> usize {
    std::fs::read_dir(folder(state)).unwrap().count()
}

#[tokio::test]
async fn events_go_out_in_order_in_one_transcript_and_the_files_are_deleted() {
    let state = tempfile::tempdir().unwrap();
    for content in ["first", "second"] {
        put(state.path(), "s", KEY, content);
    }
    let server = healthy().await;
    assert_eq!(send(state.path(), &[(KEY, &server)], now()).await, 2);
    let records = calls(&server, "icm_transcript_record").await;
    assert!(records[0].contains("first") && records[1].contains("second"));
    assert!(records[0].contains("request_id") && records[0].contains("event_time"));
    assert_eq!(
        calls(&server, "icm_transcript_start_session").await.len(),
        1
    );
    assert_eq!(files(state.path()), 0);
}

#[tokio::test]
async fn a_dead_server_keeps_its_events_and_does_not_stop_another_one() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", "bad", "kept");
    put(state.path(), "s", KEY, "sent");
    let (bad, good) = (down().await, healthy().await);
    let servers = [("bad", &bad), (KEY, &good)];
    assert_eq!(send(state.path(), &servers, now()).await, 1);
    assert_eq!(
        files(state.path()),
        2,
        "the queue and the position of the dead server"
    );
    let back = healthy().await;
    assert_eq!(send(state.path(), &[("bad", &back)], now()).await, 1);
    assert!(calls(&back, "icm_transcript_record").await[0].contains("kept"));
}

#[tokio::test]
async fn a_retry_after_a_failure_sends_the_same_request_id() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "one");
    let failing = MockServer::start().await;
    mount(&failing, "initialize", reply("")).await;
    mount(
        &failing,
        "icm_transcript_start_session",
        reply(r#"{"session_id":"T1"}"#),
    )
    .await;
    mount(
        &failing,
        "icm_transcript_record",
        ResponseTemplate::new(500),
    )
    .await;
    assert_eq!(send(state.path(), &[(KEY, &failing)], now()).await, 0);
    put(state.path(), "s", KEY, "two");
    let good = healthy().await;
    assert_eq!(send(state.path(), &[(KEY, &good)], now()).await, 2);
    let id = |body: &str| body.split("request_id").nth(1).unwrap()[..24].to_string();
    let first = calls(&failing, "icm_transcript_record").await;
    let again = calls(&good, "icm_transcript_record").await;
    assert_eq!(id(&first[0]), id(&again[0]));
}

#[tokio::test]
async fn a_refused_record_is_skipped_after_3_tries_that_are_1_hour_apart() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "bad");
    let server = MockServer::start().await;
    mount(&server, "initialize", reply("")).await;
    mount(
        &server,
        "icm_transcript_start_session",
        reply(r#"{"session_id":"T1"}"#),
    )
    .await;
    let refusal = Reply {
        text: "disk full".to_string(),
        is_error: true,
    };
    mount(&server, "icm_transcript_record", refusal).await;
    let start = now();
    for at in [0, 60, 3600, 7200] {
        assert_eq!(
            send(state.path(), &[(KEY, &server)], start + at).await,
            0,
            "{at}"
        );
    }
    assert_eq!(files(state.path()), 0);
}

#[tokio::test]
async fn a_lost_transcript_is_replaced_and_gets_the_event() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "one");
    let server = MockServer::start().await;
    mount(&server, "initialize", reply("")).await;
    mount(
        &server,
        "icm_transcript_start_session",
        reply(r#"{"session_id":"T2"}"#),
    )
    .await;
    let lost = Reply {
        text: dispatch::record_gone_text("OLD"),
        is_error: true,
    };
    mount(&server, "\"OLD\"", lost).await;
    mount(&server, "icm_transcript_record", reply("recorded")).await;
    let mut links = Links::load(state.path()).unwrap();
    links.set(&stem("s", KEY), "OLD", now()).unwrap();
    assert_eq!(send(state.path(), &[(KEY, &server)], now()).await, 1);
    let records = calls(&server, "icm_transcript_record").await;
    assert!(records.last().unwrap().contains("\"T2\""), "{records:?}");
}

#[tokio::test]
async fn an_event_older_than_7_days_is_dropped() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "old");
    let server = healthy().await;
    let later = now() + 8 * 24 * 3600;
    let sent = send(state.path(), &[(KEY, &server)], later).await;
    assert_eq!(sent, 0, "a dropped event is not a sent one");
    assert!(calls(&server, "icm_transcript_record").await.is_empty());
    assert_eq!(files(state.path()), 0);
}

#[tokio::test]
async fn a_start_that_icm_refuses_loses_no_event_however_often_it_fails() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "kept");
    let server = MockServer::start().await;
    mount(&server, "initialize", reply("")).await;
    let refusal = Reply {
        text: "disk full".to_string(),
        is_error: true,
    };
    mount(&server, "icm_transcript_start_session", refusal).await;
    for at in [0, 7200, 14_400, 21_600] {
        assert_eq!(send(state.path(), &[(KEY, &server)], now() + at).await, 0);
    }
    let back = healthy().await;
    assert_eq!(send(state.path(), &[(KEY, &back)], now() + 30_000).await, 1);
}

#[tokio::test]
async fn a_refused_record_is_not_sent_again_before_1_hour() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "bad");
    let server = MockServer::start().await;
    mount(&server, "initialize", reply("")).await;
    mount(
        &server,
        "icm_transcript_start_session",
        reply(r#"{"session_id":"T1"}"#),
    )
    .await;
    let refusal = Reply {
        text: "disk full".to_string(),
        is_error: true,
    };
    mount(&server, "icm_transcript_record", refusal).await;
    let start = now();
    for at in [0, 1, 3599] {
        send(state.path(), &[(KEY, &server)], start + at).await;
    }
    assert_eq!(calls(&server, "icm_transcript_record").await.len(), 1);
}

#[tokio::test]
async fn an_old_event_of_a_server_with_no_client_is_dropped() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", "gone", "old");
    send(state.path(), &[], now() + 8 * 24 * 3600).await;
    assert_eq!(files(state.path()), 0);
}

#[tokio::test]
async fn an_oversized_or_damaged_line_is_passed_over_and_a_link_to_a_queue_is_not_read() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "s", KEY, "one");
    let queue = folder(state.path()).join(format!("{}.jsonl", stem("s", KEY)));
    let mut body = std::fs::read(&queue).unwrap();
    body.extend("x".repeat(200_000).bytes());
    body.push(b'\n');
    std::fs::write(&queue, body).unwrap();
    put(state.path(), "s", KEY, "two");
    let elsewhere = state.path().join("elsewhere");
    std::fs::write(&elsewhere, "id\n").unwrap();
    let link = folder(state.path()).join(format!("{}.jsonl", stem("t", KEY)));
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    let server = healthy().await;
    assert_eq!(send(state.path(), &[(KEY, &server)], now()).await, 2);
    assert!(elsewhere.exists());
}

#[tokio::test]
async fn a_refused_start_of_one_session_does_not_block_another_one() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "bad", KEY, "kept");
    put(state.path(), "good", KEY, "sent");
    let server = MockServer::start().await;
    mount(&server, "initialize", reply("")).await;
    let refusal = Reply {
        text: "bad project".to_string(),
        is_error: true,
    };
    mount(&server, "refuse-me", refusal).await;
    mount(
        &server,
        "icm_transcript_start_session",
        reply(r#"{"session_id":"T1"}"#),
    )
    .await;
    mount(&server, "icm_transcript_record", reply("recorded")).await;
    let path = folder(state.path()).join(format!("{}.jsonl", stem("bad", KEY)));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("\"project\":\"p\"", "\"project\":\"refuse-me\""),
    )
    .unwrap();
    assert_eq!(send(state.path(), &[(KEY, &server)], now()).await, 1);
    assert!(calls(&server, "icm_transcript_record").await[0].contains("sent"));
    assert!(path.exists());
}

#[tokio::test]
async fn tool_events_go_out_as_one_record() {
    let state = tempfile::tempdir().unwrap();
    for content in ["first", "second"] {
        let mut line = line(content);
        line.event.ts = crate::session_log::event::now_rfc3339();
        append(state.path(), &stem("s-1", KEY), line, MAX_QUEUE_BYTES).unwrap();
    }
    let server = healthy().await;
    assert_eq!(send(state.path(), &[(KEY, &server)], now()).await, 1);
    let records = calls(&server, "icm_transcript_record").await;
    assert_eq!(records.len(), 1);
    assert!(records[0].contains("first") && records[0].contains("second"));
    assert_eq!(files(state.path()), 0);
}
