//! `llmenv tmp-guard`: deny a tool call that writes under `/tmp` (#4045).
//!
//! The auto-registered `PreToolUse` hook runs this command for the shell tools and the file
//! tools. It reads the call from stdin and prints a deny envelope, or prints nothing to let the
//! call run. The checks are in `hook_run::tmp_guard`.
//!
//! A payload that cannot be read is denied. The stderr of an exit-0 hook does not reach the
//! agent, so an allow would hide that the call was not checked.

use std::io::Read as _;

use crate::hook_run::engine_rules::neutralize_for_engine;
use crate::hook_run::tmp_guard::{deny_reason, unreadable_reason};

/// Run `llmenv tmp-guard`. The command exits 0 in every case. A deny is the envelope on stdout.
pub(super) fn run(engine: &str) {
    let mut stdin_buf = String::new();
    let read = std::io::stdin().read_to_string(&mut stdin_buf);
    let reason = match read {
        Ok(_) => decide(&stdin_buf, engine),
        Err(e) => {
            tracing::error!("llmenv tmp-guard cannot read its stdin: {e}");
            Some(unreadable_reason(&format!(
                "the hook payload cannot be read from stdin ({e})"
            )))
        }
    };
    if let Some(reason) = reason {
        // A deny is the normal result for a write to /tmp, so it is not an error event.
        tracing::warn!("llmenv tmp-guard denied a call: {reason}");
        println!("{}", envelope(&reason));
    }
}

/// The reason to deny the call in `payload` from `engine`, or `None` when the call may run. A
/// payload that is not JSON is denied.
fn decide(payload: &str, engine: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(payload) {
        Ok(mut payload) => {
            // Crush names its tools in lower case, and the check reads the neutral names.
            neutralize_for_engine(engine, Some(&mut payload));
            if engine == "crush" {
                // Crush's file writers that have no neutral name (#4057). Only this guard reads
                // them, so the mapping stays here: the other guards must not see them as a Write.
                // It runs after `neutralize_for_engine`, so a future neutral name for one of them
                // must keep working through this mapping.
                map_crush_file_writers(&mut payload);
                // Crush resolves a relative path against the working folder that it sends.
                absolutize_crush_file_path(&mut payload);
            }
            deny_reason(&payload)
        }
        Err(e) => {
            tracing::error!("llmenv tmp-guard payload is not JSON: {e}");
            Some(unreadable_reason(&format!(
                "the hook payload is not JSON ({e})"
            )))
        }
    }
}

/// Name a Crush call that writes a file as the write that it is, so the file check reads its
/// path. `download` and `lsp_replace_symbol` write `file_path`. `lsp_rename` renames a symbol in
/// the files under its search folder, so that folder is the path to check.
fn map_crush_file_writers(payload: &mut serde_json::Value) {
    let Some(name) = payload.get("tool_name").and_then(|name| name.as_str()) else {
        return;
    };
    let write = match name {
        "download" | "lsp_replace_symbol" => true,
        "lsp_rename" => {
            // The folder is `path`, else the working folder of the session.
            let root = payload
                .pointer("/tool_input/path")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .or_else(|| {
                    payload
                        .get("cwd")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                });
            match root {
                Some(root) => {
                    payload["tool_input"]["file_path"] = serde_json::Value::String(root);
                    true
                }
                None => false,
            }
        }
        _ => false,
    };
    if write {
        payload["tool_name"] = serde_json::Value::String("Write".to_string());
    }
}

/// Make a relative Crush file path absolute against the working folder in the payload, or this
/// process's folder, because Crush joins the two before it writes (#4057).
fn absolutize_crush_file_path(payload: &mut serde_json::Value) {
    let Some(path) = payload
        .pointer("/tool_input/file_path")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
    else {
        return;
    };
    if path.starts_with('/') {
        return;
    }
    let base = payload
        .get("cwd")
        .and_then(serde_json::Value::as_str)
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    if let Some(base) = base {
        let joined = crate::util::normalize_path(&base.join(&path));
        payload["tool_input"]["file_path"] =
            serde_json::Value::String(joined.to_string_lossy().into_owned());
    }
}

