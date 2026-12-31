#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::config::{Marketplace, PluginCollection};

pub(super) fn tags(ts: &[&str]) -> BTreeSet<String> {
    ts.iter().map(|s| (*s).to_string()).collect()
}

fn mkt(name: &str) -> Marketplace {
    Marketplace {
        name: name.into(),
        source: format!("https://github.com/example/{name}"),
    }
}

fn collection(name: &str, tags: &[&str], plugins: &[&str]) -> PluginCollection {
    PluginCollection {
        name: name.into(),
        when: tags.iter().map(|s| (*s).into()).collect(),
        plugins: plugins.iter().map(|s| (*s).into()).collect(),
    }
}

fn config_with(marketplaces: Vec<Marketplace>, collections: Vec<PluginCollection>) -> Config {
    Config {
        marketplace: marketplaces,
        plugin_collection: collections,
        ..Config::default()
    }
}

#[test]
fn the_source_of_a_selected_marketplace_is_its_configured_one() {
    let config = config_with(
        vec![mkt("a"), mkt("b")],
        vec![collection("c", &["t"], &["a:p", "b:q"])],
    );
    let resolved = resolve_plugins(&config, &tags(&["t"])).unwrap();
    assert_eq!(resolved.source_of("b"), "https://github.com/example/b");
    assert_eq!(resolved.source_of("none"), "");
}

#[test]
fn a_pin_wins_over_no_pin_and_two_pins_conflict() {
    let config = |second: &str| {
        config_with(
            vec![mkt("m")],
            vec![
                collection("one", &["t"], &["m:p"]),
                collection("two", &["t"], &["m:p@5"]),
                collection("three", &["t"], &[second]),
            ],
        )
    };
    let held = resolve_plugins(&config("m:p@5"), &tags(&["t"])).unwrap();
    assert_eq!(held.plugins[0].pin, Some(Pin::Major(5)));
    let err = resolve_plugins(&config("m:p@6"), &tags(&["t"])).unwrap_err();
    assert!(err.to_string().contains("'two' and in 'three'"), "{err}");
}

/// The pin of a later collection goes to the plugin of its own marketplace only.
#[test]
fn a_pin_does_not_move_to_a_plugin_of_another_marketplace() {
    let config = config_with(
        vec![mkt("a"), mkt("b")],
        vec![
            collection("one", &["t"], &["a:p@4", "b:p"]),
            collection("two", &["t"], &["b:p@5"]),
        ],
    );
    let resolved = resolve_plugins(&config, &tags(&["t"])).unwrap();
    let pins: Vec<_> = resolved.plugins.iter().map(|p| p.pin.clone()).collect();
    assert_eq!(pins, [Some(Pin::Major(4)), Some(Pin::Major(5))]);
}

#[test]
fn selects_only_collections_with_intersecting_tags() {
    let cfg = config_with(
        vec![mkt("superpowers"), mkt("dev-commons")],
        vec![
            collection("core", &["user-x"], &["superpowers:caveman"]),
            collection("rust", &["rust"], &["dev-commons:rust-tooling"]),
        ],
    );
    let resolved = resolve_plugins(&cfg, &tags(&["user-x"])).unwrap();
    assert_eq!(resolved.plugins.len(), 1);
    assert_eq!(resolved.plugins[0].marketplace, "superpowers");
    assert_eq!(resolved.plugins[0].plugin, "caveman");
    assert_eq!(resolved.marketplaces.len(), 1);
    assert_eq!(resolved.marketplaces[0].name, "superpowers");
}

// #979 (regression of #696): the host-cache resolution path must exclude a
// collection whose `when:` tags are only ever emitted by a project scope.
// #696 fixed this in build_manifest (resolve with non_project_tags) but only
// tested non_project_tags() in isolation — never that resolve_plugins,
// driven by those tags, actually drops the project-only collection. A new
// caller passing the full active.tags silently reintroduces the leak. This
// pins the scope → non_project_tags → resolve_plugins boundary.
#[test]
fn host_resolution_excludes_project_only_collection() {
    use crate::scope::{ActiveScope, ActiveScopes};

    let cfg = config_with(
        vec![mkt("fullstack-dev-skills")],
        vec![collection(
            "fullstack-dev-skills",
            &["lang-typescript", "web"],
            &["fullstack-dev-skills:fullstack-dev-skills"],
        )],
    );
    let scope = |id: &str, kind: &'static str, tags: &[&str]| ActiveScope {
        id: id.into(),
        kind,
        tags: tags.iter().map(|s| (*s).into()).collect(),
        project_root: None,
        enable_bundles: Vec::new(),
        disable_bundles: Vec::new(),
        name: None,
        description: None,
        unknown_fields: Vec::new(),
    };
    let active = ActiveScopes {
        scopes: vec![
            scope("host", "host", &["os-macos"]),
            scope("proj", "project", &["lang-typescript", "web"]),
        ],
        tags: tags(&["os-macos", "lang-typescript", "web"]),
        ..Default::default()
    };

    // With the full active tag union, the project tags would select it —
    // proves the tags are what gate the collection.
    let with_all = resolve_plugins(&cfg, &active.tags).unwrap();
    assert_eq!(with_all.plugins.len(), 1, "full tags should select it");

    // The host-cache path resolves with non_project_tags and must drop it.
    let host = resolve_plugins(&cfg, &active.non_project_tags()).unwrap();
    assert!(
        host.plugins.is_empty(),
        "project-only collection leaked into host resolution: {:?}",
        host.plugins
    );
}

