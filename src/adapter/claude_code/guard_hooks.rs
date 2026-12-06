//! The `PreToolUse` guards that every Claude Code session registers, with no config gating.

use serde_json::json;

use super::commands::{config_guard_command, hook_run_command, tmp_guard_command};
use super::tools_matcher;

/// Add the guard entries to the `PreToolUse` list of `hooks_by_event`.
///
/// `write_on_failure` writes `onFailure: block` on the /tmp guard, so a run that cannot start
/// blocks the call instead of letting a `/tmp` write through (#4062). Claude Code reads the key
/// from 2.1.295; the caller decides from the detected version.
///
/// # Errors
/// Fails when llmenv cannot name its own program for a hook command.
pub(super) fn register(
    hooks_by_event: &mut std::collections::BTreeMap<String, Vec<serde_json::Value>>,
    write_on_failure: bool,
) -> anyhow::Result<()> {
    let pre = hooks_by_event.entry("PreToolUse".to_string()).or_default();

    // #289: warn the agent when it tries to write inside the managed cache dir.
    // Anchored regex so only exact tool names match, not substrings like BatchEdit.
    // Exits 0 (fail-soft, never blocks the write).
    pre.push(json!({
        "matcher": "^(Write|Edit|MultiEdit)$",
        "hooks": [{ "type": "command", "command": config_guard_command()? }],
    }));

    // #4045: deny a write under /tmp, because nothing cleans it. A separate command, so no other
    // hook layer sees these calls. #4062: a run that cannot start blocks the call on an engine
    // that reads onFailure, because a missing binary must not let a /tmp write through.
    let mut tmp_guard = json!({ "type": "command", "command": tmp_guard_command()? });
    if write_on_failure {
        tmp_guard["onFailure"] = json!("block");
    }
    pre.push(json!({
        "matcher": tools_matcher(&crate::hook_run::tmp_guard::guarded_tools()),
        "hooks": [tmp_guard],
    }));

    // #318: read-once file dedup hook — warn or deny repeated file reads.
    // The hook-run handler in `run_inner` checks `features.read_once.enabled` and returns empty
    // (pass-through) when disabled, so the regex match is the only cost when the feature is off.
    pre.push(json!({
        "matcher": "^Read$",
        "hooks": [{ "type": "command", "command": format!("{} pre_tool_use", hook_run_command()?) }],
    }));
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::super::version::TEST_VERSION;
    use serde_json::Value;

    /// Render `settings.json` with `version` as the detected Claude Code version.
    fn settings_with_version(version: Option<&str>) -> Value {
        TEST_VERSION.with(|v| *v.borrow_mut() = Some(version.map(str::to_string)));
        let tmp = tempfile::tempdir().unwrap();
        super::super::generate_settings_json(tmp.path(), &crate::merge::MergedManifest::default())
            .unwrap();
        let settings =
            serde_json::from_slice(&std::fs::read(tmp.path().join("settings.json")).unwrap())
                .unwrap();
        TEST_VERSION.with(|v| *v.borrow_mut() = None);
        settings
    }

    /// The handler object of the `PreToolUse` entry that runs the /tmp guard.
    fn tmp_guard_handler(settings: &Value) -> Value {
        settings["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e["hooks"][0]["command"]
                    .as_str()
                    .is_some_and(|c| c.contains("tmp-guard --engine claude_code"))
            })
            .expect("a PreToolUse entry runs tmp-guard")["hooks"][0]
            .clone()
    }

    // #4045: the guard loads in every session, so an empty manifest carries it too.
    #[test]
    fn tmp_guard_is_registered_in_every_session_for_the_shell_and_file_tools() {
        let settings = settings_with_version(Some("2.1.300"));
        let entry = settings["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e["hooks"][0]["command"]
                    .as_str()
                    .is_some_and(|c| c.contains("tmp-guard --engine claude_code"))
            })
            .expect("a PreToolUse entry runs tmp-guard");
        assert_eq!(
            entry["matcher"],
            "^(Bash|Monitor|Write|Edit|MultiEdit|NotebookEdit)$"
        );
    }

    // #4062: a missing binary must not let a /tmp write through.
    #[test]
    fn tmp_guard_fails_closed_on_an_engine_that_reads_on_failure() {
        let handler = tmp_guard_handler(&settings_with_version(Some("2.1.300")));
        assert_eq!(handler["onFailure"], "block");
    }

    // An engine before 2.1.295 may reject the key, so it is left out and the guard fails open,
    // with a notice that names the fix.
    #[test]
    fn tmp_guard_has_no_on_failure_on_an_old_engine() {
        let mut handler = Value::Null;
        crate::test_log_capture::capture_logs(|| {
            handler = tmp_guard_handler(&settings_with_version(Some("2.1.294")));
        });
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(handler.get("onFailure").is_none(), "{handler}");
        assert!(notices.contains("does not read onFailure"), "{notices}");
        assert!(notices.contains("Fix: upgrade Claude Code"), "{notices}");
    }

    // An unknown version may be old enough to refuse the settings file, so it gets no key either.
    #[test]
    fn tmp_guard_has_no_on_failure_when_the_version_is_unknown() {
        let mut handler = Value::Null;
        crate::test_log_capture::capture_logs(|| {
            handler = tmp_guard_handler(&settings_with_version(None));
        });
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(handler.get("onFailure").is_none(), "{handler}");
        assert!(notices.contains("version not read"), "{notices}");
    }
}