/// The `PreToolUse` deny envelope that Claude Code reads.
fn envelope(reason: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    })
    .to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{decide, envelope};

    #[test]
    fn a_tmp_write_gives_a_deny_envelope_that_claude_code_reads() {
        let payload = r#"{"tool_name":"Write","tool_input":{"file_path":"/tmp/x.md"}}"#;
        let out: serde_json::Value =
            serde_json::from_str(&envelope(&decide(payload, "claude_code").unwrap())).unwrap();
        let hook = &out["hookSpecificOutput"];
        assert_eq!(hook["hookEventName"], "PreToolUse");
        assert_eq!(hook["permissionDecision"], "deny");
        assert!(
            hook["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains("Use \"$LLMENV_TMPDIR\" for scratch files, or a `.tmp` folder of the project when it is empty. /tmp is not cleaned up.")
        );
    }

    #[test]
    fn an_allowed_call_prints_nothing() {
        let payload = r#"{"tool_name":"Bash","tool_input":{"command":"ls /tmp"}}"#;
        assert_eq!(decide(payload, "claude_code"), None);
    }

    #[test]
    fn crush_tool_names_are_read_as_the_neutral_names() {
        let write = r#"{"tool_name":"write","tool_input":{"file_path":"/tmp/x.md"}}"#;
        let shell = r#"{"tool_name":"bash","tool_input":{"command":"echo hi > /tmp/x"}}"#;
        assert!(decide(write, "crush").is_some());
        assert!(decide(shell, "crush").is_some());
        // Claude Code never sends a lower-case name, so the name is not a tool that the guard reads.
        assert_eq!(decide(shell, "claude_code"), None);
    }

    #[test]
    fn a_crush_download_to_tmp_is_denied_by_its_file_path() {
        let to_tmp =
            r#"{"tool_name":"download","tool_input":{"url":"https://h/x","file_path":"/tmp/x"}}"#;
        let reason = decide(to_tmp, "crush").unwrap();
        assert!(reason.contains("/tmp/x"), "{reason}");

        let to_home = r#"{"tool_name":"download","tool_input":{"url":"https://h/x","file_path":"/home/me/x"}}"#;
        assert_eq!(decide(to_home, "crush"), None);
    }

    #[test]
    fn a_crush_path_relative_to_a_tmp_folder_is_denied() {
        // Crush joins a relative path to the working folder in the payload.
        let under_tmp = r#"{"tool_name":"download","cwd":"/tmp/scratch","tool_input":{"url":"https://h/x","file_path":"out.bin"}}"#;
        let reason = decide(under_tmp, "crush").unwrap();
        assert!(reason.contains("/tmp/scratch/out.bin"), "{reason}");

        // `..` climbs out of the working folder, into a temp root.
        let climbs =
            r#"{"tool_name":"write","cwd":"/home/me","tool_input":{"file_path":"../../tmp/x"}}"#;
        assert!(decide(climbs, "crush").is_some());

        let elsewhere = r#"{"tool_name":"write","cwd":"/home/me","tool_input":{"file_path":"x"}}"#;
        assert_eq!(decide(elsewhere, "crush"), None);
    }

    #[test]
    fn the_other_crush_file_writers_are_read() {
        let replace = r#"{"tool_name":"lsp_replace_symbol","cwd":"/r","tool_input":{"file_path":"/tmp/x","symbol":"a"}}"#;
        assert!(decide(replace, "crush").is_some());

        let rename = r#"{"tool_name":"lsp_rename","cwd":"/tmp/project","tool_input":{"symbol":"a","new_name":"b"}}"#;
        assert!(decide(rename, "crush").is_some());

        let rename_elsewhere = r#"{"tool_name":"lsp_rename","cwd":"/home/me","tool_input":{"symbol":"a","new_name":"b"}}"#;
        assert_eq!(decide(rename_elsewhere, "crush"), None);
    }

    #[test]
    fn a_crush_file_path_that_is_missing_is_denied() {
        let missing =
            r#"{"tool_name":"download","cwd":"/home/me","tool_input":{"url":"https://h/x"}}"#;
        assert!(decide(missing, "crush").is_some());
    }

    #[test]
    fn another_engine_never_reads_a_download_call() {
        let payload = r#"{"tool_name":"download","tool_input":{"file_path":"/tmp/x"}}"#;
        assert_eq!(decide(payload, "claude_code"), None);
        assert_eq!(decide(payload, "opencode"), None);
    }

    proptest::proptest! {
        /// On Crush, a `download` call is judged exactly as the `write` call that it is.
        #[test]
        fn a_crush_download_is_judged_as_a_write(file_path in "/[a-z0-9/._-]{0,20}") {
            let download = serde_json::json!({
                "tool_name": "download",
                "tool_input": {"url": "https://h/x", "file_path": file_path},
            });
            let write = serde_json::json!({
                "tool_name": "write",
                "tool_input": {"file_path": file_path},
            });
            let a = decide(&download.to_string(), "crush").is_some();
            let b = decide(&write.to_string(), "crush").is_some();
            proptest::prop_assert_eq!(a, b);
        }
    }

    #[test]
    fn a_payload_that_is_not_json_is_denied_with_the_cause() {
        let reason = decide("not json", "claude_code").unwrap();
        assert!(reason.contains("the hook payload is not JSON"), "{reason}");
        assert!(reason.contains("cannot be checked"), "{reason}");
    }
}