#[test]
fn unions_plugins_across_selected_collections() {
    let cfg = config_with(
        vec![mkt("superpowers"), mkt("dev-commons")],
        vec![
            collection("core", &["t"], &["superpowers:caveman", "superpowers:sp"]),
            collection("extra", &["t"], &["dev-commons:nbl-dev"]),
        ],
    );
    let resolved = resolve_plugins(&cfg, &tags(&["t"])).unwrap();
    assert_eq!(resolved.plugins.len(), 3);
    assert_eq!(resolved.marketplaces.len(), 2);
}

#[test]
fn dedupes_plugin_appearing_in_two_collections() {
    let cfg = config_with(
        vec![mkt("superpowers")],
        vec![
            collection("a", &["t"], &["superpowers:caveman"]),
            collection("b", &["t"], &["superpowers:caveman"]),
        ],
    );
    let resolved = resolve_plugins(&cfg, &tags(&["t"])).unwrap();
    assert_eq!(resolved.plugins.len(), 1);
    // First collection wins for provenance.
    assert_eq!(resolved.plugins[0].collection, "a");
}

#[test]
fn marketplaces_emitted_in_declaration_order() {
    let cfg = config_with(
        vec![mkt("zeta"), mkt("alpha")],
        vec![collection("c", &["t"], &["alpha:one", "zeta:two"])],
    );
    let resolved = resolve_plugins(&cfg, &tags(&["t"])).unwrap();
    // Declaration order (zeta then alpha), not plugin-reference order.
    assert_eq!(resolved.marketplaces[0].name, "zeta");
    assert_eq!(resolved.marketplaces[1].name, "alpha");
}

#[test]
fn unreferenced_marketplace_not_emitted() {
    let cfg = config_with(
        vec![mkt("used"), mkt("unused")],
        vec![collection("c", &["t"], &["used:p"])],
    );
    let resolved = resolve_plugins(&cfg, &tags(&["t"])).unwrap();
    assert_eq!(resolved.marketplaces.len(), 1);
    assert_eq!(resolved.marketplaces[0].name, "used");
}

#[test]
fn malformed_plugin_ref_errors() {
    let cfg = config_with(
        vec![mkt("m")],
        vec![collection("c", &["t"], &["noseparator"])],
    );
    let err = resolve_plugins(&cfg, &tags(&["t"])).unwrap_err();
    assert!(matches!(err, ResolveError::InvalidPluginRef { .. }));
}

#[test]
fn unknown_marketplace_errors() {
    let cfg = config_with(
        vec![mkt("known")],
        vec![collection("c", &["t"], &["ghost:p"])],
    );
    let err = resolve_plugins(&cfg, &tags(&["t"])).unwrap_err();
    assert_eq!(
        err,
        ResolveError::UnknownMarketplace {
            collection: "c".into(),
            plugin: "ghost:p".into(),
            marketplace: "ghost".into(),
        }
    );
}

#[test]
fn no_active_tags_resolves_empty() {
    let cfg = config_with(vec![mkt("m")], vec![collection("c", &["t"], &["m:p"])]);
    let resolved = resolve_plugins(&cfg, &tags(&["other"])).unwrap();
    assert!(resolved.plugins.is_empty());
    assert!(resolved.marketplaces.is_empty());
}

mod props {
    use super::*;
    use proptest::prelude::*;

    fn arb_collection(idx: usize) -> impl Strategy<Value = PluginCollection> {
        (
            prop::collection::vec("[a-z]{1,4}", 0..3),
            prop::collection::vec("[a-z]{1,4}", 0..3),
        )
            .prop_map(move |(ts, names)| PluginCollection {
                name: format!("col-{idx}"),
                when: ts,
                // All plugins reference the single marketplace "m" so
                // resolution never errors and we reason purely about
                // selection + dedup.
                plugins: names.into_iter().map(|n| format!("m:{n}")).collect(),
            })
    }

