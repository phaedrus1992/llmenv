//! Tests of the hook merge in `settings.json`.

use super::reconcile_settings;

/// Write `value` to `path`, as an earlier render left it.
fn write_json(path: &std::path::Path, value: &serde_json::Value) {
    std::fs::write(path, serde_json::to_string_pretty(value).expect("test")).expect("test");
}

/// A render that adds a key to an owned hook, as #4062 did with `onFailure`, leaves both shapes in
/// the file unless the old one is replaced, and the guard then runs twice. The sidecar is absent,
/// as on an install from before the change (#4210).
#[test]
fn reconcile_replaces_an_owned_hook_that_changed_shape() {
    let tmp = tempfile::tempdir().expect("test");
    let path = tmp.path().join("settings.json");
    write_json(
        &path,
        &serde_json::json!({
            "hooks": { "PreToolUse": [
                { "matcher": "^Write$", "hooks": [
                    { "type": "command", "command": "tmp-guard" }
                ] },
                { "matcher": "^Write$", "hooks": [
                    { "type": "command", "command": "someone-elses-hook" }
                ] }
            ] }
        }),
    );
    let fresh = serde_json::json!({
        "hooks": { "PreToolUse": [
            { "matcher": "^Write$", "hooks": [
                { "type": "command", "command": "tmp-guard", "onFailure": "block" }
            ] }
        ] }
    });

    let out = reconcile_settings(&path, fresh, None, None).expect("test");

    let entries = out["hooks"]["PreToolUse"].as_array().expect("test");
    let commands: Vec<&str> = entries
        .iter()
        .filter_map(|e| e["hooks"][0]["command"].as_str())
        .collect();
    assert_eq!(
        commands,
        ["someone-elses-hook", "tmp-guard"],
        "the old shape is replaced and the foreign hook stays: {entries:?}"
    );
    let guard = entries
        .iter()
        .find(|e| e["hooks"][0]["command"] == "tmp-guard")
        .expect("test");
    assert_eq!(guard["hooks"][0]["onFailure"], "block");
}

/// A hook entry that holds one `command` at the top level is identified the same way, so a shape
/// change replaces it rather than doubling it (#4210).
#[test]
fn reconcile_replaces_a_flat_command_entry() {
    let tmp = tempfile::tempdir().expect("test");
    let path = tmp.path().join("settings.json");
    write_json(
        &path,
        &serde_json::json!({
            "hooks": { "SessionStart": [{ "command": "llmenv-hook" }] }
        }),
    );
    let fresh = serde_json::json!({
        "hooks": { "SessionStart": [{ "command": "llmenv-hook", "timeout": 5 }] }
    });

    let out = reconcile_settings(&path, fresh, None, None).expect("test");

    let entries = out["hooks"]["SessionStart"].as_array().expect("test");
    assert_eq!(
        entries.len(),
        1,
        "the old shape must be replaced: {entries:?}"
    );
    assert_eq!(entries[0]["timeout"], 5);
}

/// An entry that llmenv cannot read is never removed, because it may not be llmenv's (#4210).
#[test]
fn reconcile_keeps_an_entry_with_an_unreadable_matcher() {
    let tmp = tempfile::tempdir().expect("test");
    let path = tmp.path().join("settings.json");
    write_json(
        &path,
        &serde_json::json!({
            "hooks": { "PreToolUse": [
                { "matcher": 5, "hooks": [{ "type": "command", "command": "tmp-guard" }] }
            ] }
        }),
    );
    let fresh = serde_json::json!({
        "hooks": { "PreToolUse": [
            { "matcher": "^Write$", "hooks": [
                { "type": "command", "command": "tmp-guard", "onFailure": "block" }
            ] }
        ] }
    });

    let out = reconcile_settings(&path, fresh, None, None).expect("test");

    let entries = out["hooks"]["PreToolUse"].as_array().expect("test");
    assert_eq!(entries.len(), 2, "the unreadable entry stays: {entries:?}");
}
