//! The two halves of a merge: ask the model for the summaries, then replace the records.

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::backup::Merge;
use crate::memory::consolidate::summary;
use crate::memory::recall_json::RecallRecord;
use crate::memory::{read, safe_error};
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
            summary_id: None,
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
            Err(e) => failed.push(format!("chunk {number}: skipped, {}", safe_error(&e))),
        }
    }
    (accepted, failed)
}

/// Whether the store still holds each record of the chunk with the text that the model read.
fn unchanged(chunk: &Chunk, current: &[RecallRecord]) -> bool {
    chunk
        .records
        .iter()
        .all(|old| current.iter().any(|now| now.same_content(old)))
}

/// What icm answered to one merge.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Replaced {
    /// The answer, safe for a terminal.
    pub line: String,
    /// The id of the stored summary, when the answer names it.
    pub summary_id: Option<String>,
}

/// The id in `(20 memories replaced, summary id <id>; ...)`.
fn summary_id(reply: &str) -> Option<String> {
    let (_, rest) = reply.rsplit_once("summary id ")?;
    let id: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    (!id.is_empty()).then_some(id)
}

/// Replace the records of one chunk with its summary.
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
) -> anyhow::Result<Replaced> {
    let current = read::read_topic(client, topic).await?;
    anyhow::ensure!(
        unchanged(chunk, &current),
        "not merged, because a record changed or icm did not return it again. Run the command \
         again"
    );
    let args = serde_json::json!({
        "topic": topic,
        "summary": chunk.summary,
        "ids": chunk.records.iter().map(|r| &r.id).collect::<Vec<_>>(),
    });
    // A timeout can hide a merge that icm completed, so the error does not say "not merged".
    let reply = client
        .call_tool("icm_memory_consolidate", args)
        .await
        .map_err(|e| anyhow::anyhow!("icm did not confirm the merge: {e:#}"))?;
    Ok(Replaced {
        summary_id: summary_id(&reply),
        line: strip_unsafe_chars(&reply),
    })
}

#[cfg(test)]
mod tests {
    use super::summary_id;
    use proptest::prelude::*;

    #[test]
    fn the_summary_id_is_read_from_the_reply() {
        let reply = "Consolidated topic: summary id x (20 memories replaced, summary id 01MA";
        assert_eq!(summary_id(&format!("{reply})")).as_deref(), Some("01MA"));
        let more = format!("{reply}; 5 other memories left in place)");
        assert_eq!(summary_id(&more).as_deref(), Some("01MA"));
        assert_eq!(summary_id("Consolidated"), None);
        assert_eq!(summary_id("summary id )"), None);
    }

    proptest! {
        #[test]
        fn each_id_reads_back(id in "[A-Za-z0-9-]{1,40}", topic in "\\PC{0,40}", n in 0usize..500) {
            let reply = format!(
                "Consolidated topic: {topic} ({n} memories replaced, summary id {id}"
            );
            for end in [")", "; 3 other memories left in place)"] {
                prop_assert_eq!(summary_id(&format!("{reply}{end}")), Some(id.clone()));
            }
        }

        #[test]
        fn any_reply_gives_a_plain_id_or_none(reply in "\\PC{0,300}") {
            if let Some(id) = summary_id(&reply) {
                prop_assert!(!id.is_empty() && reply.contains(&id));
            }
        }
    }
}
