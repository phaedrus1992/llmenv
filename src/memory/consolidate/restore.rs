//! `llmenv memory consolidate --restore`: stores the records of a backup file again.

use std::collections::{BTreeMap, BTreeSet};

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::backup::Backup;
use crate::memory::read;
use crate::memory::recall_json::RecallRecord;
use crate::util::strip_unsafe_chars;

/// What a restore did, as output lines and counts.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Restored {
    pub lines: Vec<String>,
    pub stored: usize,
    pub failed: usize,
}

/// Bring the records of `backup` back. Each summary that replaced records is removed first, when
/// it still has the text that llmenv wrote. A record that is still in the store is left alone.
///
/// # Errors
/// A topic cannot be read. The topics before it are already restored.
pub(super) async fn restore(client: &McpHttpClient, backup: &Backup) -> anyhow::Result<Restored> {
    let mut by_topic: BTreeMap<&str, Vec<&RecallRecord>> = BTreeMap::new();
    for record in &backup.records {
        by_topic.entry(&record.topic).or_default().push(record);
    }
    let mut out = Restored::default();
    for (topic, records) in by_topic {
        let current = read::read_topic(client, topic).await?;
        let mut known: BTreeSet<String> = current.iter().map(|r| r.id.clone()).collect();
        remove_summaries(client, backup, &records, &current, &mut out).await;
        for record in records {
            if known.contains(&record.id) {
                out.lines
                    .push(format!("{}: still in the store", name(record)));
                continue;
            }
            store(client, record, &mut known, &mut out).await;
        }
    }
    Ok(out)
}

fn name(record: &RecallRecord) -> String {
    format!(
        "[{}] {}",
        strip_unsafe_chars(&record.topic),
        strip_unsafe_chars(&record.id)
    )
}

/// Delete the summaries that replaced `records`.
async fn remove_summaries(
    client: &McpHttpClient,
    backup: &Backup,
    records: &[&RecallRecord],
    current: &[RecallRecord],
    out: &mut Restored,
) {
    let merges = backup
        .merges
        .iter()
        .filter(|m| records.iter().any(|r| m.ids.contains(&r.id)));
    for merge in merges {
        // A record of the backup can have the same text as the summary, and it must stay.
        let summary = current
            .iter()
            .find(|r| r.summary == merge.summary && !merge.ids.contains(&r.id));
        let Some(summary) = summary else { continue };
        let args = serde_json::json!({ "id": summary.id });
        match client.call_tool("icm_memory_forget", args).await {
            Ok(_) => out
                .lines
                .push(format!("{}: removed the summary", name(summary))),
            Err(e) => {
                out.failed += 1;
                out.lines.push(format!(
                    "{}: cannot remove the summary: {e:#}",
                    name(summary)
                ));
            }
        }
    }
}

/// Store one record as a new one. `known` holds the ids that the topic had before.
async fn store(
    client: &McpHttpClient,
    record: &RecallRecord,
    known: &mut BTreeSet<String>,
    out: &mut Restored,
) {
    let mut args = serde_json::json!({
        "topic": record.topic,
        "content": record.summary,
        "importance": record.importance,
        "keywords": record.keywords,
    });
    if let Some(raw) = &record.raw_excerpt {
        args["raw_excerpt"] = serde_json::json!(raw);
    }
    let reply = match client.call_tool("icm_memory_store", args).await {
        Ok(reply) => reply,
        Err(e) => {
            out.failed += 1;
            out.lines
                .push(format!("{}: cannot store it: {e:#}", name(record)));
            return;
        }
    };
    // icm joins a record with one that is almost the same, and answers with the id of that one.
    if known.iter().any(|id| reply.contains(id.as_str())) {
        out.lines.push(format!(
            "{}: icm joined it with a memory that is almost the same",
            name(record)
        ));
        return;
    }
    out.stored += 1;
    known.extend(stored_id(&reply));
    if record.raw_excerpt_bytes.is_some() {
        out.lines.push(format!(
            "{}: stored, but the backup holds only the first part of its excerpt",
            name(record)
        ));
    }
}

/// The id in a store reply: `Stored memory: <id>`, or `ok:<id>` from a server in compact mode.
fn stored_id(reply: &str) -> Option<String> {
    let (_, rest) = reply.lines().next()?.split_once(':')?;
    rest.split_whitespace().next().map(str::to_string)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::memory::backup::Merge;
    use crate::memory::test_server::{FakeIcm, record};

    fn parsed(value: serde_json::Value) -> RecallRecord {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn the_id_is_read_from_both_reply_forms() {
        assert_eq!(stored_id("Stored memory: 01A (+2 links)").unwrap(), "01A");
        assert_eq!(stored_id("ok:01A (+1 link)\nmore").unwrap(), "01A");
        assert_eq!(stored_id("done"), None);
    }

    #[tokio::test]
    async fn records_that_were_deleted_are_stored_again() {
        let mut full = record("a", "t", "low", 100);
        full["raw_excerpt"] = serde_json::json!("raw");
        full["raw_excerpt_bytes"] = serde_json::json!(5000);
        let still = record("b", "t", "medium", 100);
        let icm = FakeIcm::start(vec![still.clone()]).await;
        let backup = Backup::new(vec![parsed(full), parsed(still)], Vec::new());
        let out = restore(&icm.client(), &backup).await.unwrap();
        assert_eq!((out.stored, out.failed), (1, 0));
        let text = out.lines.join("\n");
        assert!(
            text.contains("[t] a: stored, but the backup holds"),
            "{text}"
        );
        assert!(text.contains("[t] b: still in the store"), "{text}");
        let calls = icm.calls("icm_memory_store");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["content"], "text of a");
        assert_eq!(calls[0]["importance"], "low");
        assert_eq!(calls[0]["keywords"], serde_json::json!(["k"]));
        assert_eq!(calls[0]["raw_excerpt"], "raw");
    }

    #[tokio::test]
    async fn a_summary_with_changed_text_stays() {
        let mut summary = record("s", "t", "high", 0);
        summary["summary"] = serde_json::json!("merged, then edited");
        let icm = FakeIcm::start(vec![summary]).await;
        let merge = Merge {
            ids: vec!["a".into()],
            summary: "merged".into(),
        };
        let backup = Backup::new(vec![parsed(record("a", "t", "low", 100))], vec![merge]);
        let out = restore(&icm.client(), &backup).await.unwrap();
        assert_eq!(out.stored, 1);
        assert_eq!(icm.ids(), ["s", "new-1"]);
    }

    #[tokio::test]
    async fn a_joined_record_and_a_failed_store_are_named() {
        let mut same = record("s", "t", "high", 0);
        same["summary"] = serde_json::json!("text of a");
        let icm = FakeIcm::start(vec![same]).await;
        let backup = Backup::new(vec![parsed(record("a", "t", "low", 100))], Vec::new());
        let out = restore(&icm.client(), &backup).await.unwrap();
        assert_eq!(out.stored, 0);
        assert!(out.lines[0].contains("icm joined it"), "{:?}", out.lines);
        icm.fail("icm_memory_store");
        let out = restore(&icm.client(), &backup).await.unwrap();
        assert_eq!((out.stored, out.failed), (0, 1));
        assert!(out.lines[0].contains("cannot store it"), "{:?}", out.lines);
    }
}
