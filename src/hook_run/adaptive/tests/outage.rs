use super::super::{Outcome, note_outage};

/// #4648: a budget cut says nothing about the server, and a session hears one outage and its end.
#[test]
fn a_flow_tells_an_outage_once_and_then_its_end() {
    let state = tempfile::tempdir().unwrap();
    let notices = || crate::agent_notice::current().unwrap_or_default();
    let cut = Outcome {
        cut: true,
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", &cut);
    assert_eq!(notices(), "");

    let down = Outcome {
        calls: 3,
        failed: 1,
        cause: Some("503".to_string()),
        ..Outcome::default()
    };
    note_outage(state.path(), "s1", &down);
    note_outage(state.path(), "s1", &down);
    note_outage(state.path(), "s1", &cut);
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
    note_outage(state.path(), "s1", &up);
    assert!(
        notices().contains("memory server answers again"),
        "{}",
        notices()
    );
}
