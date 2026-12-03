//! The recall of the recent memories of a project for one consolidation run.

use crate::hook_run::mcp_client::McpHttpClient;

/// Recall the recent memories of `project`. The call runs under the recall breaker, so a dead
/// server does not cost a full call timeout for each detached run (#4041).
///
/// # Errors
/// Returns the MCP error when the call fails, and `Skipped` while the breaker is open.
pub(super) async fn recall_recent(client: &McpHttpClient, project: &str) -> anyhow::Result<String> {
    crate::hook_run::recall_breaker::guard_recall(
        client.recall_breaker(),
        None,
        client.call_tool(
            "icm_memory_recall",
            serde_json::json!({
                "query": "",
                "project": project,
                "limit": 50,
                // Without a budget icm clamps the limit to 20 (#3419).
                "max_tokens": crate::memory::recall_json::MAX_TOKENS,
                "format": crate::memory::recall_json::FORMAT,
            }),
        ),
    )
    .await
}
