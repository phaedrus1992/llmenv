//! `llmenv memory consolidate --restore`: stores the records of a backup file again.

use std::collections::{BTreeMap, BTreeSet};

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::backup::{Backup, Merge};
use crate::memory::recall_json::RecallRecord;
use crate::memory::topics::TopicCount;
use crate::memory::{read, safe_error};
use crate::util::strip_unsafe_chars;

/// What a restore did, as output lines and counts.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Restored {
    pub lines: Vec<String>,
    pub stored: usize,
    pub failed: usize,
}

/// Bring the records of `backup` back. Each summary that replaced records is removed first, when
/// it still has the id and the text that the backup names. A record that is still in the store is
/// left alone.
///
/// A topic that cannot be read is counted as failed, and the others continue, so the output names
/// everything that the run changed.
///
/// # Errors
/// The topics of the store cannot be listed. Nothing was changed.
pub(super) async fn restore(client: &McpHttpClient, backup: &Backup) -> anyhow::Result<Restored> {
    let counts = read::list_topics(client).await?;
    let mut by_topic: BTreeMap<&str, Vec<&RecallRecord>> = BTreeMap::new();
    for record in &backup.records {
        by_topic.entry(&record.topic).or_default().push(record);
    }
    let mut out = Restored::default();
    for (topic, records) in by_topic {
        match read::read_topic(client, topic).await {
            Ok(current) => {
                out.lines.extend(partial_note(topic, &counts, &current));
                restore_topic(client, &backup.merges, &records, current, &mut out).await;
            }
            Err(e) => {
                out.failed += records.len();
                out.lines.push(format!(
                    "[{}] cannot read the topic, so its records were not stored: {}",
                    strip_unsafe_chars(topic),
                    safe_error(&e)
                ));
            }
        }
    }
    Ok(out)
}

/// The line that says icm returned a part of the topic only. The checks below then miss a record
/// that is in the store.
fn partial_note(topic: &str, counts: &[TopicCount], current: &[RecallRecord]) -> Option<String> {
    let count = counts.iter().find(|t| t.name == topic)?.count;
    (count > current.len()).then(|| {
        format!(
            "[{}] icm returned {} of {count} memories. A record that it did not return can be in \
             the topic two times after this run.",
            strip_unsafe_chars(topic),
            current.len()
        )
    })
}

async fn restore_topic(
    client: &McpHttpClient,
    merges: &[Merge],
    records: &[&RecallRecord],
    current: Vec<RecallRecord>,
    out: &mut Restored,
) {
    let merges = merges
        .iter()
        .filter(|m| records.iter().any(|r| m.ids.contains(&r.id)));
    for merge in merges {
        remove_summary(client, merge, &current, out).await;
    }
    let mut known: BTreeSet<String> = current.iter().map(|r| r.id.clone()).collect();
    for record in records {
        if current
            .iter()
            .any(|now| now.id == record.id || now.summary == record.summary)
        {
            out.lines
                .push(format!("{}: still in the store", name(record)));
        } else {
            store(client, record, &mut known, out).await;
        }
    }
}

fn name(record: &RecallRecord) -> String {
    format!(
        "[{}] {}",
        strip_unsafe_chars(&record.topic),
        strip_unsafe_chars(&record.id)
    )
}

/// Delete the summary of one merge.
///
/// The id and the text must both match. A delete in icm is permanent, and another memory can have
/// the same text as the summary.
async fn remove_summary(
    client: &McpHttpClient,
    merge: &Merge,
    current: &[RecallRecord],
    out: &mut Restored,
) {
    // Without an id the merge did not run, or its result is not known.
    let Some(id) = &merge.summary_id else { return };
    let found = current
        .iter()
        .find(|r| r.id == *id && r.summary == merge.summary && r.importance != "critical");
    let Some(summary) = found else {
        out.lines.push(format!(
            "{}: the summary stays, because its text changed, it was removed, or icm did not \
             return it",
            strip_unsafe_chars(id)
        ));
        return;
    };
    let args = serde_json::json!({ "id": id });
    match client.call_tool("icm_memory_forget", args).await {
        Ok(_) => out
            .lines
            .push(format!("{}: removed the summary", name(summary))),
        Err(e) => {
            out.failed += 1;
            out.lines.push(format!(
                "{}: cannot remove the summary: {}",
                name(summary),
                safe_error(&e)
            ));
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
            out.lines.push(format!(
                "{}: cannot store it: {}",
                name(record),
                safe_error(&e)
            ));
            return;
        }
    };
    if joined(&reply, known) {
        out.lines.push(format!(
            "{}: icm joined it with a memory that is almost the same",
            name(record)
        ));
        return;
    }
    out.stored += 1;
    known.extend(stored_id(&reply));
}

/// Whether icm joined the record with another one. It says so, except in compact mode, where only
/// the id of the other record shows it.
fn joined(reply: &str, known: &BTreeSet<String>) -> bool {
    reply.starts_with("Updated existing memory")
        || stored_id(reply).is_some_and(|id| known.contains(&id))
}

/// The id in a store reply: `Stored memory: <id>`, or `ok:<id>` from a server in compact mode.
fn stored_id(reply: &str) -> Option<String> {
    let (_, rest) = reply.lines().next()?.split_once(':')?;
    rest.split_whitespace().next().map(str::to_string)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