    fn arb_config_and_tags() -> impl Strategy<Value = (Config, BTreeSet<String>)> {
        let collections =
            (0usize..4).prop_flat_map(|n| (0..n).map(arb_collection).collect::<Vec<_>>());
        let active = prop::collection::btree_set("[a-z]{1,4}", 0..6);
        (collections, active).prop_map(|(cols, active)| {
            let cfg = config_with(vec![mkt("m")], cols);
            (cfg, active)
        })
    }

    fn arb_config_tags_cm() -> impl Strategy<Value = (Config, BTreeSet<String>, bool)> {
        (arb_config_and_tags(), proptest::bool::ANY).prop_map(|((mut cfg, active), cm_enabled)| {
            if cm_enabled {
                use crate::config::{ContextMode, Features};
                let features = cfg.features.get_or_insert_with(Features::default);
                features.context_mode = Some(ContextMode {
                    enabled: true,
                    ..Default::default()
                });
            }
            (cfg, active, cm_enabled)
        })
    }

    proptest! {
        // Every resolved plugin comes from a collection whose tags intersect
        // the active set.
        #[test]
        fn every_plugin_from_active_collection((cfg, active) in arb_config_and_tags()) {
            let resolved = resolve_plugins(&cfg, &active).expect("resolve");
            for p in &resolved.plugins {
                let col = cfg
                    .plugin_collection
                    .iter()
                    .find(|c| c.name == p.collection)
                    .expect("provenance maps to a declared collection");
                prop_assert!(col.when.iter().any(|t| active.contains(t)));
            }
        }

        // No duplicate (marketplace, plugin) pairs in the output.
        #[test]
        fn output_has_no_duplicate_plugins((cfg, active) in arb_config_and_tags()) {
            let resolved = resolve_plugins(&cfg, &active).expect("resolve");
            let mut seen = HashSet::new();
            for p in &resolved.plugins {
                prop_assert!(seen.insert((p.marketplace.clone(), p.plugin.clone())));
            }
        }

        // Injection branch: no duplicate (marketplace, plugin) pairs even when
        // context-mode is enabled and the built-in is injected automatically.
        #[test]
        fn no_duplicate_plugins_with_cm_injection(
            (cfg, active, _cm) in arb_config_tags_cm()
        ) {
            let resolved = resolve_plugins(&cfg, &active).expect("resolve");
            let mut seen = HashSet::new();
            for p in &resolved.plugins {
                prop_assert!(seen.insert((p.marketplace.clone(), p.plugin.clone())));
            }
        }

        // Resolution is a pure function of (config, tags).
        #[test]
        fn resolution_is_deterministic((cfg, active) in arb_config_and_tags()) {
            let a = resolve_plugins(&cfg, &active).expect("resolve");
            let b = resolve_plugins(&cfg, &active).expect("resolve");
            prop_assert_eq!(a, b);
        }
    }
}

fn redundant_context_mode_declaration_config() -> Config {
    Config {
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
    }
}

// #1551: regenerate is an interactive, user-invoked action — it should
// still warn so the user notices the redundant declaration and can drop
// it.
#[test]
fn redundant_context_mode_declaration_warns_on_the_regenerate_path() {
    let cfg = redundant_context_mode_declaration_config();
    let logs = crate::test_log_capture::capture_logs(|| {
        resolve_plugins_with(&cfg, &tags(&["t"]), true, true).unwrap();
    });
    assert!(
        logs.contains("WARN"),
        "regenerate path must warn on a redundant context-mode declaration, got: {logs}"
    );
}

// #1551: the statusline hot path runs on every `llmenv statusline`
// invocation, not just `regenerate` — warning here would spam a user who
// has raised their log level, on every render, for a config problem
// `regenerate` already reported once.
#[test]
fn redundant_context_mode_declaration_is_quiet_on_the_statusline_hot_path() {
    let cfg = redundant_context_mode_declaration_config();
    let logs = crate::test_log_capture::capture_logs(|| {
        resolve_plugins_with(&cfg, &tags(&["t"]), true, false).unwrap();
    });
    assert!(
        !logs.contains("WARN"),
        "statusline hot path must not warn on every render, got: {logs}"
    );
    assert!(
        logs.contains("DEBUG"),
        "statusline hot path should still log at debug level, got: {logs}"
    );
}
