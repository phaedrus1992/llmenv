//! The per-turn recall reads the session's own project and a fixed list of global topics, and
//! no other project (#2950).
//!
//! A recall with no project filter returns the records of every project, so a fact about one
//! repository reached the turns of another. The topics that hold facts for every project, such as
//! `preferences`, are named in `features.memory[].global_topics`, and only they are read across
//! projects.

use crate::hook_run::action::{Action, RecallQuery, Reply};
use crate::hook_run::mcp_client::McpHttpClient;

/// The records that one global topic recall returns at most, as the main recall of a turn.
const TOPIC_LIMIT: u8 = 10;

/// The recall of each global topic for `text`, across every project.
fn topic_queries(text: &str, topics: &[String], limit: u8) -> Vec<RecallQuery> {
    topics
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .map(|topic| RecallQuery {
            query: text.to_string(),
            topic: Some(topic.to_string()),
            keyword: None,
            project: Some(String::new()),
            limit,
        })
        .collect()
}

/// The records of the global topics, one call per topic. `None` with no topic, an error when
/// every call failed. A call that failed beside one that answered gets an agent notice, because
/// the records of that topic are missing from the turn.
pub(crate) async fn recall(
    client: &McpHttpClient,
    text: &str,
    topics: &[String],
    limit: u8,
) -> Option<anyhow::Result<Reply>> {
    let queries = topic_queries(text, topics, limit);
    if queries.is_empty() {
        return None;
    }
    let mut records = Vec::new();
    let mut answered = 0usize;
    let mut failed = Vec::new();
    let mut cut = None;
    for q in queries {
        let topic = q.topic.clone().unwrap_or_default();
        let found = Action::RecallQuery(q).run(client, "", "").await;
        match found.and_then(Reply::into_records) {
            Ok(found) => {
                answered += 1;
                records.extend(found);
            }
            // A skipped topic is not a failure. With no answer and no failure, all were skipped.
            Err(e) if e.is::<crate::hook_run::recall_breaker::Skipped>() => {}
            // A topic that the budget cut off is not a failure. The first cut is returned if no
            // topic answered, so the caller sees a cut and not a failure.
            Err(e) if e.is::<crate::hook_run::recall_deadline::Cut>() => {
                cut.get_or_insert(e);
            }
            Err(e) => {
                tracing::error!("memory recall of the global topic {topic} failed: {e:#}");
                failed.push((topic, e));
            }
        }
    }
    // The budget notice is recorded here, so a mix of failures and cuts still names the budget.
    if let Some(cut) = cut
        .as_ref()
        .and_then(|e| e.downcast_ref::<crate::hook_run::recall_deadline::Cut>())
    {
        crate::agent_notice::record(cut.notice());
    }
    if answered == 0 && failed.is_empty() {
        return Some(Err(
            cut.unwrap_or_else(|| crate::hook_run::recall_breaker::Skipped.into())
        ));
    }
    if answered == 0 {
        let names: Vec<&str> = failed.iter().map(|(t, _)| t.as_str()).collect();
        let causes: Vec<String> = failed.iter().map(|(t, e)| format!("{t}: {e:#}")).collect();
        return Some(Err(anyhow::anyhow!(
            "memory recall of the global topics {} failed: {}",
            names.join(", "),
            causes.join("; ")
        )));
    }
    // One notice for the turn, with every topic that failed (#4226).
    if !failed.is_empty() {
        let names: Vec<&str> = failed.iter().map(|(topic, _)| topic.as_str()).collect();
        crate::agent_notice::record(partial_notice(&names));
    }
    Some(Ok(Reply::Records(records)))
}

/// The one notice for the global topics whose recall failed while another topic answered.
fn partial_notice(topics: &[&str]) -> String {
    let quoted: Vec<String> = topics.iter().map(|topic| format!("`{topic}`")).collect();
    let (noun, they) = if topics.len() == 1 {
        ("topic", "its")
    } else {
        ("topics", "their")
    };
    format!(
        "llmenv: the memories of the global {noun} {} were skipped this turn: {they} icm recall \
         failed. Fix: run `llmenv doctor` to check the memory server.",
        quoted.join(", ")
    )
}

