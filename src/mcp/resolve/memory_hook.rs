//! The `features.memory` settings that the hooks read.

/// Settings that `hook_run` reads from the active `features.memory` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryHookSettings {
    /// Token budget for the `icm_wake_up` call (#1216).
    pub(crate) wakeup_max_tokens: Option<u32>,
    /// The recall budget of a session start, in seconds (#4038).
    pub(crate) session_start_budget_secs: Option<u32>,
    /// The recall budget of a prompt and of a subagent start, in seconds (#4038).
    pub(crate) turn_start_budget_secs: Option<u32>,
    pub(crate) recall_cache_max_age_hours: Option<u32>,
    /// Whether adaptive recall is on (#2249).
    pub(crate) adaptive_recall: bool,
    /// Whether a failed tool call recalls memories about its error (#3897).
    pub(crate) failure_recall: bool,
    /// Type marker for stored chunks without their own marker (R1). Carried
    /// here so a bundle-declared entry's default applies too.
    pub(crate) default_type: Option<llmenv_config::MemoryType>,
    /// Importance marker for stored chunks without their own marker (R3).
    pub(crate) default_importance: Option<llmenv_config::ImportanceLevel>,
    /// The topics that the per-turn recall reads across every project (#2950).
    pub(crate) global_topics: Vec<String>,
}
