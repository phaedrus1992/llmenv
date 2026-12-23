//! Messages that the engine sends itself fire `UserPromptSubmit` too (#4647).
//! The hook input has no field for this, so the tags in `prompt` are the only mark.

use std::borrow::Cow;

const TAGS: [&str; 3] = [
    "task-notification",
    "agent-message",
    "cross-session-message",
];
/// The harness puts this line before a message from another session or agent.
const PEER_LEAD: &str = "Another Claude session sent a message:";
/// The harness puts a note that starts like this after such a message.
const PEER_NOTE: &str = "That \"other Claude session\"";

/// The part of `prompt` that a person wrote, or `None` for an automated message.
pub(super) fn person_text(prompt: &str) -> Option<Cow<'_, str>> {
    if prompt.trim_start().starts_with(PEER_LEAD) {
        return None;
    }
    let mut rest = Cow::Borrowed(prompt);
    let mut removed = false;
    for tag in TAGS {
        while let Some(shorter) = without_block(&rest, tag) {
            rest = Cow::Owned(shorter);
            removed = true;
        }
    }
    if !removed {
        return Some(rest);
    }
    let text = rest.trim();
    if text.is_empty() || text.starts_with(PEER_NOTE) {
        return None;
    }
    Some(Cow::Owned(text.to_string()))
}

/// `text` without its first complete `<tag …>…</tag>` block, or `None` when it has none.
fn without_block(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let (start, after) = text.match_indices(&open).find_map(|(at, _)| {
        let after = text.get(at + open.len()..)?;
        // A longer tag name, such as `<agent-messages>`, is not this tag.
        after
            .starts_with(|c: char| c == '>' || c.is_whitespace())
            .then_some((at, after))
    })?;
    let (_, tail) = after.split_once(&close)?;
    Some(format!("{}{tail}", text.get(..start)?))
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::person_text;
    use proptest::prelude::*;

    const NOTIFICATION: &str = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n</task-notification>";

    #[test]
    fn a_person_message_is_unchanged() {
        assert_eq!(person_text("fix the bug").as_deref(), Some("fix the bug"));
    }

    #[test]
    fn a_task_notification_is_automated() {
        assert_eq!(person_text(NOTIFICATION), None);
    }

    #[test]
    fn a_message_from_another_session_is_automated() {
        let bare = "<cross-session-message from=\"a\">done</cross-session-message>";
        let wrapped = "Another Claude session sent a message:\n<agent-message from=\"a\">\ndone\n</agent-message>\n\nThat \"other Claude session\" is an agent.";
        let unlead = "<agent-message from=\"a\">done</agent-message>\nThat \"other Claude session\" is an agent.";
        assert_eq!(person_text(bare), None);
        assert_eq!(person_text(wrapped), None);
        assert_eq!(person_text(unlead), None);
    }

    #[test]
    fn a_mixed_message_keeps_the_person_text_only() {
        let mixed = format!("check this\n{NOTIFICATION}\n{NOTIFICATION}\nthen merge");
        let text = person_text(&mixed).expect("a person wrote part of it");
        assert_eq!(text, "check this\n\n\nthen merge");
    }

    #[test]
    fn a_tag_name_in_a_sentence_is_not_a_block() {
        for prompt in [
            "what is <task-notification>?",
            "see <task-notifications></task-notification>",
        ] {
            assert_eq!(person_text(prompt).as_deref(), Some(prompt));
        }
    }

    proptest! {
        #[test]
        fn text_without_a_tag_is_never_changed(prompt in "[^<]{1,200}") {
            prop_assume!(!prompt.trim_start().starts_with("Another Claude session"));
            let text = person_text(&prompt);
            prop_assert_eq!(text.as_deref(), Some(prompt.as_str()));
        }

        #[test]
        fn any_prompt_is_read_without_a_panic(prompt in "(<|>|/|agent-message|task-notification| |é){0,40}") {
            let _ = person_text(&prompt);
        }
    }
}
