//! Property tests for the removal of an on-disk hook that a fresh entry replaces (#4210).

use super::*;
use proptest::prelude::*;
use serde_json::{Value, json};

/// A hook entry with a matcher, one command, and an optional tuning key.
fn entry(matcher: &str, command: &str, timeout: Option<u32>) -> Value {
    let mut hook = json!({ "type": "command", "command": command });
    if let Some(seconds) = timeout {
        hook["timeout"] = json!(seconds);
    }
    json!({ "matcher": matcher, "hooks": [hook] })
}

fn entries() -> impl Strategy<Value = Vec<Value>> {
    proptest::collection::vec(
        (
            prop::sample::select(vec!["Bash", "Write"]),
            prop::sample::select(vec!["a", "b", "c"]),
            proptest::option::of(1u32..5),
        )
            .prop_map(|(m, c, t)| entry(m, c, t)),
        0..6,
    )
}

fn doc(list: &[Value]) -> Value {
    json!({ "PreToolUse": list })
}

proptest! {
    /// A second pass changes nothing.
    #[test]
    fn the_pass_is_idempotent(existing in entries(), fresh in entries()) {
        let mut once = doc(&existing);
        supersede_replaced_hooks(&mut once, &doc(&fresh));
        let mut twice = once.clone();
        supersede_replaced_hooks(&mut twice, &doc(&fresh));
        prop_assert_eq!(once, twice);
    }

    /// An entry that no fresh entry shares an identity with is never removed.
    #[test]
    fn a_foreign_entry_is_kept(existing in entries(), fresh in entries()) {
        let mut after = doc(&existing);
        supersede_replaced_hooks(&mut after, &doc(&fresh));
        let kept = after["PreToolUse"].as_array().unwrap();
        for old in &existing {
            let shared = fresh.iter().any(|new| hook_identity(new) == hook_identity(old));
            if !shared {
                prop_assert!(kept.contains(old), "lost {old}");
            }
        }
    }

    /// No entry that stays is replaced by a fresh entry of another shape.
    #[test]
    fn no_survivor_is_replaced_by_a_fresh_entry(existing in entries(), fresh in entries()) {
        let mut after = doc(&existing);
        supersede_replaced_hooks(&mut after, &doc(&fresh));
        for old in after["PreToolUse"].as_array().unwrap() {
            prop_assert!(!is_replaced_by_a_fresh_entry(old, &fresh, "PreToolUse"));
        }
    }
}
