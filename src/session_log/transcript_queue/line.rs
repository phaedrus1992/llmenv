//! One event in a queue file.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::session_log::event::SessionLogEvent;

/// The longest line of a queue file.
pub(crate) const MAX_LINE_BYTES: usize = 64 * 1024;
const CUT_MARK: &str = " [cut by llmenv: the event is larger than a queue line]";

/// An event with all that the sender needs, so that it needs no working folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Line {
    /// The engine session id.
    pub(crate) session: String,
    pub(crate) event: SessionLogEvent,
    #[serde(default)]
    pub(crate) project: Option<String>,
    pub(crate) adapter: String,
    /// The metadata of a transcript that the sender starts for this session.
    pub(crate) start: Value,
}

impl Line {
    /// The line as one JSON text of at most [`MAX_LINE_BYTES`], with no line end. A larger event
    /// loses `trace_fields`, then `fields`, and then the end of `content`.
    pub(crate) fn encode(mut self) -> serde_json::Result<String> {
        let mut text = serde_json::to_string(&self)?;
        if text.len() < MAX_LINE_BYTES {
            return Ok(text);
        }
        self.event.trace_fields = None;
        text = serde_json::to_string(&self)?;
        if text.len() < MAX_LINE_BYTES {
            return Ok(text);
        }
        self.event.fields = Value::Null;
        text = serde_json::to_string(&self)?;
        if text.len() < MAX_LINE_BYTES {
            return Ok(text);
        }
        let full = std::mem::take(&mut self.event.content);
        let mut keep = full.len().min(MAX_LINE_BYTES);
        loop {
            keep = full.floor_char_boundary(keep);
            self.event.content = format!("{}{CUT_MARK}", &full[..keep]);
            text = serde_json::to_string(&self)?;
            if text.len() < MAX_LINE_BYTES || keep == 0 {
                return Ok(text);
            }
            // JSON escapes can make the text several times longer than the content.
            keep = keep * 3 / 4;
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
pub(crate) mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::session_log::event::{EventKind, EventScope};

    pub(crate) fn line(content: &str) -> Line {
        Line {
            session: "s".to_string(),
            event: SessionLogEvent {
                ts: "2026-12-22T17:02:11Z".to_string(),
                kind: EventKind::ToolUse,
                scope: EventScope::AgentSession,
                role: "tool".to_string(),
                tool_name: Some("Bash".to_string()),
                tokens: None,
                level: None,
                content: content.to_string(),
                fields: serde_json::json!({ "a": 1 }),
                trace_fields: Some(serde_json::json!({ "b": 2 })),
            },
            project: Some("p".to_string()),
            adapter: "claude_code".to_string(),
            start: Value::Null,
        }
    }

    #[test]
    fn a_small_event_keeps_every_field() {
        let text = line("ls").encode().unwrap();
        assert_eq!(serde_json::from_str::<Line>(&text).unwrap(), line("ls"));
    }

    #[test]
    fn a_large_event_is_cut_to_one_line_with_a_mark() {
        let text = line(&"é\n".repeat(200_000)).encode().unwrap();
        assert!(text.len() < MAX_LINE_BYTES && !text.contains('\n'));
        let back: Line = serde_json::from_str(&text).unwrap();
        assert!(back.event.content.ends_with(CUT_MARK));
        assert!(back.event.content.len() > MAX_LINE_BYTES / 4);
        assert!(back.event.trace_fields.is_none());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]
        #[test]
        fn any_content_fits_in_one_line(unit in "\\PC{1,8}|[\u{0}-\u{1f}]{1,4}", n in 1usize..40_000) {
            let text = line(&unit.repeat(n)).encode().unwrap();
            prop_assert!(text.len() < MAX_LINE_BYTES);
            prop_assert!(serde_json::from_str::<Line>(&text).is_ok());
        }
    }
}
