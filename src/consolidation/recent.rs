//! The recall of the memories of a project for one consolidation run.

use crate::hook_run::mcp_client::McpHttpClient;

/// Recall the memories of `project` that match its name best. The call runs under the recall breaker, so a dead
/// server does not cost a full call timeout for each detached run (#4041).
///
/// # Errors
/// The project name is blank, the MCP call fails, or the breaker is open (`Skipped`).
pub(super) async fn recall_recent(client: &McpHttpClient, project: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        !project.trim().is_empty(),
        "cannot recall the memories of a project with a blank name. Fix: run the session in a \
         project folder"
    );
    crate::hook_run::recall_breaker::guard_recall(
        client.recall_breaker(),
        None,
        client.call_tool(
            "icm_memory_recall",
            serde_json::json!({
                // icm answers a blank query with no records (#4621). The project name matches
                // the topics of the project.
                "query": project,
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

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::memory::test_server::FakeIcm;

    // The fake server answers a blank query with nothing, as icm does (#4621).
    #[tokio::test]
    async fn the_recall_names_the_project_in_its_query() {
        let icm = FakeIcm::start(Vec::new()).await;
        recall_recent(&icm.client(), "proj").await.unwrap();
        let calls = icm.calls("icm_memory_recall");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["query"], "proj");
        assert_eq!(calls[0]["project"], "proj");
        assert!(recall_recent(&icm.client(), " ").await.is_err());
    }
}
