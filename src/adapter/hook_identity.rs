//! The identity of a hook entry (#4210), and the removal of a repeated hook that differs only in
//! its tuning keys (#4218).

/// The matcher and the commands of a hook entry. They identify the entry across a render that
/// changes its other keys, such as the `onFailure` that #4062 added to the tmp guard.
#[derive(PartialEq, Eq)]
pub(crate) struct HookIdentity {
    pub(crate) matcher: String,
    pub(crate) commands: Vec<String>,
}

/// The matcher and the commands of `entry`. `None` when llmenv cannot identify the entry, so an
/// entry it cannot read is never removed.
pub(crate) fn hook_identity(entry: &serde_json::Value) -> Option<HookIdentity> {
    let matcher = match entry.get("matcher") {
        // An event that passes no tool name has no matcher, and that is its identity too.
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(matcher)) => matcher.clone(),
        Some(_) => return None,
    };
    let commands = hook_commands(entry);
    (!commands.is_empty()).then_some(HookIdentity { matcher, commands })
}

/// The commands of `entry`, whether it holds one `command` or a `hooks` list. They are sorted, so
/// a reordered `hooks` list still matches.
fn hook_commands(entry: &serde_json::Value) -> Vec<String> {
    let mut commands: Vec<String> = match entry.get("command") {
        Some(serde_json::Value::String(command)) => vec![command.clone()],
        _ => entry
            .get("hooks")
            .and_then(serde_json::Value::as_array)
            .map(|hooks| {
                hooks
                    .iter()
                    .filter_map(|hook| hook.get("command").and_then(serde_json::Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    };
    commands.sort_unstable();
    commands
}

/// The keys that tune a hook and do not change what it is: the time limit, the failure mode, and
/// the display name. Two entries that differ only by these keys are the same hook.
const TUNING_KEYS: [&str; 3] = ["timeout", "onFailure", "name"];

/// `value` without the [`TUNING_KEYS`], at every depth.
fn without_tuning(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter()
                .filter(|(key, _)| !TUNING_KEYS.contains(&key.as_str()))
                .map(|(key, item)| (key.clone(), without_tuning(item)))
                .collect(),
        ),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(without_tuning).collect())
        }
        other => other.clone(),
    }
}

/// Keep a fail-closed setting that the entry being replaced had. An overlay that repeats a hook
/// without `onFailure: block` must not turn a guard into one that fails open, so the setting is
/// copied to the winner, at the same place in its `hooks` list.
fn keep_block(replaced: &serde_json::Value, winner: &mut serde_json::Value) {
    let block = serde_json::Value::String("block".into());
    if replaced.get("onFailure") == Some(&block) {
        match winner.get("onFailure") {
            None => {
                if let Some(map) = winner.as_object_mut() {
                    map.insert("onFailure".into(), block);
                }
            }
            // The user wrote this value on purpose, so it wins. The log names the change, because
            // a fail-closed guard now fails open.
            Some(value) if *value != block => tracing::warn!(
                command = %replaced["command"],
                on_failure = %value,
                "a native_hooks entry replaces a fail-closed hook and sets another onFailure"
            ),
            Some(_) => {}
        }
    }
    let (Some(old_hooks), Some(new_hooks)) = (
        replaced.get("hooks").and_then(serde_json::Value::as_array),
        winner
            .get_mut("hooks")
            .and_then(serde_json::Value::as_array_mut),
    ) else {
        return;
    };
    // The two lists have the same shape, because the entries are equal without tuning keys.
    for (old, new) in old_hooks.iter().zip(new_hooks.iter_mut()) {
        keep_block(old, new);
    }
}

