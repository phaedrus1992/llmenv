//! The repeat check of the opencode hook table (#4234).

/// Keep the first entry of each event, matcher, and command, in order. The table gets a hook from
/// the config, one from a plugin `hooks.json`, and the built-in hooks, and the same command on the
/// same event and matcher would run twice. A matcher of `null`, `""`, or `*` selects every call, so
/// those three are one matcher. A fail-closed entry makes the kept one fail closed, and the kept
/// entry takes the longer timeout then, so a repeat with a short timeout cannot make a guard block
/// calls that it would pass within its own time.
pub(super) fn dedup_entries(entries: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    let mut kept: Vec<serde_json::Value> = Vec::with_capacity(entries.len());
    for entry in entries {
        let same = |other: &serde_json::Value| {
            other.get("event") == entry.get("event")
                && other.get("command") == entry.get("command")
                && matcher_of(other) == matcher_of(&entry)
        };
        let Some(first) = kept.iter_mut().find(|other| same(other)) else {
            kept.push(entry);
            continue;
        };
        if entry.get("failClosed") == Some(&serde_json::Value::Bool(true)) {
            first["failClosed"] = serde_json::Value::Bool(true);
            let longer = first["timeout"].as_u64().max(entry["timeout"].as_u64());
            if let Some(longer) = longer {
                first["timeout"] = longer.into();
            }
        }
        // A hook that is dropped is hard to trace, so the repeat is in the log.
        tracing::debug!(entry = %entry, kept = %first, "a repeated opencode hook entry was dropped");
    }
    kept
}

/// The matcher of an entry, with the three spellings of "every call" read as one.
fn matcher_of(entry: &serde_json::Value) -> Option<&str> {
    match entry.get("matcher").and_then(serde_json::Value::as_str) {
        None | Some("" | "*") => None,
        Some(matcher) => Some(matcher),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(event: &str, matcher: Option<&str>, command: &str, timeout: u64) -> serde_json::Value {
        json!({ "event": event, "matcher": matcher, "command": command, "timeout": timeout })
    }

    #[test]
    fn a_repeated_command_on_one_event_and_matcher_is_kept_once_with_the_first_timeout() {
        let kept = dedup_entries(vec![
            entry("PreToolUse", Some("Bash"), "guard.sh", 1_000),
            entry("PreToolUse", Some("Bash"), "guard.sh", 9_000),
        ]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["timeout"], 1_000);
    }

    #[test]
    fn a_fail_closed_repeat_makes_the_kept_entry_fail_closed() {
        let mut closed = entry("PreToolUse", None, "guard.sh", 30_000);
        closed["failClosed"] = json!(true);
        let kept = dedup_entries(vec![entry("PreToolUse", None, "guard.sh", 5_000), closed]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0]["failClosed"], true);
        assert_eq!(
            kept[0]["timeout"], 30_000,
            "the guard keeps the longer time"
        );
    }

    /// A short timeout on the first entry must not make a fail-closed guard block calls.
    #[test]
    fn a_short_first_timeout_does_not_shorten_a_fail_closed_guard() {
        let mut closed = entry("PreToolUse", None, "guard.sh", 30_000);
        closed["failClosed"] = json!(true);
        let kept = dedup_entries(vec![entry("PreToolUse", None, "guard.sh", 1), closed]);
        assert_eq!(kept[0]["timeout"], 30_000);
    }

    /// A matcher of null, "", or "*" selects every call, so the three are one hook.
    #[test]
    fn the_three_spellings_of_every_call_are_one_matcher() {
        let kept = dedup_entries(vec![
            entry("SessionStart", None, "check.sh", 1),
            entry("SessionStart", Some(""), "check.sh", 1),
            entry("SessionStart", Some("*"), "check.sh", 1),
        ]);
        assert_eq!(kept.len(), 1);
        let kept = dedup_entries(vec![
            entry("PreToolUse", Some("Bash"), "check.sh", 1),
            entry("PreToolUse", Some("*"), "check.sh", 1),
        ]);
        assert_eq!(kept.len(), 2, "a named matcher is another hook");
    }

    #[test]
    fn another_event_matcher_or_command_stays() {
        let entries = vec![
            entry("PreToolUse", Some("Bash"), "guard.sh", 1),
            entry("PostToolUse", Some("Bash"), "guard.sh", 1),
            entry("PreToolUse", Some("Write"), "guard.sh", 1),
            entry("PreToolUse", Some("Bash"), "other.sh", 1),
            entry("PreToolUse", None, "guard.sh", 1),
        ];
        assert_eq!(dedup_entries(entries.clone()), entries);
    }

    proptest::proptest! {
        // No event, matcher, and command stays twice, the pass is idempotent, and the order of the
        // first entries is kept.
        #[test]
        fn the_pass_keeps_one_entry_for_each_hook_in_order(
            picks in proptest::collection::vec((0u8..3, proptest::option::of(0u8..4), 0u8..3), 0..12),
        ) {
            let entries: Vec<serde_json::Value> = picks
                .iter()
                .map(|(e, m, c)| {
                    // The matcher is absent, empty, "*", or one of two names.
                    let matcher = match m {
                        None => None,
                        Some(0) => Some("".to_string()),
                        Some(1) => Some("*".to_string()),
                        Some(n) => Some(format!("m{n}")),
                    };
                    entry(&format!("E{e}"), matcher.as_deref(), &format!("c{c}"), 1)
                })
                .collect();
            let kept = dedup_entries(entries.clone());
            proptest::prop_assert_eq!(dedup_entries(kept.clone()), kept.clone());
            let key = |v: &serde_json::Value| (v["event"].clone(), matcher_of(v).map(str::to_string), v["command"].clone());
            let mut seen = Vec::new();
            for entry in &entries {
                if !seen.iter().any(|s| *s == key(entry)) {
                    seen.push(key(entry));
                }
            }
            let kept_keys: Vec<_> = kept.iter().map(key).collect();
            proptest::prop_assert_eq!(kept_keys, seen);
        }
    }
}
