use proptest::prelude::*;

use super::*;
use crate::session_log::transcript_queue::append::{MAX_QUEUE_BYTES, append};
use crate::session_log::transcript_queue::folder;
use crate::session_log::transcript_queue::line::tests::line;

const AGE: i64 = 60;

fn put(state: &Path, role: &str, content: &str) {
    let mut line = line(content);
    line.event.role = role.to_string();
    line.event.tokens = Some(2);
    append(state, "s-k", line, MAX_QUEUE_BYTES).unwrap();
}

fn start() -> i64 {
    let at = line("x").event.ts.parse::<jiff::Timestamp>().unwrap();
    at.as_second()
}

/// Every record that is ready at `now`, in order, with the events that each one took.
fn records(state: &Path, now: i64) -> Vec<Line> {
    let queue = folder(state).join("s-k.jsonl");
    let mut cursor = Cursor::load(&queue).unwrap();
    let mut out = Vec::new();
    while let Some(first) = cursor.next(&queue).unwrap() {
        match Group::collect(&cursor, &queue, first, None, now, AGE).unwrap() {
            Group::Waiting => break,
            Group::Ready(line, end) => {
                cursor.advance(end);
                out.push(*line);
            }
        }
    }
    out
}

#[test]
fn tool_events_wait_for_60_seconds_and_another_role_closes_them() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "tool", "one");
    put(state.path(), "tool", "two");
    assert!(records(state.path(), start() + AGE - 1).is_empty());
    let grouped = records(state.path(), start() + AGE);
    assert_eq!(grouped.len(), 1);
    let event = &grouped[0].event;
    assert_eq!(event.tokens, Some(4));
    assert_eq!(event.tool_name.as_deref(), Some("Bash"));
    assert_eq!(event.fields["events"], 2);
    assert!(
        event.content.contains("Bash tool_use] one\n["),
        "{}",
        event.content
    );
    put(state.path(), "user", "prompt");
    let closed = records(state.path(), start());
    assert_eq!(closed.len(), 2);
    assert_eq!(closed[1].event.content, "prompt");
}

#[test]
fn a_group_holds_16_kb_at_most_and_a_larger_event_goes_alone() {
    let state = tempfile::tempdir().unwrap();
    for content in ["a".repeat(9000), "b".repeat(9000), "c".repeat(30_000)] {
        put(state.path(), "tool", &content);
    }
    let sizes: Vec<usize> = records(state.path(), start() + AGE)
        .iter()
        .map(|r| r.event.content.len())
        .collect();
    assert_eq!(sizes, [9000, 9000, 30_000]);
}

#[test]
fn the_metadata_of_500_events_stays_small() {
    let state = tempfile::tempdir().unwrap();
    for n in 0..500 {
        put(state.path(), "tool", &n.to_string());
    }
    let all = records(state.path(), start() + AGE);
    assert!(
        all.iter()
            .all(|r| r.event.fields.to_string().len() < 8 * 1024)
    );
}

#[test]
fn a_record_that_was_on_its_way_is_made_of_the_same_events_again() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "tool", "one");
    let queue = folder(state.path()).join("s-k.jsonl");
    let cursor = Cursor::load(&queue).unwrap();
    let (first, end) = cursor.next(&queue).unwrap().unwrap();
    put(state.path(), "tool", "two");
    let again = Group::collect(&cursor, &queue, (first, end), Some(end), start(), AGE).unwrap();
    let Group::Ready(line, at) = again else {
        unreachable!("a record on its way is ready")
    };
    assert_eq!((line.event.content.as_str(), at), ("one", end));
}

#[test]
fn a_zero_age_sends_an_event_that_is_newer_than_the_run() {
    let state = tempfile::tempdir().unwrap();
    put(state.path(), "tool", "late");
    let queue = folder(state.path()).join("s-k.jsonl");
    let cursor = Cursor::load(&queue).unwrap();
    let first = cursor.next(&queue).unwrap().unwrap();
    let group = Group::collect(&cursor, &queue, first, None, start() - 5, 0).unwrap();
    assert!(matches!(group, Group::Ready(..)));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn the_groups_hold_each_event_one_time_and_in_order(
        events in proptest::collection::vec((any::<bool>(), 1usize..6000), 1..30)
    ) {
        let state = tempfile::tempdir().unwrap();
        for (n, (tool, size)) in events.iter().enumerate() {
            let role = if *tool { "tool" } else { "user" };
            put(state.path(), role, &format!("<{n}>{}", "x".repeat(*size)));
        }
        let text: String = records(state.path(), start() + AGE)
            .iter()
            .map(|r| r.event.content.clone())
            .collect();
        let found: Vec<usize> = text
            .split('<')
            .skip(1)
            .filter_map(|part| part.split('>').next()?.parse().ok())
            .collect();
        prop_assert_eq!(found, (0..events.len()).collect::<Vec<_>>());
    }
}
