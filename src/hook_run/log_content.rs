//! What a hook event writes to the session log: its `(kind, role)` and its `(tool, content)`.

use serde_json::{Value, json};

use super::event::HookEvent;
use crate::session_log::event::EventKind;

/// Maps a `HookEvent` to its session-log `(kind, role)`. `None` for
/// the lifecycle/memory events (`SessionStart`/`TurnStart`/`SessionEnd`),
/// which `handle_session_log` handles separately.
pub(super) fn event_to_log_kind(event: HookEvent) -> Option<(EventKind, &'static str)> {
    match event {
        HookEvent::UserPromptSubmit => Some((EventKind::Prompt, "user")),
        HookEvent::PreToolUse => Some((EventKind::ToolUse, "tool")),
        HookEvent::PostToolUse => Some((EventKind::ToolResult, "tool")),
        HookEvent::Notification => Some((EventKind::Notification, "system")),
        HookEvent::Stop | HookEvent::SubagentStop => Some((EventKind::Stop, "assistant")),
        HookEvent::PreCompact => Some((EventKind::Notification, "system")),
        HookEvent::PermissionRequest | HookEvent::PermissionDenied => {
            Some((EventKind::Notification, "system"))
        }
        HookEvent::SessionStart | HookEvent::TurnStart | HookEvent::SessionEnd => None,
        HookEvent::PostSession => None, // consolidation runs as a separate step
        HookEvent::PostToolBatch
        | HookEvent::PostToolUseFailure
        | HookEvent::SubagentStart
        | HookEvent::SubagentTask
        | HookEvent::PostModelSwitch => None,
    }
}

