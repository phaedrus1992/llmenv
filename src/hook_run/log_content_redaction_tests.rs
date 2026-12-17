//! The session log holds no known secret form from the four content sites (#4296).

use serde_json::json;

use super::event::HookEvent;
use super::log_content::event_content;

const BEARER: &str = "abc123DEF456ghi789";
const URL_PASSWORD: &str = "hunter2pass";

fn github_token() -> String {
    format!("ghp_{}", "a1B2".repeat(9))
}

#[test]
fn a_bash_command_logs_no_bearer_token_url_password_or_github_token() {
    let command = format!(
        "curl -H 'Authorization: Bearer {BEARER}' https://bob:{URL_PASSWORD}@example.com/x \
         && GH_TOKEN={} gh api /user",
        github_token()
    );
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": command}});
    let (tool, content) = event_content(HookEvent::PreToolUse, &payload);
    assert_eq!(tool.as_deref(), Some("Bash"));
    for secret in [BEARER, URL_PASSWORD, &github_token()] {
        assert!(!content.contains(secret), "{secret} leaked: {content}");
    }
    assert!(
        content.contains("curl"),
        "the command stays readable: {content}"
    );
}

#[test]
fn a_tool_response_logs_no_secret() {
    let payload =
        json!({"tool_name": "Bash", "tool_response": {"stdout": "API_SECRET=topsecretvalue1"}});
    let (_, content) = event_content(HookEvent::PostToolUse, &payload);
    assert!(!content.contains("topsecretvalue1"), "{content}");
}

#[test]
fn a_prompt_logs_no_secret() {
    let payload = json!({"prompt": format!("use token {} to push", github_token())});
    let (_, content) = event_content(HookEvent::UserPromptSubmit, &payload);
    assert!(!content.contains(&github_token()), "{content}");
    assert!(content.contains("to push"), "{content}");
}

#[test]
fn a_notification_logs_no_secret() {
    let payload = json!({"message": format!("pushing with {}", github_token())});
    let (_, content) = event_content(HookEvent::Notification, &payload);
    assert!(!content.contains(&github_token()), "{content}");
}

#[test]
fn a_token_after_a_newline_in_a_tool_response_is_not_logged() {
    let payload = json!({
        "tool_name": "Bash",
        "tool_response": {"stdout": format!("done\n{}", github_token())},
    });
    let (_, content) = event_content(HookEvent::PostToolUse, &payload);
    assert!(!content.contains(&github_token()), "{content}");
}

#[test]
fn an_assistant_message_logs_no_secret_on_stop_and_subagent_stop() {
    let payload = json!({"last_assistant_message": format!("Authorization: Bearer {BEARER}")});
    for event in [HookEvent::Stop, HookEvent::SubagentStop] {
        let (_, content) = event_content(event, &payload);
        assert!(!content.contains(BEARER), "{content}");
    }
}
