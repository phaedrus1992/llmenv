//! Doctor's `Memory growth:` section: warns before the data of the memory server becomes a
//! problem (#4410). Each check is one call to the server.

use std::time::Duration;

use super::{CheckLevel, print_check};
use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::safe_error;
use crate::memory::topics::TopicCount;

/// ICM writes a transcript slower with each row, and the writes time out near 500,000 messages
/// (rtk-ai/icm#571).
const MAX_TRANSCRIPT_MESSAGES: u64 = 400_000;
/// The cleanup job keeps 90 days at most. A week more allows for a few missed runs.
const MAX_TRANSCRIPT_DAYS: i64 = 97;
/// A topic above this size possibly does not fit in one recall.
const MAX_TOPIC_MEMORIES: usize = 100;
/// The number of large topics that the warning names.
const NAMED_TOPICS: usize = 3;
/// The statistics read every transcript row, which can take seconds on a large store.
const CALL_TIMEOUT: Duration = Duration::from_secs(10);

/// `icm transcript prune` is a command of the server host, with no MCP tool (rtk-ai/icm#604).
const PRUNE: &str = "On the server host, back up the database. Then run \
                     `icm transcript prune --older-than <DAYS> --dry-run` with icm 0.11.12 or later, \
                     and remove `--dry-run` to delete";

const DOCS: &str = "https://phaedrus1992.github.io/llmenv/docs/mcp#icm-growth";

/// The verdict on an `icm_transcript_stats` reply. `cleaned` is true when a cleanup job is
/// expected on the server, so an old message is a sign that it does not run.
fn transcript_checks(
    reply: anyhow::Result<String>,
    cleaned: bool,
    now: jiff::Timestamp,
) -> Vec<(CheckLevel, String)> {
    let warn = |text: String| vec![(CheckLevel::Warn, text)];
    let reply = match reply {
        Ok(reply) => reply,
        Err(e) => {
            return warn(format!(
                "cannot read the transcript statistics: {}. The transcript store is possibly too \
                 large. Fix: check the memory server, then delete old transcripts. {PRUNE} ({DOCS}).",
                safe_error(&e)
            ));
        }
    };
    let stats: serde_json::Value = serde_json::from_str(&reply).unwrap_or_default();
    let Some(messages) = stats["total_messages"].as_u64() else {
        return warn(
            "cannot read the transcript statistics: the reply has no total_messages. Fix: check \
             the icm version."
                .to_string(),
        );
    };
    let mut checks = vec![if messages > MAX_TRANSCRIPT_MESSAGES {
        (
            CheckLevel::Warn,
            format!(
                "ICM holds {messages} transcript messages, more than {MAX_TRANSCRIPT_MESSAGES}. \
                 Its writes time out near 500000. Fix: delete old transcripts. {PRUNE} ({DOCS})."
            ),
        )
    } else {
        (
            CheckLevel::Pass,
            format!("transcripts: {messages} messages"),
        )
    }];
    let oldest = stats["oldest"]
        .as_str()
        .filter(|_| cleaned)
        .and_then(|text| text.parse::<jiff::Timestamp>().ok());
    if let Some(oldest) = oldest {
        let days = now.duration_since(oldest).as_hours() / 24;
        if days > MAX_TRANSCRIPT_DAYS {
            checks.push((
                CheckLevel::Warn,
                format!(
                    "the oldest transcript message is {days} days old, more than \
                     {MAX_TRANSCRIPT_DAYS}, so the cleanup job on the memory server probably does \
                     not run. Fix: check that job ({DOCS})."
                ),
            ));
        }
    }
    checks
}

/// The verdict on the size of the topics.
fn topic_check(topics: anyhow::Result<Vec<TopicCount>>) -> (CheckLevel, String) {
    let topics = match topics {
        Ok(topics) => topics,
        Err(e) => {
            return (
                CheckLevel::Warn,
                format!(
                    "cannot read the memory topics: {}. Fix: check the memory server.",
                    safe_error(&e)
                ),
            );
        }
    };
    let total = topics.len();
    let mut large: Vec<TopicCount> = topics
        .into_iter()
        .filter(|t| t.count > MAX_TOPIC_MEMORIES)
        .collect();
    if large.is_empty() {
        return (
            CheckLevel::Pass,
            format!("topics: {total}, none with more than {MAX_TOPIC_MEMORIES} memories"),
        );
    }
    large.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    let names: Vec<String> = large
        .iter()
        .take(NAMED_TOPICS)
        .map(|t| format!("{} ({})", crate::util::strip_unsafe_chars(&t.name), t.count))
        .collect();
    (
        CheckLevel::Warn,
        format!(
            "{} topic(s) hold more than {MAX_TOPIC_MEMORIES} memories, so one recall \
             possibly cannot return the whole topic. The largest: {}. Fix: run `llmenv memory consolidate <topic>`.",
            large.len(),
            names.join(", ")
        ),
    )
}