/// Extract `(tool_name, content)` for a hook event from Claude's hook stdin
/// payload. Field names per the Claude Code hooks reference: prompt text on
/// `UserPromptSubmit` is `prompt`; tool calls carry `tool_name` +
/// `tool_input` (`PreToolUse`) or `tool_input` + `tool_response`
/// (`PostToolUse`); `Notification` carries `message`; `Stop`/`SubagentStop`
/// carry `last_assistant_message`; `PreCompact` carries `trigger`. The two permission events
/// carry `tool_name`, `tool_input`, and `permission_mode`.
pub(super) fn event_content(
    event: HookEvent,
    payload: &serde_json::Value,
) -> (Option<String>, String) {
    match event {
        HookEvent::UserPromptSubmit => (
            None,
            payload["prompt"].as_str().unwrap_or_default().to_string(),
        ),
        HookEvent::PreToolUse => (
            payload["tool_name"].as_str().map(str::to_owned),
            json_or_empty(&payload["tool_input"]),
        ),
        HookEvent::PostToolUse => (
            payload["tool_name"].as_str().map(str::to_owned),
            json_or_empty(&payload["tool_response"]),
        ),
        HookEvent::Notification => (
            None,
            payload["message"].as_str().unwrap_or_default().to_string(),
        ),
        HookEvent::Stop | HookEvent::SubagentStop => (
            None,
            payload["last_assistant_message"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        ),
        HookEvent::PreCompact => (
            None,
            payload["trigger"].as_str().unwrap_or_default().to_string(),
        ),
        HookEvent::PermissionRequest | HookEvent::PermissionDenied => {
            permission_content(event, payload)
        }
        HookEvent::SessionStart
        | HookEvent::TurnStart
        | HookEvent::SessionEnd
        | HookEvent::PostSession
        | HookEvent::PostToolBatch
        | HookEvent::PostToolUseFailure
        | HookEvent::SubagentStart
        | HookEvent::SubagentTask
        | HookEvent::PostModelSwitch => (None, String::new()),
    }
}

/// Compact JSON for an object-typed field (tool input/response); "" when absent.
pub(super) fn json_or_empty(v: &serde_json::Value) -> String {
    if v.is_null() {
        String::new()
    } else {
        v.to_string()
    }
}

/// The most words of a command that the log keeps. Two words name the rule shape, such as
/// `git commit` or `llmenv task`.
const MAX_SHAPE_WORDS: usize = 2;

/// `(tool, content)` of a permission event (#4286). The content is a JSON object with the mode,
/// the outcome, and the target. The target is the rule shape of a command, or the file path of a
/// file tool, so the log holds no argument of a command and no secret value.
fn permission_content(event: HookEvent, payload: &Value) -> (Option<String>, String) {
    (
        payload["tool_name"].as_str().map(str::to_owned),
        permission_record(event, payload).to_string(),
    )
}

/// The structured `fields` of a session-log event. A permission event holds its record under
/// `permission`, which `llmenv permissions suggest` reads. Any other event has no fields.
pub(super) fn event_fields(event: HookEvent, payload: &Value) -> Value {
    match event {
        HookEvent::PermissionRequest | HookEvent::PermissionDenied => {
            json!({ "permission": permission_record(event, payload) })
        }
        _ => json!({}),
    }
}

fn permission_record(event: HookEvent, payload: &Value) -> Value {
    let outcome = if event == HookEvent::PermissionDenied {
        "denied"
    } else {
        "prompted"
    };
    let input = &payload["tool_input"];
    let target = match input["command"].as_str() {
        Some(command) => command_shape(command),
        None => input["file_path"].as_str().unwrap_or_default().to_owned(),
    };
    json!({
        "mode": payload["permission_mode"].as_str().unwrap_or_default(),
        "outcome": outcome,
        "target": target,
    })
}

/// The leading plain words of a command, at most [`MAX_SHAPE_WORDS`]. The scan stops at the
/// first flag, assignment, quote, or shell operator, so an argument value never reaches the log.
fn command_shape(command: &str) -> String {
    command
        .split_whitespace()
        .take_while(|word| is_plain_word(word))
        .take(MAX_SHAPE_WORDS)
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_plain_word(word: &str) -> bool {
    !word.starts_with('-')
        && !word.contains(['=', '"', '\'', '$', '`', ';', '|', '&', '<', '>', '(', ')'])
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_command_keeps_its_rule_shape_and_drops_its_arguments() {
        assert_eq!(command_shape("git commit -m \"fix\""), "git commit");
        assert_eq!(command_shape("llmenv task start slug"), "llmenv task");
        assert_eq!(
            command_shape("curl -H 'Authorization: Bearer s3cret' u"),
            "curl"
        );
    }

    #[test]
    fn a_command_that_starts_with_an_assignment_leaves_no_shape() {
        assert_eq!(command_shape("TOKEN=s3cret curl https://x"), "");
    }

    #[test]
    fn a_denied_bash_call_records_mode_outcome_and_shape_only() {
        let payload = json!({
            "tool_name": "Bash",
            "permission_mode": "auto",
            "tool_input": {"command": "gh pr merge 9 --repo a/b"},
            "reason": "Classifier unavailable",
        });
        let (tool, content) = permission_content(HookEvent::PermissionDenied, &payload);
        assert_eq!(tool.as_deref(), Some("Bash"));
        let value: Value = serde_json::from_str(&content).unwrap_or_default();
        assert_eq!(value["mode"], "auto");
        assert_eq!(value["outcome"], "denied");
        assert_eq!(value["target"], "gh pr");
        assert!(!content.contains("Classifier"), "{content}");
    }

    /// `llmenv permissions suggest` reads `fields.permission.{outcome,target}`.
    #[test]
    fn the_permission_fields_hold_the_shape_that_the_report_reads() {
        let payload = json!({
            "tool_name": "Bash",
            "permission_mode": "acceptEdits",
            "tool_input": {"command": "git status --short"},
        });
        let fields = event_fields(HookEvent::PermissionRequest, &payload);
        assert_eq!(fields["permission"]["outcome"], "prompted");
        assert_eq!(fields["permission"]["target"], "git status");
        assert_eq!(fields["permission"]["mode"], "acceptEdits");
        assert_eq!(event_fields(HookEvent::PreToolUse, &payload), json!({}));
    }

    #[test]
    fn a_request_for_a_file_tool_records_the_path() {
        let payload = json!({
            "tool_name": "Edit",
            "permission_mode": "acceptEdits",
            "tool_input": {"file_path": "/work/a.rs", "new_string": "secret"},
        });
        let (_, content) = permission_content(HookEvent::PermissionRequest, &payload);
        assert!(content.contains("\"outcome\":\"prompted\""), "{content}");
        assert!(content.contains("/work/a.rs"), "{content}");
        assert!(!content.contains("secret"), "{content}");
    }

    proptest! {
        // The shape never holds a character that starts an argument value.
        #[test]
        fn the_shape_never_holds_an_argument_marker(command in ".{0,60}") {
            let shape = command_shape(&command);
            prop_assert!(!shape.contains(['=', '"', '\'', '$', '`']), "{}", shape);
            prop_assert!(shape.split(' ').count() <= MAX_SHAPE_WORDS);
        }
    }
}
