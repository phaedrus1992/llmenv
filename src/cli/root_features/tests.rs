use super::*;
use crate::cli::tests::{active, active_scope, bundle};

/// #4786: a bundle that enables context-mode gets the plugin.
#[test]
fn a_bundle_that_enables_context_mode_gets_the_plugin() {
    let tmp = tempfile::tempdir().unwrap();
    let config_dir = tmp.path().join("config");
    let bundle_dir = config_dir.join("bundles").join("t");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    std::fs::write(
        bundle_dir.join("bundle.yaml"),
        "features:\n  context_mode:\n    enabled: true\n",
    )
    .unwrap();
    let mut config = Config::default();
    config.cache.cache_dir = tmp.path().join("cache").to_string_lossy().into_owned();
    config.cache.remote_sync = false;
    // A clone in the cache stands in for the built-in marketplace, so no fetch runs.
    let cache = tmp.path().join("cache");
    let market =
        crate::plugins::cache::marketplace_path(&cache, crate::config::CONTEXT_MODE_MARKETPLACE);
    std::fs::create_dir_all(market.join(".claude-plugin")).unwrap();
    std::fs::write(
        market.join(".claude-plugin").join("marketplace.json"),
        r#"{"name":"context-mode","plugins":[{"name":"context-mode","source":"./"}]}"#,
    )
    .unwrap();
    config.marketplace = vec![crate::config::Marketplace {
        name: crate::config::CONTEXT_MODE_MARKETPLACE.to_string(),
        source: market.display().to_string(),
    }];
    let active = active(vec![active_scope("user", &["tagx"], &[], &[])]);
    let firing_bundle = bundle("t", &["tagx"]);

    let (manifest, _) =
        crate::cli::build_manifest(&config, &config_dir, &active, &[&firing_bundle], false)
            .unwrap()
            .unwrap();

    assert!(
        manifest
            .plugins
            .iter()
            .any(|p| p.plugin == crate::config::CONTEXT_MODE_PLUGIN)
    );
}

#[test]
fn the_root_table_wins_over_the_merged_bundles() {
    let off: Config =
        serde_yaml::from_str("features:\n  context_mode:\n    enabled: false\n").unwrap();
    let on: Config =
        serde_yaml::from_str("features:\n  context_mode:\n    enabled: true\n").unwrap();

    assert!(!context_mode_with(&off, on.features.as_ref()));
    assert!(context_mode_with(&Config::default(), on.features.as_ref()));
}
