#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::tests::tags;
use super::*;
use crate::config::Marketplace;

#[test]
fn context_mode_feature_injects_plugin_and_marketplace() {
    let cfg = Config {
        features: Some(crate::config::Features {
            context_mode: Some(crate::config::ContextMode {
                enabled: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    let resolved = resolve_plugins(&cfg, &tags(&[])).unwrap();
    assert!(
        resolved
            .plugins
            .iter()
            .any(|p| p.marketplace == "context-mode" && p.plugin == "context-mode")
    );
    assert!(
        resolved
            .marketplaces
            .iter()
            .any(|m| m.name == "context-mode" && m.source == crate::config::CONTEXT_MODE_SOURCE)
    );
}

#[test]
fn context_mode_disabled_injects_nothing() {
    let cfg = Config::default();
    let resolved = resolve_plugins(&cfg, &tags(&[])).unwrap();
    assert!(
        !resolved
            .plugins
            .iter()
            .any(|p| p.marketplace == "context-mode")
    );
}

#[test]
fn context_mode_dedups_user_declared() {
    // User declares context-mode via a marketplace + collection AND enables the
    // feature: exactly one plugin entry, user's source preserved.
    let cfg = Config {
        marketplace: vec![Marketplace {
            name: "context-mode".into(),
            source: "https://github.com/myfork/context-mode".into(),
        }],
        plugin_collection: vec![crate::config::PluginCollection {
            name: "core".into(),
            when: vec!["t".into()],
            plugins: vec!["context-mode:context-mode".into()],
        }],
        features: Some(crate::config::Features {
            context_mode: Some(crate::config::ContextMode {
                enabled: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    let resolved = resolve_plugins(&cfg, &tags(&["t"])).unwrap();
    let cm: Vec<_> = resolved
        .plugins
        .iter()
        .filter(|p| p.marketplace == "context-mode")
        .collect();
    assert_eq!(cm.len(), 1, "no duplicate plugin entry");
    let mk: Vec<_> = resolved
        .marketplaces
        .iter()
        .filter(|m| m.name == "context-mode")
        .collect();
    assert_eq!(mk.len(), 1);
    assert_eq!(
        mk[0].source, "https://github.com/myfork/context-mode",
        "user-declared source wins"
    );
}

#[test]
fn context_mode_user_declared_triggers_dedup_branch() {
    // Same setup as the dedup test: feature on + user-declared plugin. The
    // warn fires on the dedup branch; we assert the branch was taken (one entry)
    // which is the same observable the warn guards.
    let cfg = Config {
        marketplace: vec![Marketplace {
            name: "context-mode".into(),
            source: "https://github.com/mksglu/context-mode".into(),
        }],
        plugin_collection: vec![crate::config::PluginCollection {
            name: "core".into(),
            when: vec!["t".into()],
            plugins: vec!["context-mode:context-mode".into()],
        }],
        features: Some(crate::config::Features {
            context_mode: Some(crate::config::ContextMode {
                enabled: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    let resolved = resolve_plugins(&cfg, &tags(&["t"])).unwrap();
    assert_eq!(
        resolved
            .plugins
            .iter()
            .filter(|p| p.marketplace == "context-mode")
            .count(),
        1
    );
}

#[test]
fn context_mode_user_marketplace_only_preserves_source() {
    // User declares the context-mode marketplace (fork source) but NO
    // plugin-collection entry, feature enabled: plugin is injected AND the
    // user's marketplace source is preserved (exactly one of each).
    let cfg = Config {
        marketplace: vec![Marketplace {
            name: "context-mode".into(),
            source: "https://github.com/myfork/context-mode".into(),
        }],
        features: Some(crate::config::Features {
            context_mode: Some(crate::config::ContextMode {
                enabled: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    let resolved = resolve_plugins(&cfg, &tags(&[])).unwrap();
    assert_eq!(
        resolved
            .plugins
            .iter()
            .filter(|p| p.marketplace == "context-mode")
            .count(),
        1,
        "plugin injected exactly once"
    );
    let mk: Vec<_> = resolved
        .marketplaces
        .iter()
        .filter(|m| m.name == "context-mode")
        .collect();
    assert_eq!(mk.len(), 1, "exactly one marketplace entry");
    assert_eq!(
        mk[0].source, "https://github.com/myfork/context-mode",
        "user-declared source preserved"
    );
}
