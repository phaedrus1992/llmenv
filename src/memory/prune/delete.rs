//! Deletes the expired records of a prune pass.

use std::collections::BTreeMap;

use super::Expired;
use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::{read, safe_error};

/// The number of failed calls in a row that ends the pass. Each failed call can take the whole
/// call timeout, and `llmenv export` holds the shell prompt until the pass ends.
const MAX_FAILED_IN_A_ROW: usize = 3;

/// What a delete run did with the expired records.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Deleted {
    pub forgotten: usize,
    /// Records that somebody changed after the first read. They are kept.
    pub changed: usize,
    /// Records that ICM did not delete, or that the run did not reach.
    pub failed: usize,
    /// One line for each failed call.
    pub errors: Vec<String>,
}

/// Delete each record, topic by topic.
///
/// Each topic is read again just before its deletes. ICM joins a new memory with one that is
/// almost the same and keeps the old id, so an expired id can hold new text by now.
pub(super) async fn delete(client: &McpHttpClient, expired: &[Expired]) -> Deleted {
    let mut by_topic: BTreeMap<&str, Vec<&Expired>> = BTreeMap::new();
    for e in expired {
        by_topic.entry(&e.record.topic).or_default().push(e);
    }
    let mut out = Deleted::default();
    let mut failed_in_a_row = 0;
    for (topic, records) in by_topic {
        if failed_in_a_row >= MAX_FAILED_IN_A_ROW {
            break;
        }
        let current = match read::read_topic(client, topic).await {
            Ok(current) => current,
            Err(e) => {
                failed_in_a_row += 1;
                out.errors.push(format!(
                    "Cannot read topic {} again: {}",
                    crate::util::strip_unsafe_chars(topic),
                    safe_error(&e)
                ));
                continue;
            }
        };
        for Expired { record, .. } in records {
            if failed_in_a_row >= MAX_FAILED_IN_A_ROW {
                break;
            }
            if !current.iter().any(|now| now.same_content(record)) {
                out.changed += 1;
                continue;
            }
            let args = serde_json::json!({ "id": record.id });
            match client.call_tool("icm_memory_forget", args).await {
                Ok(_) => {
                    failed_in_a_row = 0;
                    out.forgotten += 1;
                }
                Err(e) => {
                    failed_in_a_row += 1;
                    out.errors.push(format!(
                        "Cannot delete memory {}: {}",
                        crate::util::strip_unsafe_chars(&record.id),
                        safe_error(&e)
                    ));
                }
            }
        }
    }
    out.failed = expired
        .len()
        .saturating_sub(out.forgotten.saturating_add(out.changed));
    out
}
