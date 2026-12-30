use std::collections::HashSet;

use crate::config::{Capabilities, Config};

/// Returns the `when` tag sets of `codebase_memory` entries (config.yaml and
/// bundles, each entry one time) that no emitted tag covers — these can never activate.
/// Unlike `memory`, there's no `host:` table reference to check (codebase-
/// memory-mcp always resolves to a local stdio process, never a network
/// client).
pub(super) fn orphan_codebase_memory_entries(
    config: &Config,
    bundle_caps: &Capabilities,
    emitted: &HashSet<String>,
) -> Vec<Vec<String>> {
    let own = config.own_codebase_memory();
    let bundle = bundle_caps
        .features
        .as_ref()
        .map(|f| f.codebase_memory.as_slice())
        .unwrap_or_default();
    own.iter()
        .chain(bundle.iter().filter(|cm| !own.contains(cm)))
        .filter(|cm| !cm.when.iter().any(|t| emitted.contains(t)))
        .map(|cm| cm.when.clone())
        .collect()
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn orphan_codebase_memory_none_when_tag_emitted() {
        let config = Config {
            features: Some(crate::config::Features {
                codebase_memory: vec![crate::config::CodebaseMemory {
                    allowed_roots: vec![],
                    mem_budget_mb: None,
                    when: vec!["proj".to_string()],
                    index_path: None,
                    mcp_permissions: None,
                }],
                ..Default::default()
            }),
            ..Config::default()
        };
        let emitted: HashSet<String> = ["proj".to_string()].into_iter().collect();
        let bundle_caps = Capabilities::default();
        let orphans = orphan_codebase_memory_entries(&config, &bundle_caps, &emitted);
        assert!(orphans.is_empty(), "expected empty: {orphans:?}");
    }

    #[test]
    fn orphan_codebase_memory_reports_unreachable_tag() {
        let config = Config {
            features: Some(crate::config::Features {
                codebase_memory: vec![crate::config::CodebaseMemory {
                    allowed_roots: vec![],
                    mem_budget_mb: None,
                    when: vec!["never-emitted".to_string()],
                    index_path: None,
                    mcp_permissions: None,
                }],
                ..Default::default()
            }),
            ..Config::default()
        };
        let bundle_caps = Capabilities::default();
        let emitted = HashSet::new();
        let orphans = orphan_codebase_memory_entries(&config, &bundle_caps, &emitted);
        assert_eq!(orphans, vec![vec!["never-emitted".to_string()]]);
    }

    #[test]
    fn orphan_codebase_memory_checks_bundle_contributed_entries() {
        let bundle_caps = Capabilities {
            features: Some(crate::config::Features {
                codebase_memory: vec![crate::config::CodebaseMemory {
                    allowed_roots: vec![],
                    mem_budget_mb: None,
                    when: vec!["bundle-tag".to_string()],
                    index_path: None,
                    mcp_permissions: None,
                }],
                ..Default::default()
            }),
            ..Capabilities::default()
        };
        let config = Config::default();
        let emitted = HashSet::new();
        let orphans = orphan_codebase_memory_entries(&config, &bundle_caps, &emitted);
        assert_eq!(orphans, vec![vec!["bundle-tag".to_string()]]);
    }

    #[test]
    fn an_entry_in_config_yaml_and_in_a_bundle_is_one_orphan() {
        let yaml = "features:\n  codebase_memory:\n    - when: [never]\n";
        let caps: Capabilities = serde_yaml::from_str(yaml).unwrap();
        let config = Config {
            capabilities: caps.clone(),
            ..Config::default()
        };
        let orphans = orphan_codebase_memory_entries(&config, &caps, &HashSet::new());
        assert_eq!(orphans, vec![vec!["never".to_string()]]);
    }
}
