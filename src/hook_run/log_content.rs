//! What a hook event writes to the session log: its `(kind, role)` and its `(tool, content)`.

use serde_json::{Value, json};

use super::event::HookEvent;
use crate::session_log::event::EventKind;
use crate::session_log::redact::{redact, redact_value};
use crate::session_log::unseen;

/// Maps a `HookEvent` to its session-log `(kind, role)`. `None` for
/// the lifecycle/memory events (`SessionStart`/`TurnStart`/`SessionEnd`),
/// which `handle_session_log` handles separately.
pub(super) fn event_to_log_kind(event: HookEvent) -> Option<(EventKind, &'static str)> {
    match event {
        HookEvent::UserPromptSubmit => Some((EventKind::Prompt, "user")),
        HookEvent::PreToolUse => Some((EventKind::ToolUse, "tool")),
        HookEvent::PostToolUse => Some((EventKind::ToolResult, "tool")),
        HookEvent::Notification
        | HookEvent::PreCompact
        | HookEvent::PermissionRequest
        | HookEvent::PermissionDenied => Some((EventKind::Notification, "system")),
        HookEvent::Stop | HookEvent::SubagentStop => Some((EventKind::Stop, "assistant")),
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
        HookEvent::UserPromptSubmit => (None, text_field(payload, "prompt")),
        HookEvent::PreToolUse => (
            payload["tool_name"].as_str().map(str::to_owned),
            json_or_empty(&redact_value(&payload["tool_input"])),
        ),
        HookEvent::PostToolUse => (
            payload["tool_name"].as_str().map(str::to_owned),
            json_or_empty(&redact_value(&unseen::strip(
                payload["tool_name"].as_str().unwrap_or_default(),
                &payload["tool_response"],
            ))),
        ),
        HookEvent::Notification => (None, text_field(payload, "message")),
        HookEvent::Stop | HookEvent::SubagentStop => {
            (None, text_field(payload, "last_assistant_message"))
        }
        HookEvent::PreCompact => (
            None,
            payload["trigger"].as_str().unwrap_or_default().to_string(),
        ),
        HookEvent::PermissionRequest | HookEvent::PermissionDenied => (
            payload["tool_name"].as_str().map(str::to_owned),
            permission_record(event, payload).to_string(),
        ),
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

/// The redacted text of a string field of the payload; "" when absent.
fn text_field(payload: &serde_json::Value, name: &str) -> String {
    redact(payload[name].as_str().unwrap_or_default()).into_owned()
}

/// Compact JSON for an object-typed field (tool input/response); "" when absent.
pub(super) fn json_or_empty(v: &serde_json::Value) -> String {
    if v.is_null() {
        String::new()
    } else {
        v.to_string()
    }
}

/// Programs whose second word is a subcommand, such as `git status`. For any other program the log
/// keeps the program name only, because its second word is data and can hold a secret.
const SUBCOMMAND_PROGRAMS: [&str; 14] = [
    "git", "gh", "cargo", "llmenv", "uv", "npm", "pnpm", "docker", "kubectl", "helm", "prek",
    "rustup", "go", "brew",
];

/// Interpreters whose second word is a script path.
const SCRIPT_RUNNERS: [&str; 8] = [
    "bash", "sh", "zsh", "dash", "ksh", "python", "python3", "node",
];

/// The structured `fields` of a session-log event. A permission event holds its record under
/// `permission`, which `llmenv permissions suggest` reads. Any other event has no fields.
pub(crate) fn event_fields(event: HookEvent, payload: &Value) -> Value {
    match event {
        HookEvent::PermissionRequest | HookEvent::PermissionDenied => {
            json!({ "permission": permission_record(event, payload) })
        }
        HookEvent::SessionStart
        | HookEvent::TurnStart
        | HookEvent::SessionEnd
        | HookEvent::PostSession
        | HookEvent::UserPromptSubmit
        | HookEvent::PreToolUse
        | HookEvent::PostToolUse
        | HookEvent::Notification
        | HookEvent::Stop
        | HookEvent::SubagentStop
        | HookEvent::PreCompact
        | HookEvent::PostToolBatch
        | HookEvent::PostToolUseFailure
        | HookEvent::SubagentStart
        | HookEvent::SubagentTask
        | HookEvent::PostModelSwitch => json!({}),
    }
}

/// The record of a permission event (#4286): the mode, the outcome, and the target. The target is
/// the program of a command, plus its subcommand or script path when the program is known, or the
/// file path of a file tool. The log holds no other argument of a command.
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

/// The rule shape of a command: its program, and for a known program its subcommand or script
/// path. The scan stops at the first flag, assignment, quote, or shell operator. A program that is
/// not known keeps its name only, so an argument value never reaches the log.
fn command_shape(command: &str) -> String {
    let mut words = command
        .split_whitespace()
        .take_while(|word| is_plain_word(word));
    let Some(program) = words.next() else {
        return String::new();
    };
    match words.next().filter(|word| keeps_second_word(program, word)) {
        Some(second) => format!("{program} {second}"),
        None => program.to_owned(),
    }
}

fn keeps_second_word(program: &str, word: &str) -> bool {
    if SUBCOMMAND_PROGRAMS.contains(&program) {
        return is_subcommand(word);
    }
    SCRIPT_RUNNERS.contains(&program) && is_plain_script_path(word)
}

/// An absolute path with no pattern character and no `@` or `:`, so that a rule built from it has
/// no wildcard in the path.
fn is_plain_script_path(word: &str) -> bool {
    word.starts_with('/') && !word.contains(['@', ':', '*', '?', '[', ']', '{', '}', '(', ')'])
}

/// Whether `shape` is a program with a subcommand or a script path, as [`command_shape`] writes it
/// for a known program. A shape of any other kind names no program that a rule can name safely.
pub(crate) fn is_known_shape(shape: &str) -> bool {
    let mut words = shape.split(' ');
    match (words.next(), words.next(), words.next()) {
        (Some(program), Some(second), None) => keeps_second_word(program, second),
        _ => false,
    }
}

/// A subcommand is lowercase words joined by `-` or `_`, such as `status` or `hook-run`.
fn is_subcommand(word: &str) -> bool {
    let mut chars = word.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
}

fn is_plain_word(word: &str) -> bool {
    !word.starts_with('-')
        && !word.contains([
            '=', '"', '\'', '$', '`', ';', '|', '&', '<', '>', '(', ')', '*', '?',
        ])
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

    /// The second word of an unknown program is data. It can hold a token, a URL with a password,
    /// or a host, so the log keeps the program name only.
    #[test]
    fn an_unknown_program_keeps_its_name_and_never_its_second_word() {
        assert_eq!(command_shape("curl https://user:tok@host/"), "curl");
        assert_eq!(command_shape("echo sk-live-abc"), "echo");
        assert_eq!(command_shape("cat ~/.ssh/id_rsa"), "cat");
        assert_eq!(command_shape("ssh user@host"), "ssh");
        assert_eq!(command_shape("vault login hvs.XXXX"), "vault");
    }

    #[test]
    fn a_known_program_keeps_a_subcommand_or_a_script_path_only() {
        assert_eq!(command_shape("git sk-Live9 x"), "git");
        assert_eq!(command_shape("gh pr merge 9"), "gh pr");
        assert_eq!(
            command_shape("bash /cfg/skills/s/scripts/x.sh arg"),
            "bash /cfg/skills/s/scripts/x.sh"
        );
        assert_eq!(command_shape("bash x@host:/p"), "bash");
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
        let (tool, content) = event_content(HookEvent::PermissionDenied, &payload);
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
        let (_, content) = event_content(HookEvent::PermissionRequest, &payload);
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
            prop_assert!(shape.split(' ').count() <= 2);
        }

        // The record holds the shape of the command and no argument that follows it.
        #[test]
        fn the_record_target_is_the_shape_and_never_a_later_argument(
            secret in "[A-Za-z0-9]{12,20}",
            flag in "-[a-z]{1,6}",
        ) {
            let command = format!("git status {flag} {secret}");
            let payload = json!({"tool_name": "Bash", "tool_input": {"command": command}});
            let fields = event_fields(HookEvent::PermissionRequest, &payload);
            prop_assert_eq!(&fields["permission"]["target"], "git status");
            prop_assert!(!fields.to_string().contains(&secret), "{}", fields);
        }

        // A program that is not known keeps its name only, whatever follows it.
        #[test]
        fn an_unknown_program_never_keeps_a_second_word(
            program in "[a-z]{3,8}",
            rest in "[ -~]{0,30}",
        ) {
            prop_assume!(!SUBCOMMAND_PROGRAMS.contains(&program.as_str()));
            prop_assume!(!SCRIPT_RUNNERS.contains(&program.as_str()));
            prop_assert_eq!(command_shape(&format!("{program} {rest}")), program);
        }
    }
}