/// Write each hook of an event list once. Two entries are the same hook when they are equal
/// without their tuning keys. The later entry wins, because the `native_hooks` overlay is
/// appended after the rendered entries and the user wrote it last, and it takes the place of the
/// first one. An overlay can repeat a rendered hook with another `timeout`, and then the two
/// entries differ as objects, so a whole-object dedup keeps both and the hook runs twice (#4218).
/// A key such as `if`, `async`, or `type` makes an entry another hook. A winner keeps the
/// `onFailure: block` of the entry that it replaces. Each replaced entry is in the log.
pub(crate) fn dedup_tuned_twins(hooks: &mut serde_json::Value) {
    let Some(events) = hooks.as_object_mut() else {
        return;
    };
    for (event, entries) in events.iter_mut() {
        let Some(list) = entries.as_array_mut() else {
            continue;
        };
        let mut kept: Vec<(serde_json::Value, serde_json::Value)> = Vec::new();
        for entry in std::mem::take(list) {
            let form = without_tuning(&entry);
            let Some((_, slot)) = kept.iter_mut().find(|(seen, _)| *seen == form) else {
                kept.push((form, entry));
                continue;
            };
            let mut winner = entry;
            keep_block(slot, &mut winner);
            if *slot != winner {
                // A hook that changes is hard to trace, so the replacement is in the log.
                tracing::debug!(%event, replaced = %slot, by = %winner, "a repeated hook entry was replaced");
            }
            *slot = winner;
        }
        list.extend(kept.into_iter().map(|(_, entry)| entry));
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_nested_entry_with_a_timeout_replaces_the_rendered_one() {
        let mut hooks = json!({
            "SessionStart": [
                { "matcher": "", "hooks": [{ "type": "command", "command": "g.sh" }] },
                { "matcher": "", "hooks": [{ "type": "command", "command": "g.sh", "timeout": 5 }] },
            ]
        });
        dedup_tuned_twins(&mut hooks);
        let list = hooks["SessionStart"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["hooks"][0]["timeout"], 5, "the overlay entry wins");
    }

    #[test]
    fn a_flat_entry_with_a_timeout_replaces_the_rendered_one_in_its_place() {
        let mut hooks = json!({
            "PreToolUse": [
                { "command": "guard" },
                { "command": "other" },
                { "command": "guard", "timeout": 9 },
            ]
        });
        dedup_tuned_twins(&mut hooks);
        let list = hooks["PreToolUse"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["timeout"], 9, "the winner takes the first place");
        assert_eq!(list[1]["command"], "other");
    }

    /// The overlay must not turn a guard that fails closed into one that fails open.
    #[test]
    fn an_overlay_without_on_failure_keeps_the_block_of_the_rendered_hook() {
        let mut hooks = json!({
            "PreToolUse": [
                { "matcher": "", "hooks": [{ "type": "command", "command": "g", "onFailure": "block" }] },
                { "matcher": "", "hooks": [{ "type": "command", "command": "g", "timeout": 9 }] },
            ]
        });
        dedup_tuned_twins(&mut hooks);
        let list = hooks["PreToolUse"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["hooks"][0]["onFailure"], "block");
        assert_eq!(list[0]["hooks"][0]["timeout"], 9);
    }

    /// An overlay that sets its own `onFailure` is not overridden.
    #[test]
    fn an_overlay_on_failure_is_kept_as_it_is() {
        let mut hooks = json!({
            "PreToolUse": [
                { "matcher": "", "hooks": [{ "type": "command", "command": "g", "onFailure": "block" }] },
                { "matcher": "", "hooks": [{ "type": "command", "command": "g", "onFailure": "continue" }] },
            ]
        });
        dedup_tuned_twins(&mut hooks);
        assert_eq!(hooks["PreToolUse"][0]["hooks"][0]["onFailure"], "continue");
    }

    /// A key that changes what the hook does makes it another hook.
    #[test]
    fn entries_that_differ_by_a_key_other_than_a_tuning_key_stay() {
        let guard = json!({ "type": "command", "command": "guard" });
        for (name, other) in [
            (
                "if",
                json!({ "type": "command", "command": "guard", "if": "Bash(rm *)" }),
            ),
            (
                "async",
                json!({ "type": "command", "command": "guard", "async": true }),
            ),
            ("type", json!({ "type": "mcp_tool", "command": "guard" })),
        ] {
            let mut hooks = json!({
                "PreToolUse": [
                    { "matcher": "Bash", "hooks": [guard.clone()] },
                    { "matcher": "Bash", "hooks": [other] },
                ]
            });
            dedup_tuned_twins(&mut hooks);
            assert_eq!(hooks["PreToolUse"].as_array().unwrap().len(), 2, "{name}");
        }
    }

    #[test]
    fn entries_with_another_matcher_or_command_stay() {
        let mut hooks = json!({
            "PreToolUse": [
                { "matcher": "Bash", "command": "guard" },
                { "matcher": "Write", "command": "guard" },
                { "matcher": "Bash", "command": "other" },
            ]
        });
        let before = hooks.clone();
        dedup_tuned_twins(&mut hooks);
        assert_eq!(hooks, before);
    }

    #[test]
    fn a_doc_that_is_not_an_object_or_a_list_is_left_alone() {
        let mut hooks = json!([1, 2]);
        dedup_tuned_twins(&mut hooks);
        assert_eq!(hooks, json!([1, 2]));
        let mut hooks = json!({ "Stop": "text" });
        dedup_tuned_twins(&mut hooks);
        assert_eq!(hooks, json!({ "Stop": "text" }));
    }

    /// A `native_hooks` fragment that repeats a hook with one key added, as a manifest.
    fn manifest_with_overlay(engine: &str, fragment: &str) -> crate::merge::MergedManifest {
        let mut caps = crate::config::Capabilities::default();
        caps.native_hooks.insert(
            engine.to_string(),
            serde_yaml::from_str::<serde_yaml::Value>(fragment).unwrap(),
        );
        crate::merge::MergedManifest {
            capabilities: caps,
            ..Default::default()
        }
    }

    /// #4218: on Claude Code a `native_hooks` entry that repeats a rendered hook with a timeout
    /// replaces it, and the hook is written once.
    #[test]
    fn a_native_overlay_of_a_rendered_hook_gives_one_claude_code_entry() {
        use crate::adapter::AgentAdapter as _;
        let render = |manifest: &crate::merge::MergedManifest| {
            let out = tempfile::tempdir().unwrap();
            crate::adapter::claude_code::ClaudeCodeAdapter
                .materialize(manifest, out.path())
                .unwrap();
            let text = std::fs::read_to_string(out.path().join("settings.json")).unwrap();
            serde_json::from_str::<serde_json::Value>(&text).unwrap()
        };
        let baseline = render(&crate::merge::MergedManifest::default());
        let rendered = baseline["hooks"]["PreToolUse"][0].clone();
        let id = hook_identity(&rendered).unwrap();
        // The overlay repeats that rendered entry with a timeout on its first command.
        let mut repeated = rendered.clone();
        repeated["hooks"][0]["timeout"] = json!(7);
        let fragment = serde_yaml::to_string(&json!({ "PreToolUse": [repeated] })).unwrap();

        let settings = render(&manifest_with_overlay("claude_code", &fragment));
        let entries = settings["hooks"]["PreToolUse"].as_array().unwrap();
        let same: Vec<&serde_json::Value> = entries
            .iter()
            .filter(|entry| hook_identity(entry).as_ref() == Some(&id))
            .collect();
        assert_eq!(
            same.len(),
            1,
            "one entry for the matcher and commands: {entries:?}"
        );
        assert_eq!(same[0]["hooks"][0]["timeout"], 7, "the overlay entry wins");
        // A rendered fail-closed setting survives an overlay that does not repeat it.
        assert_eq!(
            same[0]["hooks"][0]["onFailure"], rendered["hooks"][0]["onFailure"],
            "the overlay must not drop the rendered onFailure"
        );
    }

    /// #4218: the same for Crush, which has a flat entry.
    #[test]
    fn a_native_overlay_of_a_rendered_hook_gives_one_crush_entry() {
        use crate::adapter::AgentAdapter as _;
        let command =
            crate::adapter::hook_program::hook_command("tmp-guard --engine crush").unwrap();
        let fragment = format!("PreToolUse:\n  - command: {command:?}\n    timeout: 9\n");
        let out = tempfile::tempdir().unwrap();
        crate::adapter::crush::CrushAdapter
            .materialize(&manifest_with_overlay("crush", &fragment), out.path())
            .unwrap();
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(out.path().join("crush.json")).unwrap())
                .unwrap();
        let entries = doc["hooks"]["PreToolUse"].as_array().unwrap();
        let ours: Vec<_> = entries
            .iter()
            .filter(|entry| entry["command"].as_str() == Some(command.as_str()))
            .collect();
        assert_eq!(ours.len(), 1, "one entry for the command: {entries:?}");
        assert_eq!(ours[0]["timeout"], 9, "the overlay entry wins");
    }

    proptest::proptest! {
        // The pass is idempotent, no hook stays twice, and the last entry of a hook decides its
        // timeout.
        #[test]
        fn the_pass_is_idempotent_and_the_last_timeout_wins(
            picks in proptest::collection::vec((0u8..3, 0u8..3, proptest::option::of(0u32..9)), 0..10),
        ) {
            let entries: Vec<serde_json::Value> = picks
                .iter()
                .map(|(m, c, timeout)| {
                    let mut entry = json!({ "matcher": format!("m{m}"), "command": format!("c{c}") });
                    if let Some(timeout) = timeout {
                        entry["timeout"] = json!(timeout);
                    }
                    entry
                })
                .collect();
            let mut hooks = json!({ "E": entries });
            dedup_tuned_twins(&mut hooks);
            let once = hooks.clone();
            dedup_tuned_twins(&mut hooks);
            proptest::prop_assert_eq!(&hooks, &once);
            let list = hooks["E"].as_array().unwrap();
            let forms: Vec<_> = list.iter().map(without_tuning).collect();
            for (i, form) in forms.iter().enumerate() {
                proptest::prop_assert!(!forms[i + 1..].contains(form));
            }
            for entry in list {
                let last = picks
                    .iter()
                    .rev()
                    .find(|(m, c, _)| {
                        entry["matcher"] == format!("m{m}") && entry["command"] == format!("c{c}")
                    })
                    .unwrap();
                proptest::prop_assert_eq!(entry.get("timeout").and_then(|v| v.as_u64()), last.2.map(u64::from));
            }
        }
    }
}
