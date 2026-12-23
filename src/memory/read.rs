//! Reads whole topics from the memory server (#4621).
//!
//! ICM has no call that lists memories. A recall is a ranked search with a token budget, and a
//! blank query finds nothing. So llmenv recalls each topic with the topic name as the query, and
//! compares the number of records with the count that icm gives for the topic.
//! rtk-ai/icm has no list call yet; #4622 tracks it.

use std::time::{Duration, Instant};

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::recall_json::{self, RecallRecord};
use crate::memory::topics::{self, TopicCount};

/// The time after which a pass starts no more calls. A call that runs is never cut, because its
/// result would not be known.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StopTime(Option<Instant>);

impl StopTime {
    pub(crate) fn never() -> Self {
        Self(None)
    }

    pub(crate) fn after(limit: Duration) -> Self {
        Self(Instant::now().checked_add(limit))
    }

    pub(crate) fn is_over(self) -> bool {
        self.0.is_some_and(|at| Instant::now() >= at)
    }
}

/// The records of some topics, and what the recall left out.
#[derive(Debug, Default)]
pub(crate) struct TopicRead {
    pub records: Vec<RecallRecord>,
    /// The topics that were read in part, with the number of records that were not read.
    pub partial: Vec<TopicCount>,
    /// The number of topics that were not read before the stop time.
    pub late_topics: usize,
}

impl TopicRead {
    /// The number of records that the recall left out.
    fn unread(&self) -> usize {
        self.partial.iter().map(|t| t.count).sum()
    }

    /// The sentence that says how many records were not read, or `None` when all were.
    pub(crate) fn unread_note(&self) -> Option<String> {
        (!self.partial.is_empty()).then(|| {
            format!(
                "{} more memories in {} topic(s) were not read, because one icm recall returns at \
                 most {} records and {} tokens.",
                self.unread(),
                self.partial.len(),
                recall_json::BUDGET_MAX_LIMIT,
                recall_json::MAX_TOKENS
            )
        })
    }
}

/// Every topic of the store.
///
/// # Errors
/// The call fails, or the reply is not a topic list.
pub(crate) async fn list_topics(client: &McpHttpClient) -> anyhow::Result<Vec<TopicCount>> {
    let reply = client
        .call_tool("icm_memory_list_topics", serde_json::json!({}))
        .await?;
    topics::parse(&reply)
}

/// The recall arguments for one whole topic, across every project.
fn topic_args(topic: &str) -> serde_json::Value {
    serde_json::json!({
        "query": topic,
        "topic": topic,
        "project": "",
        "limit": recall_json::BUDGET_MAX_LIMIT,
        "max_tokens": recall_json::MAX_TOKENS,
        "format": recall_json::FORMAT,
    })
}

/// The records of one topic. icm adds linked records of other topics, so only an equal topic name
/// is kept.
///
/// # Errors
/// The call fails, or the reply is not a list of records.
pub(crate) async fn read_topic(
    client: &McpHttpClient,
    topic: &str,
) -> anyhow::Result<Vec<RecallRecord>> {
    let body = client
        .call_tool("icm_memory_recall", topic_args(topic))
        .await?;
    let mut records = recall_json::parse(&body)?;
    records.retain(|r| r.topic == topic);
    Ok(records)
}

/// The records of each topic in `topics`.
///
/// # Errors
/// A call fails, or a reply is not a list of records.
pub(crate) async fn read_topics(
    client: &McpHttpClient,
    topics: &[TopicCount],
) -> anyhow::Result<TopicRead> {
    read_topics_until(client, topics, StopTime::never()).await
}

/// [`read_topics`], which starts no read after `stop`.
///
/// # Errors
/// As for [`read_topics`].
pub(crate) async fn read_topics_until(
    client: &McpHttpClient,
    topics: &[TopicCount],
    stop: StopTime,
) -> anyhow::Result<TopicRead> {
    let mut read = TopicRead::default();
    for (index, topic) in topics.iter().enumerate() {
        if stop.is_over() {
            read.late_topics = topics.len() - index;
            break;
        }
        let records = read_topic(client, &topic.name).await?;
        let missing = topic.count.saturating_sub(records.len());
        if missing > 0 {
            read.partial.push(TopicCount {
                name: topic.name.clone(),
                count: missing,
            });
        }
        read.records.extend(records);
    }
    Ok(read)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::memory::test_server::{FakeIcm, record};

    #[tokio::test]
    async fn each_topic_is_read_and_the_missing_records_are_counted() {
        let icm = FakeIcm::start(vec![
            record("a1", "context-p", "low", 1),
            record("a2", "context-p", "low", 1),
            record("b1", "decisions-p", "high", 1),
        ])
        .await;
        icm.hide("a2");
        let client = icm.client();
        let topics = list_topics(&client).await.unwrap();
        assert_eq!(topics.len(), 2);
        let read = read_topics(&client, &topics).await.unwrap();
        let ids: Vec<&str> = read.records.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["a1", "b1"]);
        assert_eq!(read.unread(), 1);
        let note = read.unread_note().unwrap();
        assert!(note.starts_with("1 more memories in 1 topic(s)"), "{note}");
    }

    #[tokio::test]
    async fn a_linked_record_of_another_topic_is_left_out() {
        let icm = FakeIcm::start(vec![
            record("a1", "context-p", "low", 1),
            record("x1", "other", "low", 1),
        ])
        .await;
        icm.link("x1");
        let records = read_topic(&icm.client(), "context-p").await.unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, "a1");
    }

    #[tokio::test]
    async fn a_read_goes_on_until_the_stop_time() {
        assert!(!StopTime::never().is_over());
        assert!(!StopTime::after(Duration::from_secs(600)).is_over());
        assert!(StopTime::after(Duration::ZERO).is_over());
        let icm = FakeIcm::start(vec![record("a1", "context-p", "low", 1)]).await;
        let client = icm.client();
        let topics = list_topics(&client).await.unwrap();
        for (limit, read, late) in [(600, 1, 0), (0, 0, 1)] {
            let stop = StopTime::after(Duration::from_secs(limit));
            let out = read_topics_until(&client, &topics, stop).await.unwrap();
            assert_eq!((out.records.len(), out.late_topics), (read, late));
        }
    }

    #[test]
    fn a_full_read_has_no_note() {
        assert_eq!(TopicRead::default().unread_note(), None);
    }

    #[test]
    fn the_query_is_never_blank_and_no_project_is_filtered() {
        let args = topic_args("context-p");
        assert_eq!(args["query"], "context-p");
        assert_eq!(args["topic"], "context-p");
        assert_eq!(args["project"], "");
        assert_eq!(args["limit"], 200);
        assert_eq!(args["max_tokens"], 32_000);
        assert_eq!(args["format"], "json");
    }
}
