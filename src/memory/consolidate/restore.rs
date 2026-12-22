//! `llmenv memory consolidate --restore`: stores the records of a backup file again.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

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
    /// Records that were not stored, and summaries that were not removed, because a call failed.
    pub failed: usize,
}

/// A topic as it was before the restore changed it.
struct Before {
    records: Vec<RecallRecord>,
    /// The file that holds `records`. A join in icm replaces the excerpt of the newer memory.
    saved: Option<PathBuf>,
}

impl Before {
    /// Read the topic, and save its records when the restore will store one into it.
    async fn read(
        client: &McpHttpClient,
        topic: &str,
        restored: &[&RecallRecord],
        state_dir: &Path,
    ) -> anyhow::Result<Self> {
        let records = read::read_topic(client, topic).await?;
        let stores = restored.iter().any(|r| find(&records, r).is_none());
        let saved = if stores && !records.is_empty() {
            let backup = Backup::new(records.clone(), Vec::new());
            Some(backup.write(state_dir, &format!("before-restore-{topic}"))?)
        } else {
            None
        };
        Ok(Self { records, saved })
    }

    fn saved_path(&self) -> String {
        self.saved
            .as_ref()
            .map_or_else(|| "no file".to_string(), |path| path.display().to_string())
    }
}

/// The current record that makes a store of `record` unnecessary: the same id, or the same text.
fn find<'a>(current: &'a [RecallRecord], record: &RecallRecord) -> Option<&'a RecallRecord> {
    current
        .iter()
        .find(|now| now.id == record.id)
        .or_else(|| current.iter().find(|now| now.summary == record.summary))
}

/// Bring the records of `backup` back. Each summary that replaced records is removed first, when
/// it still has the id and the text that the backup names. A record that is still in the store is
/// left alone.
///
/// A topic that cannot be read or saved is counted as failed, and the others continue, so the
/// output names everything that the run changed.
///
/// # Errors
/// The topics of the store cannot be listed. Nothing was changed.
pub(super) async fn restore(
    client: &McpHttpClient,
    backup: &Backup,
    state_dir: &Path,
) -> anyhow::Result<Restored> {
    let counts = read::list_topics(client).await?;
    let mut by_topic: BTreeMap<&str, Vec<&RecallRecord>> = BTreeMap::new();
    for record in &backup.records {
        by_topic.entry(&record.topic).or_default().push(record);
    }
    let mut out = Restored::default();
    for (topic, records) in by_topic {
        match Before::read(client, topic, &records, state_dir).await {
            Ok(before) => {
                out.lines
                    .extend(partial_note(topic, &counts, &before.records));
                if let Some(path) = &before.saved {
                    out.lines.push(format!(
                        "[{}] saved the present memories of the topic to {}",
                        strip_unsafe_chars(topic),
                        path.display()
                    ));
                }
                restore_topic(client, &backup.merges, &records, &before, &mut out).await;
            }
            Err(e) => {
                out.failed += records.len();
                out.lines.push(format!(
                    "[{}] cannot read or save the topic, so its records were not stored: {}",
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
    before: &Before,
    out: &mut Restored,
) {
    let merges = merges
        .iter()
        .filter(|m| records.iter().any(|r| m.ids.contains(&r.id)));
    for merge in merges {
        remove_summary(client, merge, &before.records, out).await;
    }
    let mut known: BTreeSet<String> = before.records.iter().map(|r| r.id.clone()).collect();
    for (index, record) in records.iter().enumerate() {
        match find(&before.records, record) {
            Some(now) if now.id == record.id => out
                .lines
                .push(format!("{}: still in the store", name(record))),
            Some(now) => out.lines.push(format!(
                "{}: not stored, because memory {} has the same text",
                name(record),
                strip_unsafe_chars(&now.id)
            )),
            None => {
                if store(client, record, before, &mut known, out)
                    .await
                    .is_break()
                {
                    out.failed += records.len() - index - 1;
                    return;
                }
            }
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
    let Some(id) = &merge.summary_id else {
        let same = current.iter().filter(|r| r.summary == merge.summary);
        out.lines.extend(same.map(|r| {
            format!(
                "{}: possibly the summary of this merge. It stays, because icm did not confirm \
                 the merge",
                name(r)
            )
        }));
        return;
    };
    // icm stores a summary with no excerpt, so an excerpt shows that another memory joined it.
    let found = current.iter().find(|r| {
        r.id == *id
            && r.summary == merge.summary
            && r.raw_excerpt.is_none()
            && r.importance != "critical"
    });
    let Some(summary) = found else {
        out.lines.push(format!(
            "{}: the summary stays, because it changed, it is critical now, it was removed, or \
             icm did not return it",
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
                "{}: icm did not confirm the delete of the summary: {}",
                name(summary),
                safe_error(&e)
            ));
        }
    }
}

/// Store one record as a new one. `known` holds the ids that the topic has. It gives a break when
/// the server rolls up the topic, because each further store can then remove records.
async fn store(
    client: &McpHttpClient,
    record: &RecallRecord,
    before: &Before,
    known: &mut BTreeSet<String>,
    out: &mut Restored,
) -> ControlFlow<()> {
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
                "{}: icm did not confirm the store: {}",
                name(record),
                safe_error(&e)
            ));
            return ControlFlow::Continue(());
        }
    };
    if rolled_up(&reply) {
        out.failed += 1;
        out.lines.push(format!(
            "{}: the memory server rolls up the topic into one memory after a store, so the run \
             stops for this topic. The memories that the topic had: {}. Fix: set \
             `auto_consolidate_enabled` to false in the icm config of the server, then run the \
             same command again",
            name(record),
            before.saved_path()
        ));
        return ControlFlow::Break(());
    }
    if joined(&reply, known) {
        out.lines.push(joined_line(record, &reply, before));
    } else {
        out.stored += 1;
        known.extend(stored_id(&reply));
    }
    ControlFlow::Continue(())
}

/// The line for a record that icm joined with another memory. The join replaces the excerpt of
/// that memory with the excerpt of the record.
fn joined_line(record: &RecallRecord, reply: &str, before: &Before) -> String {
    let id = stored_id(reply);
    let lost = before.records.iter().any(|now| {
        Some(&now.id) == id.as_ref()
            && record.raw_excerpt.is_some()
            && now.raw_excerpt.is_some()
            && now.raw_excerpt != record.raw_excerpt
    });
    let mut line = format!(
        "{}: icm joined it with memory {}, which is almost the same",
        name(record),
        strip_unsafe_chars(id.as_deref().unwrap_or("(no id)"))
    );
    if lost {
        line.push_str(&format!(
            ". The excerpt of that memory was replaced. The old one is in {}",
            before.saved_path()
        ));
    }
    line
}

/// Whether the store made icm merge the whole topic, or put it in the queue for that
/// (`try_auto_consolidate` in `crates/icm-mcp/src/tools.rs`).
fn rolled_up(reply: &str) -> bool {
    reply.contains("Auto-consolidated topic '") || reply.contains("' queued for consolidation (")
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
