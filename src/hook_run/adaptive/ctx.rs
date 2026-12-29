//! What every adaptive flow needs.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::hook_run::mcp_client::McpHttpClient;
use crate::hook_run::session_ledger::LedgerStore;
use crate::mcp::resolve::MemoryHookSettings;

/// What every adaptive flow needs.
#[derive(Clone, Copy)]
pub(in crate::hook_run) struct AdaptiveCtx<'a> {
    pub(in crate::hook_run) client: &'a McpHttpClient,
    pub(in crate::hook_run) store: &'a LedgerStore,
    pub(in crate::hook_run) session_id: &'a str,
    pub(in crate::hook_run) payload: &'a Value,
    /// The topics that the main recall reads across every project (#2950).
    pub(in crate::hook_run) global_topics: &'a [String],
    /// Whether a failed tool call recalls memories about its error (#3897).
    pub(in crate::hook_run) failure_recall: bool,
    /// Where the recall health ring lives (#2919).
    pub(in crate::hook_run) state_dir: &'a Path,
    /// How long the main recalls may take before the second wave of recalls is skipped.
    pub(super) wave2_cutoff: Duration,
    /// The configured recall budget of a session start, in seconds (#4038).
    pub(in crate::hook_run) session_budget_secs: Option<u32>,
    /// The configured recall budget of a prompt and of a subagent start, in seconds.
    pub(in crate::hook_run) turn_budget_secs: Option<u32>,
    /// How old a saved session start may be, in hours. 0 turns the saved copy off (#4593).
    pub(in crate::hook_run) cache_max_age_hours: Option<u32>,
}

impl<'a> AdaptiveCtx<'a> {
    /// The context that the settings of the active memory entry give.
    pub(in crate::hook_run) fn new(
        client: &'a McpHttpClient,
        store: &'a LedgerStore,
        session_id: &'a str,
        payload: &'a Value,
        state_dir: &'a Path,
        settings: Option<&'a MemoryHookSettings>,
    ) -> Self {
        crate::hook_run::recall_breaker::leave_trip_to_flow();
        let turn_budget_secs = settings.and_then(|s| s.turn_start_budget_secs);
        Self {
            client,
            store,
            session_id,
            payload,
            global_topics: settings.map_or(&[], |s| &s.global_topics),
            failure_recall: settings.is_none_or(|s| s.failure_recall),
            state_dir,
            wave2_cutoff: crate::hook_run::adaptive::wave2_cutoff(turn_budget_secs),
            session_budget_secs: settings.and_then(|s| s.session_start_budget_secs),
            turn_budget_secs,
            cache_max_age_hours: settings.and_then(|s| s.recall_cache_max_age_hours),
        }
    }
}
