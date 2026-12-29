//! A queued record whose payload cannot be read.

use serde_json::json;

use super::tests::{drain_times, queue_at_with_id};
use crate::hook_run::checkpoint::{self, JobKind};

#[test]
fn an_unreadable_payload_is_dropped_and_later_events_still_record() {
    let dir = tempfile::tempdir().unwrap();
    let broken = checkpoint::begin(
        Some(dir.path()),
        JobKind::SessionLogRecord,
        &json!({"not": "a record payload"}),
        Some("session-1"),
    )
    .unwrap();
    queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "2026-12-04T04:00:01Z");

    let (recorded, times) = drain_times(dir.path());

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T04:00:01Z"]);
    assert!(
        !broken.exists(),
        "an unreadable payload must not block the queue"
    );
    // The fault is in the record, so the notice does not name the memory server.
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(notices.contains("cannot run again"), "{notices}");
    assert!(!notices.contains("memory server"), "{notices}");
}
