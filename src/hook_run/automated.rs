//! Messages that the engine sends itself fire `UserPromptSubmit` too (#4647).
//! The hook input has no field for this, so the tags in `prompt` are the only mark.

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
pub(super) fn person_text(prompt: &str) -> Option<String> {
    let own = prompt.trim_start().strip_prefix(PEER_LEAD);
    let mut rest = own.unwrap_or(prompt).to_owned();
    for tag in TAGS {
        rest = without_blocks(&rest, tag);
    }
    if rest == prompt {
        return Some(rest);
    }
    // The harness can put its lead line and its note after the text of a person too.
    let rest = rest.replace(PEER_LEAD, "");
    let rest = rest
        .split_once(PEER_NOTE)
        .filter(|(person, _)| !person.trim().is_empty())
        .map_or(rest.as_str(), |(person, _)| person);
    let text = rest.trim();
    (!text.is_empty() && !text.starts_with(PEER_NOTE)).then(|| text.to_owned())
}

/// `text` without each complete `<tag …>…</tag>` block. A closing tag pairs with the nearest
/// opening tag before it, so a tag name that a person mentions stays. One pass, because the sender
/// of a message controls this text. So a tag that a removal joins together stays.
fn without_blocks(text: &str, tag: &str) -> String {
    let close = format!("/{tag}>");
    let mut out = String::with_capacity(text.len());
    // The length of `out` at each opening tag that has no closing tag yet.
    let mut starts = Vec::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('<') {
        out.push_str(before);
        rest = after;
        // A longer tag name, such as `<agent-messages>`, is not this tag.
        let opens = after
            .strip_prefix(tag)
            .is_some_and(|name_end| name_end.starts_with(|c: char| c == '>' || c.is_whitespace()));
        if let Some(tail) = after.strip_prefix(&close)
            && let Some(start) = starts.pop()
        {
            out.truncate(start);
            rest = tail;
            continue;
        }
        if opens {
            starts.push(out.len());
        }
        out.push('<');
    }
    out.push_str(rest);
    out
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

    // The input is large, so a parser that searches the text again for each tag runs for minutes.
    #[test]
    fn stray_closing_tags_stay_when_many_blocks_follow() {
        let stray = "</agent-message>".repeat(2000);
        let blocks = "<agent-message>x</agent-message>".repeat(2000);
        let prompt = format!("{stray}{blocks}");
        assert_eq!(person_text(&prompt).as_deref(), Some(stray.as_str()));
    }

    #[test]
    fn a_tag_that_a_removal_joins_together_stays() {
        let spliced = "<agent-<agent-message></agent-message>message>hi</agent-message>";
        let joined = "<agent-message>hi</agent-message>";
        assert_eq!(person_text(spliced).as_deref(), Some(joined));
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
    fn a_mention_before_a_block_keeps_the_text_between_them() {
        let prompt = format!("what is <task-notification> for?\n{NOTIFICATION}");
        assert_eq!(
            person_text(&prompt).as_deref(),
            Some("what is <task-notification> for?")
        );
    }

    #[test]
    fn a_stray_closing_tag_does_not_hide_a_later_block() {
        let prompt = format!("</task-notification> then\n{NOTIFICATION}");
        assert_eq!(
            person_text(&prompt).as_deref(),
            Some("</task-notification> then")
        );
    }

    #[test]
    fn text_that_a_person_adds_after_the_lead_line_stays() {
        let prompt = "Another Claude session sent a message:\nwhat did it mean?";
        assert_eq!(person_text(prompt).as_deref(), Some("what did it mean?"));
    }

    #[test]
    fn a_harness_message_after_person_text_leaves_that_text_only() {
        let prompt = "check this\nAnother Claude session sent a message:\n<agent-message>x</agent-message>\nThat \"other Claude session\" is an agent.";
        assert_eq!(person_text(prompt).as_deref(), Some("check this"));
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
        fn the_body_of_a_block_never_reaches_the_person_text(
            before in "[a-m]{1,20}",
            body in "[n-z]{1,20}",
            after in "[a-m]{1,20}",
        ) {
            let prompt = format!("{before} <task-notification>{body}</task-notification> {after}");
            let text = person_text(&prompt).unwrap_or_default();
            prop_assert_eq!(text, format!("{before}  {after}"));
        }

        #[test]
        fn any_prompt_is_read_without_a_panic(prompt in "(<|>|/|agent-message|task-notification| |é){0,40}") {
            let _ = person_text(&prompt);
        }
    }
}
