use super::*;

use crate::hook_run::action::WakeUpArgs;
use crate::hook_run::test_recall::ToolReply;

const RECORD: &str = "[context-p] scope fact";

async fn start(f: &Fixture, source: &str) -> anyhow::Result<String> {
    let payload = json!({ "source": source });
    let wake = Action::WakeUp(WakeUpArgs {
        project: Some("p".to_string()),
        ..WakeUpArgs::default()
    });
    session_start(&ctx(f, &payload), wake, vec![tag_action("proj")])
        .await
        .map(|out| out.text())
}

async fn answering() -> MockServer {
    server_with(&[
        ("icm_wake_up", "wake pack"),
        ("llmenv-tag:proj", RECORD),
        ("\"limit\":10", "[context-p] own fact"),
    ])
    .await
}

async fn break_server(server: &MockServer) {
    server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_failed_start_serves_the_saved_copy_and_says_so() {
    let server = answering().await;
    let f = fixture(&server);
    start(&f, "startup").await.unwrap();
    break_server(&server).await;
    let out = start(&f, "clear").await.unwrap();
    for part in ["wake pack", "own fact", "scope fact"] {
        assert!(out.contains(part), "{part}: {out}");
    }
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(notices.contains("saved copy"), "{notices}");
    assert!(!notices.contains("memory wake-up skipped"), "{notices}");
    let ledger = f.store.load("s1").unwrap();
    assert!(ledger.sent_for(MAIN_AGENT).is_empty(), "served is not sent");
    assert!(!ledger.scope_sent(MAIN_AGENT));
}

#[tokio::test]
async fn a_resumed_session_gets_the_saved_scope_records_only() {
    let server = answering().await;
    let f = fixture(&server);
    start(&f, "startup").await.unwrap();
    break_server(&server).await;
    f.store.update("s1", |l| l.reset());
    let out = start(&f, "resume").await.unwrap();
    assert!(out.contains("scope fact"), "{out}");
    assert!(!out.contains("wake pack"), "{out}");
}

#[tokio::test]
async fn only_the_part_whose_call_failed_comes_from_the_saved_copy() {
    let server = answering().await;
    let f = fixture(&server);
    start(&f, "startup").await.unwrap();
    server.reset().await;
    Mock::given(method("POST"))
        .and(body_string_contains("icm_wake_up"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ToolReply("[context-p] new fact".to_string()))
        .mount(&server)
        .await;
    let out = start(&f, "clear").await.unwrap();
    assert!(
        out.contains("wake pack") && out.contains("new fact"),
        "{out}"
    );
    assert!(!out.contains("scope fact"), "{out}");
}

#[tokio::test]
async fn an_open_breaker_serves_the_saved_copy_and_leaves_the_scope_set_pending() {
    let server = answering().await;
    let mut f = fixture(&server);
    start(&f, "startup").await.unwrap();
    break_server(&server).await;
    let state = f._dir.path().join("breaker.json");
    f.client = f.client.clone().with_recall_breaker(Some(state));
    for _ in 0..5 {
        let _ = tag_action("proj").run(&f.client, "", "").await;
    }
    f.store.update("s1", |l| l.reset());
    let asked = server.received_requests().await.unwrap().len();
    let turn = json!({"prompt": "work on recall"});
    turn_start(&ctx(&f, &turn), vec![tag_action("proj")])
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), asked);
    assert!(!f.store.load("s1").unwrap().scope_sent(MAIN_AGENT));
    let out = start(&f, "resume").await.unwrap();
    assert!(out.contains("scope fact"), "{out}");
}