/// The turn recall actions of the stateless path: an empty `Recall` reads every project, so it is
/// replaced by the global topic recalls, and a project recall gets them beside it.
pub(crate) fn turn_actions(actions: Vec<Action>, text: &str, topics: &[String]) -> Vec<Action> {
    let had_recall = actions.iter().any(|a| matches!(a, Action::Recall(_)));
    let mut out: Vec<Action> = actions
        .into_iter()
        .filter(|a| !matches!(a, Action::Recall(project) if project.is_empty()))
        .collect();
    if had_recall {
        out.extend(
            topic_queries(text, topics, TOPIC_LIMIT)
                .into_iter()
                .map(Action::RecallQuery),
        );
    }
    out
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;

#[cfg(test)]
mod breaker_tests {
    use super::recall;
    use crate::hook_run::mcp_client::McpHttpClient;
    use crate::hook_run::recall_breaker::Skipped;
    use std::time::Duration;

    #[tokio::test]
    async fn an_open_breaker_skips_every_topic_as_one_skip() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("recall-breaker.json");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        std::fs::write(
            &path,
            format!(
                r#"{{"consecutive_failures":0,"open_until_unix":{}}}"#,
                now + 100
            ),
        )?;
        let client =
            McpHttpClient::test_new("http://127.0.0.1:9".to_string(), Duration::from_secs(1))?
                .with_recall_breaker(Some(path));
        let topics = vec!["preferences".to_string(), "style".to_string()];
        let result = recall(&client, "hello", &topics, 5).await;
        let err = result
            .and_then(Result::err)
            .ok_or_else(|| anyhow::anyhow!("expected the skip to be reported"))?;
        assert!(err.is::<Skipped>(), "{err:#}");
        Ok(())
    }
}

#[cfg(test)]
mod cut_tests {
    use super::recall;
    use crate::hook_run::mcp_client::McpHttpClient;
    use crate::hook_run::recall_deadline::{Cut, Deadline};
    use std::time::Duration;

    /// Topics that the budget cut off are a cut and not a failure, so the caller does not count a
    /// failed call.
    #[tokio::test]
    async fn topics_that_the_budget_cut_off_are_reported_as_a_cut() -> anyhow::Result<()> {
        let client =
            McpHttpClient::test_new("http://127.0.0.1:9".to_string(), Duration::from_secs(1))?
                .with_recall_deadline(Some(Deadline::expiring_in(Duration::ZERO)));
        let topics = vec!["preferences".to_string(), "style".to_string()];
        let err = recall(&client, "hello", &topics, 5)
            .await
            .and_then(Result::err)
            .ok_or_else(|| anyhow::anyhow!("expected a cut"))?;
        assert!(err.is::<Cut>(), "{err:#}");
        Ok(())
    }
}

#[cfg(test)]
mod mixed_breaker_tests {
    use super::recall;
    use crate::hook_run::mcp_client::McpHttpClient;
    use crate::hook_run::recall_breaker::Skipped;
    use std::time::Duration;

    #[tokio::test]
    async fn real_failures_are_reported_even_when_later_topics_were_skipped() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        // A dead server: each call is refused at once, so the third failure opens the breaker
        // and the fourth topic is skipped.
        let client =
            McpHttpClient::test_new("http://127.0.0.1:9".to_string(), Duration::from_secs(1))?
                .with_recall_breaker(Some(dir.path().join("recall-breaker.json")));
        let topics: Vec<String> = ["a", "b", "c", "d"].iter().map(|t| t.to_string()).collect();
        let result = recall(&client, "hello", &topics, 5).await;
        let err = result
            .and_then(Result::err)
            .ok_or_else(|| anyhow::anyhow!("expected the failures to be reported"))?;
        assert!(!err.is::<Skipped>(), "{err:#}");
        assert!(err.to_string().contains("global topics"), "{err:#}");
        Ok(())
    }
}

#[cfg(test)]
mod partial_notice_tests {
    use super::partial_notice;

    /// #4226: the topics that failed in one turn are in one notice.
    #[test]
    fn one_topic_and_several_topics_each_give_one_notice() {
        let one = partial_notice(&["preferences"]);
        assert!(
            one.contains("global topic `preferences` were skipped"),
            "{one}"
        );
        let many = partial_notice(&["preferences", "style"]);
        assert!(
            many.contains("global topics `preferences`, `style` were skipped"),
            "{many}"
        );
        assert!(many.contains("their icm recall failed"), "{many}");
        assert!(many.contains("Fix:"), "{many}");
    }
}