/// Print the section. `url` is the address of the active memory server, `transcripts` says
/// whether llmenv records transcripts, and `cleaned` is as in [`transcript_checks`].
pub(super) fn run_doctor_memory_growth(
    use_color: bool,
    url: String,
    transcripts: bool,
    cleaned: bool,
) {
    let pass = super::super::doctor_pass(use_color);
    let warn = super::super::doctor_warning(use_color);
    let info = super::super::doctor_info(use_color);
    eprintln!();
    eprintln!("Memory growth:");
    let checks = McpHttpClient::new(url, CALL_TIMEOUT).and_then(|client| {
        crate::memory::blocking(async || {
            let topics = crate::memory::read::list_topics(&client).await;
            // A server that does not answer the small call would only cost a second timeout.
            let answers = topics.is_ok();
            let mut checks = vec![topic_check(topics)];
            if transcripts && answers {
                let reply = client
                    .call_tool("icm_transcript_stats", serde_json::json!({}))
                    .await;
                checks.extend(transcript_checks(reply, cleaned, jiff::Timestamp::now()));
            } else if transcripts {
                checks.push((
                    CheckLevel::Warn,
                    "the transcript statistics were not read, because the topic list failed. Fix: \
                     correct the topic problem first, then run `llmenv doctor` again."
                        .to_string(),
                ));
            }
            Ok(checks)
        })
    });
    match checks {
        Ok(checks) => {
            for check in checks {
                print_check(check, &pass, &warn, &info);
            }
        }
        Err(e) => eprintln!("{warn} memory growth check skipped: {e:#}"),
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    fn now() -> jiff::Timestamp {
        "2026-12-22T00:00:00Z".parse().unwrap()
    }

    fn stats(messages: u64, oldest: &str) -> anyhow::Result<String> {
        Ok(format!(
            r#"{{"total_sessions":2,"total_messages":{messages},"oldest":"{oldest}"}}"#
        ))
    }

    fn topic(name: &str, count: usize) -> TopicCount {
        TopicCount {
            name: name.into(),
            count,
        }
    }

    #[test]
    fn too_many_messages_names_the_prune_command() {
        let reply = Ok(r#"{"total_messages":400001}"#.to_owned());
        let checks = transcript_checks(reply, false, jiff::Timestamp::UNIX_EPOCH);
        let text = &checks[0].1;
        assert!(
            text.contains("icm transcript prune --older-than <DAYS> --dry-run"),
            "{text}"
        );
    }

    #[test]
    fn the_message_count_warns_above_the_limit() {
        let level = |n| transcript_checks(stats(n, "2026-12-21T00:00:00Z"), true, now())[0].0;
        assert_eq!(level(400_000), CheckLevel::Pass);
        assert_eq!(level(400_001), CheckLevel::Warn);
    }

    #[test]
    fn an_old_message_warns_only_where_a_cleanup_job_is_expected() {
        let old = "2026-09-15T00:00:00.123456789Z";
        let checks = transcript_checks(stats(1, old), true, now());
        assert_eq!(checks.len(), 1, "97 days is still in the limit: {checks:?}");
        let old = "2026-09-14T00:00:00Z";
        let checks = transcript_checks(stats(1, old), true, now());
        assert_eq!(checks[1].0, CheckLevel::Warn);
        assert!(checks[1].1.contains("99 days old"), "{checks:?}");
        assert_eq!(transcript_checks(stats(1, old), false, now()).len(), 1);
    }

    #[test]
    fn an_empty_store_passes_and_a_bad_reply_warns() {
        let empty = Ok(r#"{"total_messages":0,"oldest":null}"#.to_string());
        let checks = transcript_checks(empty, true, now());
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].0, CheckLevel::Pass);
        for bad in [Ok("text".to_string()), Err(anyhow::anyhow!("timed out"))] {
            let checks = transcript_checks(bad, true, now());
            assert_eq!(checks[0].0, CheckLevel::Warn);
            assert!(checks[0].1.contains("Fix:"), "{checks:?}");
        }
    }

    // The server writes a part of the error text.
    #[test]
    fn an_error_cannot_send_a_terminal_escape() {
        let bad = || anyhow::anyhow!("down\u{1b}[2J");
        let (_, topics) = topic_check(Err(bad()));
        let transcripts = transcript_checks(Err(bad()), true, now());
        for text in [&topics, &transcripts[0].1] {
            assert!(
                text.contains("down") && !text.contains('\u{1b}'),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_three_largest_topics_are_named() {
        let (level, _) = topic_check(Ok(vec![topic("a", 100)]));
        assert_eq!(level, CheckLevel::Pass);
        let (level, text) = topic_check(Ok(vec![
            topic("a", 101),
            topic("b", 300),
            topic("c", 5),
            topic("d", 200),
            topic("e", 150),
        ]));
        assert_eq!(level, CheckLevel::Warn);
        assert!(text.starts_with("4 topic(s)"), "{text}");
        assert!(
            text.contains("The largest: b (300), d (200), e (150). Fix:"),
            "{text}"
        );
        assert_eq!(
            topic_check(Err(anyhow::anyhow!("down"))).0,
            CheckLevel::Warn
        );
    }
}
