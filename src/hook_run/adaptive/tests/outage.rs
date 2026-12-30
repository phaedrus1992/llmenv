use super::super::{Outcome, note_outage};

/// A skipped second wave is a slow server, and it is told.
#[test]
fn a_slow_turn_is_told_and_does_not_use_up_the_failure_notice() {
    let state = tempfile::tempdir().unwrap();
    let slow = Outcome {
        calls: 2,
        slow: true,
        ..Outcome::default()
    };

    note_outage(state.path(), "s1", "main", &slow);
    note_outage(state.path(), "s1", "main", &slow);

    let notices = || crate::agent_notice::current().unwrap_or_default();
    assert!(notices().contains("server is slow"), "{}", notices());
    assert!(!notices().contains("answers again"), "{}", notices());

    let down = Outcome {
        calls: 2,
        failed: 2,
        cause: Some("503".to_string()),
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", "main", &down);
    assert!(notices().contains("503"), "{}", notices());
}

/// A turn that only ran out of its budget goes to the log, even when the second wave was skipped.
#[test]
fn a_slow_turn_with_a_budget_cut_is_not_told() {
    let state = tempfile::tempdir().unwrap();
    let cut = Outcome {
        slow: true,
        cut: true,
        ..Outcome::default()
    };

    note_outage(state.path(), "s1", "main", &cut);

    assert_eq!(crate::agent_notice::current(), None);
}

/// #4648: a budget cut says nothing about the server, and a session hears one outage and its end.
#[test]
fn a_flow_tells_an_outage_once_and_then_its_end() {
    let state = tempfile::tempdir().unwrap();
    let notices = || crate::agent_notice::current().unwrap_or_default();
    let cut = Outcome {
        cut: true,
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", "main", &cut);
    assert_eq!(notices(), "");

    let down = Outcome {
        calls: 3,
        failed: 1,
        cause: Some("503".to_string()),
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", "main", &down);
    note_outage(state.path(), "s1", "main", &down);
    note_outage(state.path(), "s1", "main", &Outcome::default());
    note_outage(state.path(), "s1", "main", &cut);
    assert_eq!(notices().matches("503").count(), 1, "{}", notices());
    assert!(
        !notices().contains("memory server answers again"),
        "{}",
        notices()
    );

    let up = Outcome {
        calls: 3,
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", "main", &up);
    assert!(
        notices().contains("memory server answers again"),
        "{}",
        notices()
    );
}

/// A server that is always too slow shows only as cuts. The breaker trip tells it.
#[tokio::test]
async fn a_breaker_trip_is_told_by_the_flow_and_not_by_the_breaker() {
    use crate::hook_run::recall_breaker;
    let state = tempfile::tempdir().unwrap();
    let breaker = state.path().join("recall-breaker.json");
    recall_breaker::leave_trip_to_flow();
    for _ in 0..3 {
        let call = async { anyhow::Result::<()>::Err(anyhow::anyhow!("cut")) };
        let _ = recall_breaker::guard_recall(Some(&breaker), None, call).await;
    }
    let notices = || crate::agent_notice::current().unwrap_or_default();
    assert!(recall_breaker::tripped());
    assert_eq!(notices(), "", "the flow tells it, not the breaker");

    let cut = Outcome {
        cut: true,
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", "main", &cut);
    assert!(notices().contains("fails or is slow"), "{}", notices());
}
