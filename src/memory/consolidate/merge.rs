//! The two halves of a merge: ask the model for the summaries, then replace the records.

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::backup::Merge;
use crate::memory::consolidate::summary;
use crate::memory::read;
use crate::memory::recall_json::RecallRecord;
use crate::util::strip_unsafe_chars;

/// One chunk with an accepted summary.
#[derive(Debug, Clone)]
pub(super) struct Chunk {
    /// The place of the chunk in the plan, from 1.
    pub number: usize,
    pub records: Vec<RecallRecord>,
    pub summary: String,
}

impl Chunk {
    pub(super) fn merge(&self) -> Merge {
        Merge {
            ids: self.records.iter().map(|r| r.id.clone()).collect(),
            summary: self.summary.clone(),
        }
    }
}

/// Ask `model` for the summary of each chunk. Gives the accepted chunks, and one line for each
/// chunk that failed.
pub(super) async fn summarize(
    chunks: Vec<Vec<RecallRecord>>,
    model: impl AsyncFn(String) -> anyhow::Result<String>,
) -> (Vec<Chunk>, Vec<String>) {
    let mut accepted = Vec::new();
    let mut failed = Vec::new();
    for (index, records) in chunks.into_iter().enumerate() {
        let number = index + 1;
        let reply = model(summary::prompt(&records)).await;
        match reply.and_then(|reply| summary::check(&reply, &records)) {
            Ok(summary) => accepted.push(Chunk {
                number,
                records,
                summary,
            }),
            Err(e) => failed.push(format!("chunk {number}: skipped, {e:#}")),
        }
    }
    (accepted, failed)
}

/// Whether the store still holds each record of the chunk with the text that the model read.
fn unchanged(chunk: &Chunk, current: &[RecallRecord]) -> bool {
    chunk.records.iter().all(|old| {
        current.iter().any(|now| {
            now.id == old.id
                && now.summary == old.summary
                && now.raw_excerpt == old.raw_excerpt
                && now.importance == old.importance
        })
    })
}

/// Replace the records of one chunk with its summary, and give the output line.
///
/// The topic is read again first, because another session can write to it while the owner reads
/// the summaries. A change between this read and the call stays possible (#4622).
///
/// # Errors
/// A record changed or cannot be read again, or icm refused the call. The chunk is not merged.
pub(super) async fn replace(
    client: &McpHttpClient,
    topic: &str,
    chunk: &Chunk,
) -> anyhow::Result<String> {
    let number = chunk.number;
    let current = read::read_topic(client, topic).await?;
    anyhow::ensure!(
        unchanged(chunk, &current),
        "not merged, because a record changed or icm did not return it again. Run the command \
         again"
    );
    let args = serde_json::json!({
        "topic": topic,
        "summary": chunk.summary,
        "ids": chunk.merge().ids,
    });
    // A timeout can hide a merge that icm completed, so the error does not say "not merged".
    let reply = client
        .call_tool("icm_memory_consolidate", args)
        .await
        .map_err(|e| anyhow::anyhow!("icm did not confirm the merge: {e:#}"))?;
    Ok(format!("chunk {number}: {}", strip_unsafe_chars(&reply)))
}
