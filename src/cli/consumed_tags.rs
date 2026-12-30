//! The tags that some part of config.yaml uses.

use std::collections::HashSet;

use crate::config::Config;

/// Tags consumed by any configured bundle, MCP server, memory backend, or codebase memory.
/// A scope whose tags are consumed by any of these is reachable, not an orphan.
pub(super) fn all_consumed_tags(config: &Config) -> HashSet<String> {
    config
        .bundle
        .iter()
        .flat_map(|b| b.when.iter().cloned())
        .chain(config.mcp.iter().flat_map(|m| m.when.iter().cloned()))
        .chain(config.own_memory().into_iter().flat_map(|m| m.when))
        .chain(
            config
                .own_codebase_memory()
                .into_iter()
                .flat_map(|c| c.when),
        )
        .collect()
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn the_tags_of_a_codebase_memory_entry_count_as_used() {
        let config: Config =
            serde_yaml::from_str("features:\n  codebase_memory:\n    - when: [proj]\n").unwrap();
        assert!(all_consumed_tags(&config).contains("proj"));
    }
}
