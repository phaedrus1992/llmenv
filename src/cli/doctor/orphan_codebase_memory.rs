use std::collections::HashSet;

use crate::config::{Capabilities, Config};

/// Returns the `when` tag sets of `codebase_memory` entries (top-level +
/// bundle-contributed) that no emitted tag covers — these can never activate.
/// Unlike `memory`, there's no `host:` table reference to check (codebase-
/// memory-mcp always resolves to a local stdio process, never a network
/// client).
pub(super) fn orphan_codebase_memory_entries<'a>(
    config: &'a Config,
    bundle_caps: &'a Capabilities,
    emitted: &HashSet<String>,
) -> Vec<&'a [String]> {
    let top = config
        .features
        .as_ref()
        .map(|f| f.codebase_memory.as_slice())
        .unwrap_or_default();
    let bundle = bundle_caps
        .features
        .as_ref()
        .map(|f| f.codebase_memory.as_slice())
        .unwrap_or_default();
    top.iter()
        .chain(bundle.iter())
        .filter(|cm| !cm.when.iter().any(|t| emitted.contains(t)))
        .map(|cm| cm.when.as_slice())
        .collect()
}

#[cfg(test)]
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
        assert_eq!(orphans, vec![&["never-emitted".to_string()][..]]);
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
        assert_eq!(orphans, vec![&["bundle-tag".to_string()][..]]);
    }
}
