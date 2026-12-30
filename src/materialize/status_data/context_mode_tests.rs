//! The plugin count with the context-mode flag of the manifest.

#![expect(clippy::unwrap_used, reason = "test code")]

use std::collections::BTreeSet;

use super::*;

/// #4795: a flag that only the merged manifest holds adds the built-in plugin to the count.
#[test]
fn the_plugin_count_has_the_context_mode_of_the_manifest() {
    let config = Config::default();
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = crate::merge::MergedManifest::default();
    manifest.capabilities.features =
        Some(serde_yaml::from_str("context_mode:\n  enabled: true\n").unwrap());

    let data = collect_status_data(
        &config,
        &crate::scope::ActiveScopes {
            tags: BTreeSet::new(),
            ..Default::default()
        },
        &manifest,
        None,
        dir.path(),
        config.cache.hashing,
    );

    assert_eq!(data.data.plugins.map(|p| p.total), Some(1));
}
