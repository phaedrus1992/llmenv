//! Deletes the expired records of a prune pass.

use std::collections::BTreeMap;

use super::Expired;
use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::read::StopTime;
use crate::memory::{read, safe_error};

/// The number of failed calls with no delete between them that ends the pass. Each failed call can
/// take the whole call timeout, and `llmenv export` holds the shell prompt until the pass ends.
const MAX_FAILED_IN_A_ROW: usize = 3;

/// What a delete run did with the expired records.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Deleted {
    pub forgotten: usize,
    /// Records that somebody changed after the first read, or that icm did not return again. The
    /// run does not delete them.
    pub changed: usize,
    /// Records with no confirmed delete, because a call failed.
    pub failed: usize,
    /// Records that the run did not reach before its stop time.
    pub late: usize,
    /// One line for each failed call.
    pub errors: Vec<String>,
}

/// Delete each record, topic by topic, until `stop`.
///
/// Each topic is read again just before its deletes. ICM joins a new memory with one that is
/// almost the same and keeps the old id, so an expired id can hold new text by now.
pub(super) async fn delete(client: &McpHttpClient, expired: &[Expired], stop: StopTime) -> Deleted {
    let mut by_topic: BTreeMap<&str, Vec<&Expired>> = BTreeMap::new();
    for e in expired {
        by_topic.entry(&e.record.topic).or_default().push(e);
    }
    let mut out = Deleted::default();
    let mut failed_in_a_row = 0;
    let halted = |failed: usize| failed >= MAX_FAILED_IN_A_ROW || stop.is_over();
    for (topic, records) in by_topic {
        if halted(failed_in_a_row) {
            break;
        }
        let current = match read::read_topic(client, topic).await {
            Ok(current) => current,
            Err(e) => {
                failed_in_a_row += 1;
                out.failed += records.len();
                out.errors.push(format!(
                    "Cannot read topic {} again: {}",
                    crate::util::strip_unsafe_chars(topic),
                    safe_error(&e)
                ));
                continue;
            }
        };
        for Expired { record, .. } in records {
            if halted(failed_in_a_row) {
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
                    out.failed += 1;
                    // A timeout can hide a delete that icm completed.
                    out.errors.push(format!(
                        "icm did not confirm the delete of memory {}: {}",
                        crate::util::strip_unsafe_chars(&record.id),
                        safe_error(&e)
                    ));
                }
            }
        }
    }
    let done = out.forgotten + out.changed + out.failed;
    let rest = expired.len().saturating_sub(done);
    if failed_in_a_row >= MAX_FAILED_IN_A_ROW {
        out.failed += rest;
    } else {
        out.late = rest;
    }
    out
}
