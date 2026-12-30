//! The defaults of a `features.memory` entry, shared by serde and `Memory::default`.

use super::Memory;

/// The topics that hold facts for every project, as the ICM memory conventions name them.
pub(super) fn default_global_topics() -> Vec<String> {
    vec!["preferences".to_string(), "errors-resolved".to_string()]
}

pub(super) fn default_retention_episodic() -> Option<String> {
    Some("30d".to_string())
}

pub(super) fn default_retention_procedural() -> Option<String> {
    Some("365d".to_string())
}

/// Default bind host for the memory server proxy.
pub(super) fn default_listen_host() -> String {
    "127.0.0.1".to_string()
}

pub(super) fn default_adaptive_recall() -> bool {
    true
}

pub(super) fn default_failure_recall() -> bool {
    true
}

impl Memory {
    /// The recall budget keys that are set, with their names.
    pub fn recall_budgets(&self) -> impl Iterator<Item = (&'static str, u32)> {
        [
            ("session_start_budget_secs", self.session_start_budget_secs),
            ("turn_start_budget_secs", self.turn_start_budget_secs),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
    }
}

/// Manual, not derived (#1044): `listen_host`'s real default is
/// `default_listen_host()` (`"127.0.0.1"`), not `String::default()`
/// (`""`) — a bare `#[derive(Default)]` would silently diverge from the
/// `#[serde(default = "default_listen_host")]` value every other
/// construction path (deserialization) actually uses.
impl Default for Memory {
    fn default() -> Self {
        Self {
            server_host: String::new(),
            port: 0,
            listen_host: default_listen_host(),
            when: Vec::new(),
            default_topics: Vec::new(),
            global_topics: default_global_topics(),
            default_type: None,
            default_importance: None,
            type_importance: std::collections::BTreeMap::new(),
            consolidation: None,
            retention: None,
            prune_after: None,
            auto_prune: false,
            mcp_permissions: None,
            wakeup_max_tokens: None,
            session_start_budget_secs: None,
            turn_start_budget_secs: None,
            recall_cache_max_age_hours: None,
            adaptive_recall: default_adaptive_recall(),
            failure_recall: default_failure_recall(),
            always_load: None,
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    /// An entry that names no `global_topics` or `adaptive_recall` gets the same defaults as
    /// `Memory::default`, so a parsed and a built entry agree.
    #[test]
    fn a_parsed_entry_and_the_default_share_the_defaults() {
        let parsed: Memory = serde_yaml::from_str("server_host: h\nport: 9092\n").unwrap();
        assert_eq!(parsed.global_topics, ["preferences", "errors-resolved"]);
        assert!(parsed.adaptive_recall);
        assert_eq!(parsed.listen_host, "127.0.0.1");
        let built = Memory::default();
        assert_eq!(built.global_topics, parsed.global_topics);
        assert_eq!(built.adaptive_recall, parsed.adaptive_recall);
        assert!(parsed.failure_recall);
        assert_eq!(built.failure_recall, parsed.failure_recall);
        assert_eq!(built.listen_host, parsed.listen_host);
    }

    #[test]
    fn a_retention_block_with_no_fields_prunes_episodic_and_procedural() {
        let retention: crate::schema::RetentionConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(retention.episodic.as_deref(), Some("30d"));
        assert_eq!(retention.semantic, None);
        assert_eq!(retention.procedural.as_deref(), Some("365d"));
    }

    #[test]
    fn failure_recall_accepts_false() {
        let off: Memory =
            serde_yaml::from_str("server_host: h\nport: 9092\nfailure_recall: false\n").unwrap();
        assert!(!off.failure_recall);
        assert!(off.adaptive_recall);
    }
}
