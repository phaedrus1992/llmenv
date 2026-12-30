use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::json;
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;
use crate::hook_run::mcp_client::McpHttpClient;
use crate::hook_run::session_ledger::LedgerStore;

/// A server that opens a session and fails every other request.
async fn failing_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(body_string_contains("initialize"))
        .respond_with(crate::hook_run::test_recall::ToolReply(String::new()))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    server
}

async fn run(
    server: &MockServer,
    deadline: Option<Deadline>,
    budget: &mut RecallBudget,
) -> ScopeAnswers {
    let client = McpHttpClient::test_new(server.uri(), Duration::from_secs(2))
        .unwrap()
        .with_recall_deadline(deadline);
    let dir = tempfile::tempdir().unwrap();
    let store = LedgerStore::new(dir.path());
    let payload = json!({});
    let ctx = AdaptiveCtx {
        client: &client,
        store: &store,
        session_id: "s1",
        payload: &payload,
        global_topics: &[],
        failure_recall: true,
        state_dir: dir.path(),
        wave2_cutoff: Duration::from_secs(3_600),
        session_budget_secs: None,
        cache_max_age_hours: None,
        turn_budget_secs: None,
    };
    let (_, _, answers) = run_scope(&ctx, actions(), budget).await;
    answers
}

fn actions() -> Vec<Action> {
    ["a", "b", "c"]
        .map(|name| Action::Recall(name.to_string()))
        .into()
}

#[test]
fn each_query_has_its_own_key() {
    let [a, b, _] = <[Action; 3]>::try_from(actions()).unwrap();
    assert_ne!(query_key(&a), query_key(&b));
}

#[tokio::test]
async fn a_failed_call_leaves_the_rest_of_the_set_missed() {
    let server = failing_server().await;
    let answers = run(&server, None, &mut RecallBudget::default()).await;
    assert!(answers.answered.is_empty());
    let all: Vec<String> = actions().iter().map(query_key).collect();
    assert_eq!(answers.missed, all);
}

#[tokio::test]
async fn a_full_budget_leaves_no_query_missed_after_the_deadline() {
    let server = failing_server().await;
    let passed = Deadline::expiring_in(Duration::ZERO);
    let mut full = RecallBudget::new(0, BTreeSet::new());
    let answers = run(&server, Some(passed), &mut full).await;
    assert!(answers.answered.is_empty() && answers.missed.is_empty());
}
