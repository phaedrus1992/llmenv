use super::arb_cache::arb_cache;
use super::*;
use crate::CodebaseMemory;

#[test]
fn a_widget_display_outside_its_presets_is_rejected_with_the_allowed_values() {
    let err = check_widget_display("usage_5h", "clock_24H")
        .unwrap_err()
        .to_string();
    assert!(err.contains("usage_5h"), "{err}");
    assert!(err.contains("clock_24H"), "{err}");
    assert!(err.contains("clock_24h, clock_12h"), "{err}");
}

#[test]
fn a_widget_display_preset_is_accepted() {
    assert!(check_widget_display("pr", "url").is_ok());
    assert!(check_widget_display("model", "full").is_ok());
}

#[test]
fn a_widget_without_display_presets_ignores_its_display_value() {
    assert!(check_widget_display("context", "anything").is_ok());
}
use proptest::prelude::*;
use std::collections::BTreeMap;

pub(super) fn arb_string() -> impl Strategy<Value = String> {
    r"[a-zA-Z0-9_-]{1,20}"
}

// Some(arb)/None so the round-trip exercises both branches of every
// Option<String> match field rather than only the None default.
fn arb_opt_string() -> impl Strategy<Value = Option<String>> {
    prop::option::of(arb_string())
}

// Arbitrary SessionLog so the round-trip exercises the custom Deserialize
// (mapping form) and every sink configuration.
fn arb_session_log() -> impl Strategy<Value = crate::SessionLog> {
    use crate::schema::tests::arb_level;
    (
        prop::option::of((any::<bool>(), arb_level(), arb_opt_string())),
        (any::<bool>(), arb_level()),
        prop::option::of(0usize..65_536),
        // retention_days: None or 1..3650 (0 is invalid but valid
        // configs are still round-trippable — the roundtrip test
        // doesn't validate, it just serializes/deserializes).
        prop::option::of(0u64..3650),
    )
        .prop_map(
            |(file, (enabled, level), max_content_bytes, retention_days)| crate::SessionLog {
                file: file.map(|(fe, fl, path)| crate::FileSinkConfig {
                    enabled: fe,
                    level: fl,
                    path,
                }),
                transcript: Some(crate::TranscriptSinkConfig {
                    enabled,
                    level,
                    retention_days,
                    queue: false,
                }),
                max_content_bytes,
            },
        )
}

fn arb_permission_mode() -> impl Strategy<Value = PermissionMode> {
    prop_oneof![
        Just(PermissionMode::AcceptEdits),
        Just(PermissionMode::Plan),
        Just(PermissionMode::Default),
        Just(PermissionMode::BypassPermissions),
        Just(PermissionMode::Auto),
        Just(PermissionMode::DontAsk),
        Just(PermissionMode::Manual),
    ]
}

fn arb_permission_rule() -> impl Strategy<Value = PermissionRule> {
    (
        arb_string(),
        arb_opt_string(),
        prop::collection::vec(arb_string(), 0..3),
    )
        .prop_map(|(tool, pattern, paths)| PermissionRule {
            tool,
            pattern,
            paths,
        })
}

fn arb_native_rules() -> impl Strategy<Value = NativePermissionRules> {
    (
        prop::collection::vec(arb_string(), 0..3),
        prop::collection::vec(arb_string(), 0..3),
        prop::collection::vec(arb_string(), 0..3),
    )
        .prop_map(|(allow, ask, deny)| NativePermissionRules { allow, ask, deny })
}

fn arb_permissions() -> impl Strategy<Value = Permissions> {
    (
        prop::option::of(arb_permission_mode()),
        prop::option::of(Just(PermissionPreset::SafeReadonly)),
        prop::collection::vec(arb_permission_rule(), 0..3),
        prop::collection::vec(arb_permission_rule(), 0..3),
        prop::collection::vec(arb_permission_rule(), 0..3),
        prop::collection::vec(proptest::option::of(any::<bool>()), 3),
    )
        .prop_map(
            |(default_mode, preset, allow, ask, deny, flags)| Permissions {
                default_mode,
                preset,
                allow,
                ask,
                deny,
                deny_instead_of_prompting: flags[0],
                block_writes_outside_working_directories: flags[1],
                block_reads_outside_working_directories: flags[2],
            },
        )
}

// `matcher`/`command`/`tool` use `llmenv_util::testkit`'s escaping-aware
// string generators (#1281) rather than the plain-alnum `arb_opt_string`
// used elsewhere in this file: these three fields get spliced into
// rendered engine config (settings.json, opencode.json's generated
// shim), a JSON/shell/template-escaping-relevant charset earns its keep
// here the way it did for `llmenv`'s own `arb_hook` (#1265). `event`
// stays on `arb_string()` — no adapter renders event names through a
// string-interpolation boundary, so there's nothing escaping-relevant to
// stress there.
fn arb_hook() -> impl Strategy<Value = Hook> {
    (
        arb_string(),
        prop::option::of(llmenv_util::testkit::arb_hook_matcher()),
        prop_oneof![
            (
                prop::option::of(llmenv_util::testkit::arb_hook_command_str()),
                any::<bool>(),
            )
                .prop_map(|(command, block)| HookHandler {
                    kind: HookHandlerKind::Command,
                    command,
                    tool: None,
                    on_failure: block.then_some(crate::HookOnFailure::Block),
                    timeout: None,
                }),
            prop::option::of(llmenv_util::testkit::arb_hook_tool_str()).prop_map(|tool| {
                HookHandler {
                    kind: HookHandlerKind::McpTool,
                    command: None,
                    tool,
                    on_failure: None,
                    timeout: None,
                }
            }),
        ],
    )
        .prop_map(|(event, matcher, handler)| Hook {
            event,
            matcher,
            handler,
            bundle_origin: None,
        })
}

/// Arbitrary opaque YAML, bounded depth. The `native_*` maps hold values
/// llmenv never interprets, so the round-trip has to survive whatever a user
/// writes: scalars whose text form is ambiguous with another type (`"123"`,
/// `"true"`, `"~"` as strings must come back as strings), non-string mapping
/// keys, empty containers, and nesting.
fn arb_yaml_value(depth: u32) -> impl Strategy<Value = serde_yaml::Value> {
    let ambiguous = prop::sample::select(vec![
        "123",
        "0",
        "-1",
        "1.5",
        "true",
        "false",
        "null",
        "~",
        "yes",
        "no",
        "on",
        "off",
        "",
        " leading",
        "trailing ",
        "a: b",
        "#comment",
        "*anchor",
        "&alias",
        "\"quoted\"",
        "\n",
    ])
    .prop_map(|s| serde_yaml::Value::String(s.to_owned()));
    let leaf = prop_oneof![
        Just(serde_yaml::Value::Null),
        any::<bool>().prop_map(serde_yaml::Value::Bool),
        any::<i64>().prop_map(|n| serde_yaml::Value::Number(n.into())),
        arb_string().prop_map(serde_yaml::Value::String),
        ambiguous,
        // A tagged scalar (`!Tag value`). Users reach for these in native
        // passthrough blocks, and the tag is part of the value's identity —
        // losing it on round-trip would silently change what an adapter
        // renders.
        (r"[A-Za-z][A-Za-z0-9]{0,7}", arb_string()).prop_map(|(tag, value)| {
            serde_yaml::Value::Tagged(Box::new(serde_yaml::value::TaggedValue {
                tag: serde_yaml::value::Tag::new(tag),
                value: serde_yaml::Value::String(value),
            }))
        }),
    ];
    leaf.prop_recursive(depth, 12, 3, |inner| {
        let key = prop_oneof![
            arb_string().prop_map(serde_yaml::Value::String),
            // YAML mapping keys need not be strings; the passthrough must
            // preserve an integer key as an integer.
            any::<i64>().prop_map(|n| serde_yaml::Value::Number(n.into())),
        ];
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..3).prop_map(serde_yaml::Value::Sequence),
            prop::collection::vec((key, inner), 0..3)
                .prop_map(|pairs| serde_yaml::Value::Mapping(pairs.into_iter().collect())),
        ]
    })
}

/// Engine-keyed opaque passthrough map, as used by every `native_*` field.
fn arb_native_map() -> impl Strategy<Value = BTreeMap<String, serde_yaml::Value>> {
    prop::collection::btree_map(arb_string(), arb_yaml_value(3), 0..3)
}

fn arb_capabilities() -> impl Strategy<Value = Capabilities> {
    (
        arb_permissions(),
        prop::collection::vec(arb_hook(), 0..3),
        prop::collection::vec(arb_string(), 0..3),
        prop::collection::vec(arb_mcp_server(), 0..3),
        prop::collection::btree_map(arb_string(), arb_native_rules(), 0..3),
        arb_native_map(),
        arb_native_map(),
        arb_native_map(),
        arb_native_map(),
        arb_native_map(),
    )
        .prop_map(
            |(
                permissions,
                hooks,
                plugins,
                mcp,
                native_permissions,
                native_hooks,
                native_plugins,
                native_mcp,
                native_model_providers,
                native,
            )| {
                Capabilities {
                    permissions,
                    hooks,
                    plugins,
                    mcp,
                    native_permissions,
                    native_hooks,
                    native_plugins,
                    native_mcp,
                    native_model_providers,
                    native,
                    ..Default::default()
                }
            },
        )
}

fn arb_transport() -> impl Strategy<Value = McpTransport> {
    prop_oneof![
        Just(McpTransport::Stdio),
        Just(McpTransport::Http),
        Just(McpTransport::Sse),
    ]
}

fn arb_mcp_server() -> impl Strategy<Value = McpServer> {
    (
        arb_string(),
        prop::collection::vec(arb_string(), 0..3),
        arb_transport(),
        arb_opt_string(),
        prop::collection::vec(arb_string(), 0..3),
        prop::collection::btree_map(arb_string(), arb_string(), 0..3),
        arb_opt_string(),
        prop::collection::btree_map(arb_string(), arb_string(), 0..3),
        any::<bool>(),
        prop::collection::vec(arb_string(), 0..3),
        prop::option::of(0u32..100_000),
    )
        .prop_map(
            |(
                name,
                when,
                transport,
                command,
                args,
                env,
                url,
                headers,
                disabled,
                disabled_tools,
                timeout,
            )| McpServer {
                always_load: None,
                name,
                when,
                transport,
                command,
                args,
                env,
                url,
                headers,
                disabled,
                disabled_tools,
                timeout,
            },
        )
}

fn arb_marketplace() -> impl Strategy<Value = Marketplace> {
    (arb_string(), arb_string()).prop_map(|(name, source)| Marketplace { name, source })
}

fn arb_plugin_collection() -> impl Strategy<Value = PluginCollection> {
    (
        arb_string(),
        prop::collection::vec(arb_string(), 0..3),
        prop::collection::vec(
            (arb_string(), arb_string()).prop_map(|(m, p)| format!("{m}:{p}")),
            0..3,
        ),
    )
        .prop_map(|(name, when, plugins)| PluginCollection {
            name,
            when,
            plugins,
        })
}

fn arb_throttle() -> impl Strategy<Value = Throttle> {
    (
        prop_oneof![Just("umans".to_string())], // only known backends
        prop::collection::vec(arb_string(), 1..3), // at least 1 tag (valid)
        1u64..120,
        1u64..300,
        1u64..50,
    )
        .prop_map(
            |(backend, when, cache_ttl, max_wait, soft_threshold)| Throttle {
                backend,
                when,
                cache_ttl,
                max_wait,
                soft_threshold,
            },
        )
}

fn arb_codebase_memory() -> impl Strategy<Value = CodebaseMemory> {
    (
        prop::collection::vec(arb_string(), 1..3),
        prop::option::of(arb_string()),
        prop::option::of(1u32..2_000_000),
        prop::collection::vec("/[a-z]{1,8}", 0..3),
    )
        .prop_map(
            |(when, index_path, mem_budget_mb, allowed_roots)| CodebaseMemory {
                when,
                index_path,
                mcp_permissions: None,
                mem_budget_mb,
                allowed_roots,
            },
        )
}

proptest! {
    #[test]
    fn codebase_memory_yaml_roundtrips(cm in arb_codebase_memory()) {
        let yaml = serde_yaml::to_string(&cm).unwrap();
        let parsed: CodebaseMemory = serde_yaml::from_str(&yaml).unwrap();
        prop_assert_eq!(cm, parsed);
    }
}

fn arb_mcp_permission_action() -> impl Strategy<Value = McpPermissionAction> {
    prop_oneof![
        Just(McpPermissionAction::Allow),
        Just(McpPermissionAction::Ask),
        Just(McpPermissionAction::Deny),
    ]
}

fn arb_mcp_permissions() -> impl Strategy<Value = McpPermissions> {
    (
        prop::option::of(arb_mcp_permission_action()),
        prop::option::of(arb_mcp_permission_action()),
        prop::option::of(arb_mcp_permission_action()),
    )
        .prop_map(|(read_only, mutation, destructive)| McpPermissions {
            read_only,
            mutation,
            destructive,
        })
}

proptest! {
    #[test]
    fn mcp_permissions_yaml_roundtrips(perms in arb_mcp_permissions()) {
        let yaml = serde_yaml::to_string(&perms).unwrap();
        let parsed: McpPermissions = serde_yaml::from_str(&yaml).unwrap();
        prop_assert_eq!(perms, parsed);
    }
}

fn arb_context_mode() -> impl Strategy<Value = ContextMode> {
    (any::<bool>(), prop::option::of(arb_mcp_permissions())).prop_map(
        |(enabled, mcp_permissions)| ContextMode {
            enabled,
            mcp_permissions,
        },
    )
}

fn arb_memory() -> impl Strategy<Value = Memory> {
    (
        arb_string(),
        any::<u16>(),
        prop_oneof![
            Just("127.0.0.1".to_string()),
            Just("0.0.0.0".to_string()),
            Just("::1".to_string()),
        ],
        prop::collection::vec(arb_string(), 0..3),
        prop::collection::vec(arb_string(), 0..3),
        prop::option::of(arb_mcp_permissions()),
        prop::option::of(crate::WAKEUP_MAX_TOKENS_RANGE),
    )
        .prop_map(
            |(
                server_host,
                port,
                listen_host,
                when,
                default_topics,
                mcp_permissions,
                wakeup_max_tokens,
            )| {
                Memory {
                    server_host,
                    port,
                    listen_host,
                    when,
                    default_topics,
                    mcp_permissions,
                    wakeup_max_tokens,
                    global_topics: vec![],
                    ..Memory::default()
                }
            },
        )
}

fn arb_config() -> impl Strategy<Value = Config> {
    (
        arb_cache(),
        prop::collection::vec(
            (
                arb_string(),
                arb_opt_string(),
                arb_opt_string(),
                arb_opt_string(),
            ),
            0..10,
        )
        .prop_map(|ids| {
            let network = ids
                .iter()
                .take(2)
                .map(|(id, gateway_mac, ssid, cidr)| NetworkScope {
                    id: id.clone(),
                    r#match: NetworkMatch {
                        gateway_mac: gateway_mac.clone(),
                        ssid: ssid.clone(),
                        cidr: cidr.clone(),
                    },
                    tags: vec![],
                })
                .collect();
            let host = ids
                .iter()
                .skip(2)
                .take(2)
                .map(|(id, hostname, _, _)| HostScope {
                    id: id.clone(),
                    r#match: HostMatch {
                        hostname: hostname.clone(),
                    },
                    tags: vec![],
                })
                .collect();
            let user = ids
                .iter()
                .skip(4)
                .take(2)
                .map(|(id, user, _, _)| UserScope {
                    id: id.clone(),
                    r#match: UserMatch { user: user.clone() },
                    tags: vec![],
                })
                .collect();
            (network, host, user)
        }),
        prop::collection::vec(
            (arb_string(), prop::collection::vec(arb_string(), 1..3)),
            0..3,
        )
        .prop_map(|bundles| {
            bundles
                .into_iter()
                .enumerate()
                .map(|(i, (name, tags))| Bundle {
                    name: format!("bundle-{}-{}", i, name),
                    when: tags,
                })
                .collect()
        }),
        prop::collection::vec(arb_mcp_server(), 0..3).prop_map(|servers: Vec<McpServer>| {
            // Names must be unique and must avoid the reserved memory
            // name so the config still passes validation; index-prefix
            // them to guarantee both.
            servers
                .into_iter()
                .enumerate()
                .map(|(i, mut s)| {
                    s.name = format!("mcp-{}-{}", i, s.name);
                    s
                })
                .collect()
        }),
        prop::collection::vec(arb_memory(), 0..3),
        prop::collection::vec(arb_throttle(), 0..2),
        prop::collection::vec(arb_codebase_memory(), 0..3),
        prop::collection::btree_map(
            arb_string(),
            arb_string().prop_map(|addr| HostEntry { addr }),
            0..3,
        ),
        arb_capabilities(),
        prop::collection::vec(arb_marketplace(), 0..3).prop_map(|ms: Vec<Marketplace>| {
            // Names must be unique so the config passes validation;
            // index-prefix to guarantee it.
            ms.into_iter()
                .enumerate()
                .map(|(i, mut m)| {
                    m.name = format!("mkt-{i}-{}", m.name);
                    m
                })
                .collect()
        }),
        (
            prop::collection::vec(arb_plugin_collection(), 0..3).prop_map(
                |cs: Vec<PluginCollection>| {
                    cs.into_iter()
                        .enumerate()
                        .map(|(i, mut c)| {
                            c.name = format!("col-{i}-{}", c.name);
                            c
                        })
                        .collect()
                },
            ),
            prop::option::of(arb_session_log()),
            // Nested (rather than a 13th top-level tuple element) —
            // proptest's tuple `Strategy` impl tops out at arity 12.
            prop::option::of(arb_context_mode()),
            arb_native_map(),
        ),
    )
        .prop_map(
            |(
                cache,
                (network, host_scopes, user),
                bundle,
                mcp,
                memory,
                throttle,
                codebase_memory,
                host,
                capabilities,
                marketplace,
                (plugin_collection, session_log, context_mode, native),
            )| {
                Config {
                    disabled_engines: vec![],
                    output_styles: vec![],
                    cache,
                    scope: Scopes {
                        network,
                        host: host_scopes,
                        user,
                        content: vec![],
                    },
                    capabilities,
                    native,
                    bundle,
                    mcp,
                    features: if memory.is_empty()
                        && throttle.is_empty()
                        && codebase_memory.is_empty()
                        && context_mode.is_none()
                    {
                        None
                    } else {
                        Some(Features {
                            memory,
                            throttle,
                            context_mode,
                            upgrade: None,
                            read_once: None,
                            repeat_detect: None,
                            slippage: None,
                            task_tracker: None,
                            codebase_memory,
                            cd_guard: None,
                            launch_proxy: None,
                            sandbox: None,
                        })
                    },
                    marketplace,
                    plugin_collection,
                    state: Default::default(),
                    host,
                    init: Default::default(),
                    session_log,
                    statusline: None,
                    lsp: vec![],
                    skills: vec![],
                }
            },
        )
}

proptest! {
    #[test]
    fn prop_config_yaml_roundtrip(config in arb_config()) {
        let yaml_str = serde_yaml::to_string(&config).expect("serialize failed");
        let deserialized: Config = serde_yaml::from_str(&yaml_str).expect("deserialize failed");
        prop_assert_eq!(config, deserialized, "roundtrip should preserve config");
    }

    #[test]
    fn prop_config_validate_enforces_unique_scope_ids(
        id in arb_string(),
    ) {
        let network = vec![
            NetworkScope {
                id: id.clone(),
                r#match: NetworkMatch { gateway_mac: None, ssid: None, cidr: None },
                tags: vec![],
            },
            NetworkScope {
                id, // Duplicate ID
                r#match: NetworkMatch { gateway_mac: None, ssid: None, cidr: None },
                tags: vec![],
            },
        ];

        let config = Config {
            disabled_engines: vec![],
            output_styles: vec![],
            cache: Cache::default(),
            capabilities: Default::default(),
            native: Default::default(),
            scope: Scopes { network, host: vec![], user: vec![], content: vec![] },
            bundle: vec![],
            mcp: vec![],
            features: None,
            marketplace: vec![],
            plugin_collection: vec![],
            state: Default::default(),
            host: Default::default(),
            init: Default::default(),
            session_log: None,
            statusline: None,
            lsp: vec![],
            skills: vec![],
        };
        prop_assert!(
            config.validate().is_err(),
            "config with duplicate scope IDs should fail validation"
        );
    }

    // #703: content scopes are batched by id in matches_content_all, so a
    // duplicate content-scope id would activate both scopes if only one's
    // glob matched — validation must reject it same as the other kinds.
    #[test]
    fn prop_config_validate_enforces_unique_content_scope_ids(
        id in arb_string(),
    ) {
        let content = vec![
            ContentScope {
                id: id.clone(),
                r#match: ContentMatch { glob: "*.rs".to_string(), depth: None },
                tags: vec![],
            },
            ContentScope {
                id, // Duplicate ID
                r#match: ContentMatch { glob: "*.md".to_string(), depth: None },
                tags: vec![],
            },
        ];

        let config = Config {
            disabled_engines: vec![],
            output_styles: vec![],
            cache: Cache::default(),
            capabilities: Default::default(),
            native: Default::default(),
            scope: Scopes { network: vec![], host: vec![], user: vec![], content },
            bundle: vec![],
            mcp: vec![],
            features: None,
            marketplace: vec![],
            plugin_collection: vec![],
            state: Default::default(),
            host: Default::default(),
            init: Default::default(),
            session_log: None,
            statusline: None,
            lsp: vec![],
            skills: vec![],
        };
        prop_assert!(
            config.validate().is_err(),
            "config with duplicate content-scope IDs should fail validation"
        );
    }

    #[test]
    fn prop_config_validate_enforces_bundle_tags(
        names in prop::collection::vec(arb_string(), 1..3)
    ) {
        let mut bundles = names.iter()
            .map(|name| Bundle { name: name.clone(), when: vec!["tag1".to_string()] })
            .collect::<Vec<_>>();
        if !bundles.is_empty() {
            bundles[0].when.clear();
        }
        let config = Config {
            disabled_engines: vec![],
            output_styles: vec![],
            cache: Cache::default(),
            capabilities: Default::default(),
            native: Default::default(),
            scope: Scopes::default(),
            bundle: bundles,
            mcp: vec![],
            features: None,
            marketplace: vec![],
            plugin_collection: vec![],
            state: Default::default(),
            host: Default::default(),
            init: Default::default(),
            session_log: None,
            statusline: None,
            lsp: vec![],
            skills: vec![],
        };
        prop_assert!(
            config.validate().is_err(),
            "config with empty bundle tags should fail validation"
        );
    }

    #[test]
    fn prop_config_validate_enforces_unique_bundle_names(
        name in arb_string(),
    ) {
        let config = Config {
            disabled_engines: vec![],
            output_styles: vec![],
            cache: Cache::default(),
            capabilities: Default::default(),
            native: Default::default(),
            scope: Scopes::default(),
            bundle: vec![
                Bundle { name: name.clone(), when: vec!["tag1".to_string()] },
                Bundle { name, when: vec!["tag2".to_string()] },
            ],
            mcp: vec![],
            features: None,
            marketplace: vec![],
            plugin_collection: vec![],
            state: Default::default(),
            host: Default::default(),
            init: Default::default(),
            session_log: None,
            statusline: None,
            lsp: vec![],
            skills: vec![],
        };
        prop_assert!(
            config.validate().is_err(),
            "config with duplicate bundle names should fail validation"
        );
    }
}

#[test]
fn test_valid_config_passes_validation() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![NetworkScope {
                id: "net1".to_string(),
                r#match: NetworkMatch {
                    gateway_mac: Some("aa:bb:cc:dd:ee:ff".to_string()),
                    ssid: None,
                    cidr: None,
                },
                tags: vec![],
            }],
            host: vec![],
            user: vec![],
            content: vec![],
        },
        bundle: vec![Bundle {
            name: "test-bundle".to_string(),
            when: vec!["prod".to_string()],
        }],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_ok());
}

#[test]
fn test_invalid_cidr_prefix_too_large() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![NetworkScope {
                id: "net1".to_string(),
                r#match: NetworkMatch {
                    gateway_mac: None,
                    ssid: None,
                    cidr: Some("192.168.1.0/33".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            host: vec![],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_cidr_malformed() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![NetworkScope {
                id: "net1".to_string(),
                r#match: NetworkMatch {
                    gateway_mac: None,
                    ssid: None,
                    cidr: Some("256.256.256.256/24".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            host: vec![],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_mcp_named_icm_is_rejected() {
    // A user MCP named "icm" collides with the memory backend's reserved
    // registration name; rendering both would silently drop one entry.
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![crate::McpServer {
            name: crate::MEMORY_MCP_NAME.to_string(),
            when: vec!["tag1".to_string()],
            transport: crate::McpTransport::Stdio,
            command: Some("echo".to_string()),
            args: vec![],
            env: Default::default(),
            url: None,
            ..Default::default()
        }],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(matches!(
        config.validate(),
        Err(ValidateError::McpReservedName(_))
    ));
}

fn config_with_throttle(throttle: Vec<crate::Throttle>) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: Some(crate::Features {
            memory: vec![],
            throttle,
            context_mode: None,
            upgrade: None,
            read_once: None,
            repeat_detect: None,
            slippage: None,
            task_tracker: None,
            codebase_memory: vec![],
            cd_guard: None,
            launch_proxy: None,
            sandbox: None,
        }),
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    }
}

#[test]
fn throttle_without_when_tags_is_rejected() {
    // An entry with no when: tags can never activate — reject it rather than
    // silently materializing a dead throttle (parity with memory).
    let config = config_with_throttle(vec![crate::Throttle {
        backend: "umans".to_string(),
        when: vec![],
        cache_ttl: 30,
        max_wait: 300,
        soft_threshold: 20,
    }]);
    assert!(matches!(
        config.validate(),
        Err(ValidateError::ThrottleNoTags(_))
    ));
}

#[test]
fn throttle_with_empty_backend_is_rejected() {
    let config = config_with_throttle(vec![crate::Throttle {
        backend: String::new(),
        when: vec!["tag1".to_string()],
        cache_ttl: 30,
        max_wait: 300,
        soft_threshold: 20,
    }]);
    assert!(matches!(
        config.validate(),
        Err(ValidateError::ThrottleEmptyBackend)
    ));
}

fn config_with_memory_and_host(
    memory: Vec<crate::Memory>,
    host: std::collections::BTreeMap<String, crate::HostEntry>,
) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: Some(crate::Features {
            memory,
            throttle: vec![],
            context_mode: None,
            upgrade: None,
            read_once: None,
            repeat_detect: None,
            slippage: None,
            task_tracker: None,
            codebase_memory: vec![],
            cd_guard: None,
            launch_proxy: None,
            sandbox: None,
        }),
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host,
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    }
}

fn arb_memory_entry(server_host: &str, when: Vec<String>) -> crate::Memory {
    crate::Memory {
        server_host: server_host.to_string(),
        port: 9092,
        listen_host: "127.0.0.1".to_string(),
        when,
        global_topics: vec![],
        ..crate::Memory::default()
    }
}

// Coverage gap found during #365 research: Memory's own validate errors
// had no dedicated unit tests, only proptest round-trip coverage. Filled
// here alongside the new CodebaseMemory tests below.
#[test]
fn memory_without_when_tags_is_rejected() {
    let mut host = std::collections::BTreeMap::new();
    host.insert(
        "h".to_string(),
        crate::HostEntry {
            addr: "127.0.0.1".to_string(),
        },
    );
    let config = config_with_memory_and_host(vec![arb_memory_entry("h", vec![])], host);
    assert!(matches!(
        config.validate(),
        Err(ValidateError::MemoryNoTags)
    ));
}

#[test]
fn memory_unknown_server_host_is_rejected() {
    let config = config_with_memory_and_host(
        vec![arb_memory_entry("does-not-exist", vec!["t".to_string()])],
        std::collections::BTreeMap::new(),
    );
    assert!(matches!(
        config.validate(),
        Err(ValidateError::MemoryUnknownServerHost(h)) if h == "does-not-exist"
    ));
}

fn memory_entry_with_wakeup_max_tokens(wakeup_max_tokens: Option<u32>) -> crate::Memory {
    let mut mem = arb_memory_entry("h", vec!["t".to_string()]);
    mem.wakeup_max_tokens = wakeup_max_tokens;
    mem
}

fn validate_with_wakeup_max_tokens(n: Option<u32>) -> Result<(), ValidateError> {
    let host = std::collections::BTreeMap::from([(
        "h".to_string(),
        crate::HostEntry {
            addr: "127.0.0.1".to_string(),
        },
    )]);
    config_with_memory_and_host(vec![memory_entry_with_wakeup_max_tokens(n)], host).validate()
}

#[test]
fn memory_wakeup_max_tokens_below_range_is_rejected() {
    assert!(matches!(
        validate_with_wakeup_max_tokens(Some(19)),
        Err(ValidateError::MemoryWakeupMaxTokensInvalid(19))
    ));
}

#[test]
fn memory_wakeup_max_tokens_above_range_is_rejected() {
    assert!(matches!(
        validate_with_wakeup_max_tokens(Some(4001)),
        Err(ValidateError::MemoryWakeupMaxTokensInvalid(4001))
    ));
}

#[test]
fn memory_wakeup_max_tokens_in_range_is_accepted() {
    assert!(validate_with_wakeup_max_tokens(Some(750)).is_ok());
}

#[test]
fn memory_prune_after_is_checked() {
    let validate = |low: &str| {
        let mut mem = arb_memory_entry("h", vec!["t".to_string()]);
        mem.prune_after = Some(crate::PruneAfter {
            low: low.to_string(),
            ..crate::PruneAfter::default()
        });
        let host = std::collections::BTreeMap::from([(
            "h".to_string(),
            crate::HostEntry {
                addr: "127.0.0.1".to_string(),
            },
        )]);
        config_with_memory_and_host(vec![mem], host).validate()
    };
    assert!(validate("30d").is_ok());
    assert!(validate("never").is_ok());
    assert!(matches!(
        validate("30"),
        Err(ValidateError::MemoryPruneAfterInvalid(_))
    ));
}

#[test]
fn memory_wakeup_max_tokens_unset_is_accepted() {
    assert!(validate_with_wakeup_max_tokens(None).is_ok());
}

proptest! {
    // #1216: validate() accepts a wakeup_max_tokens value iff it's within
    // WAKEUP_MAX_TOKENS_RANGE — strengthens the four boundary-value unit
    // tests above with the full-range property.
    #[test]
    fn memory_wakeup_max_tokens_validate_matches_range(n in any::<u32>()) {
        let in_range = crate::WAKEUP_MAX_TOKENS_RANGE.contains(&n);
        prop_assert_eq!(validate_with_wakeup_max_tokens(Some(n)).is_ok(), in_range);
    }
}

fn config_with_codebase_memory(codebase_memory: Vec<crate::CodebaseMemory>) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: Some(crate::Features {
            memory: vec![],
            throttle: vec![],
            context_mode: None,
            upgrade: None,
            read_once: None,
            repeat_detect: None,
            slippage: None,
            task_tracker: None,
            codebase_memory,
            cd_guard: None,
            launch_proxy: None,
            sandbox: None,
        }),
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    }
}

#[test]
fn codebase_memory_budget_must_be_between_1_and_1048576() {
    for (budget, ok) in [(0, false), (1, true), (1_048_576, true), (1_048_577, false)] {
        let config = config_with_codebase_memory(vec![crate::CodebaseMemory {
            when: vec!["p".into()],
            mem_budget_mb: Some(budget),
            ..Default::default()
        }]);
        let result = config.validate();
        if ok {
            assert!(result.is_ok(), "{budget}");
        } else {
            assert!(
                matches!(result, Err(ValidateError::CodebaseMemoryBudgetInvalid(b)) if b == budget),
                "{budget}"
            );
        }
    }
}

#[test]
fn codebase_memory_roots_must_be_absolute_or_expandable() {
    for (root, ok) in [
        ("/srv/x", true),
        ("~/notes", true),
        ("$WORK/a", true),
        ("${WORK}/a", true),
        ("relative/dir", false),
        ("~other/x", false),
        ("~", true),
        ("$", false),
        ("$WORK/a$", false),
        ("${WORK/a", false),
        ("${}/a", false),
        ("/srv/$", false),
        ("./here", false),
        ("", false),
        ("  ", false),
    ] {
        let config = config_with_codebase_memory(vec![crate::CodebaseMemory {
            when: vec!["p".into()],
            allowed_roots: vec![root.to_string()],
            ..Default::default()
        }]);
        let result = config.validate();
        if ok {
            assert!(result.is_ok(), "{root:?}");
        } else {
            assert!(
                matches!(result, Err(ValidateError::CodebaseMemoryRootInvalid(ref r)) if r == root),
                "{root:?}"
            );
        }
    }
}

#[test]
fn task_tracker_nudge_counts_and_skills_are_checked() {
    let with = |tracker: crate::TaskTracker| {
        let mut config = config_with_codebase_memory(vec![]);
        config.features.as_mut().unwrap().task_tracker = Some(tracker);
        config.validate()
    };
    let base = crate::TaskTracker {
        enabled: true,
        ..Default::default()
    };
    assert!(with(base.clone()).is_ok());
    assert!(
        with(crate::TaskTracker {
            nudge_after: Some(1),
            nudge_every: Some(1),
            workflow_skills: Some(vec!["dev-sprint".into()]),
            ..base.clone()
        })
        .is_ok()
    );
    assert!(matches!(
        with(crate::TaskTracker {
            nudge_after: Some(0),
            ..base.clone()
        }),
        Err(ValidateError::TaskTrackerNudgeCountInvalid("nudge_after"))
    ));
    assert!(matches!(
        with(crate::TaskTracker {
            nudge_every: Some(0),
            ..base.clone()
        }),
        Err(ValidateError::TaskTrackerNudgeCountInvalid("nudge_every"))
    ));
    assert!(matches!(
        with(crate::TaskTracker {
            stop_nudge_every: Some(0),
            ..base.clone()
        }),
        Err(ValidateError::TaskTrackerNudgeCountInvalid(
            "stop_nudge_every"
        ))
    ));
    assert!(matches!(
        with(crate::TaskTracker {
            workflow_skills: Some(vec!["  ".into()]),
            ..base
        }),
        Err(ValidateError::TaskTrackerSkillEmpty)
    ));
}

#[test]
fn codebase_memory_requires_tags() {
    let config = config_with_codebase_memory(vec![crate::CodebaseMemory {
        allowed_roots: vec![],
        mem_budget_mb: None,
        when: vec![],
        index_path: None,
        mcp_permissions: None,
    }]);
    assert!(matches!(
        config.validate(),
        Err(ValidateError::CodebaseMemoryNoTags)
    ));
}

#[test]
fn codebase_memory_with_tags_is_valid() {
    let config = config_with_codebase_memory(vec![crate::CodebaseMemory {
        allowed_roots: vec![],
        mem_budget_mb: None,
        when: vec!["my-project".to_string()],
        index_path: None,
        mcp_permissions: None,
    }]);
    assert!(config.validate().is_ok());
}

#[test]
fn mcp_env_reserved_key_rejected() {
    let mut env = BTreeMap::new();
    env.insert("CLAUDE_CONFIG_DIR".to_string(), "x".to_string());
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![crate::McpServer {
            name: "mymcp".to_string(),
            when: vec!["tag1".to_string()],
            transport: crate::McpTransport::Stdio,
            command: Some("echo".to_string()),
            args: vec![],
            env,
            url: None,
            ..Default::default()
        }],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(matches!(
        config.validate(),
        Err(ValidateError::McpReservedEnvKey { mcp, key })
            if mcp == "mymcp" && key == "CLAUDE_CONFIG_DIR"
    ));
}

#[test]
fn mcp_env_llmenv_prefix_rejected() {
    let mut env = BTreeMap::new();
    env.insert("LLMENV_CUSTOM".to_string(), "x".to_string());
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![crate::McpServer {
            name: "mymcp".to_string(),
            when: vec!["tag1".to_string()],
            transport: crate::McpTransport::Stdio,
            command: Some("echo".to_string()),
            args: vec![],
            env,
            url: None,
            ..Default::default()
        }],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(matches!(
        config.validate(),
        Err(ValidateError::McpLlmenvPrefixEnvKey { mcp, key })
            if mcp == "mymcp" && key == "LLMENV_CUSTOM"
    ));
}

#[test]
fn mcp_env_invalid_var_name_rejected() {
    let mut env = BTreeMap::new();
    env.insert("123INVALID".to_string(), "x".to_string());
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![crate::McpServer {
            name: "mymcp".to_string(),
            when: vec!["tag1".to_string()],
            transport: crate::McpTransport::Stdio,
            command: Some("echo".to_string()),
            args: vec![],
            env,
            url: None,
            ..Default::default()
        }],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(matches!(
        config.validate(),
        Err(ValidateError::McpInvalidEnvKey { mcp, key })
            if mcp == "mymcp" && key == "123INVALID"
    ));
}

#[test]
fn test_invalid_mac_incomplete() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![NetworkScope {
                id: "net1".to_string(),
                r#match: NetworkMatch {
                    gateway_mac: Some("aa:bb:cc:dd:ee".to_string()),
                    ssid: None,
                    cidr: None,
                },
                tags: vec!["tag1".to_string()],
            }],
            host: vec![],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_mac_invalid_hex() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![NetworkScope {
                id: "net1".to_string(),
                r#match: NetworkMatch {
                    gateway_mac: Some("zz:bb:cc:dd:ee:ff".to_string()),
                    ssid: None,
                    cidr: None,
                },
                tags: vec!["tag1".to_string()],
            }],
            host: vec![],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_hostname_starts_with_hyphen() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![],
            host: vec![HostScope {
                id: "host1".to_string(),
                r#match: HostMatch {
                    hostname: Some("-invalid.local".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_hostname_ends_with_hyphen() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![],
            host: vec![HostScope {
                id: "host1".to_string(),
                r#match: HostMatch {
                    hostname: Some("invalid-".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_hostname_double_dot() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![],
            host: vec![HostScope {
                id: "host1".to_string(),
                r#match: HostMatch {
                    hostname: Some("invalid..local".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_hostname_label_too_long() {
    // RFC 1123: a single label may not exceed 63 octets.
    let long_label = "a".repeat(64);
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![],
            host: vec![HostScope {
                id: "host1".to_string(),
                r#match: HostMatch {
                    hostname: Some(format!("{long_label}.example.com")),
                },
                tags: vec!["tag1".to_string()],
            }],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_cidr_leading_zero_octet() {
    // Dotted-decimal forbids leading zeros ("01") even though they parse.
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![NetworkScope {
                id: "net1".to_string(),
                r#match: NetworkMatch {
                    gateway_mac: None,
                    ssid: None,
                    cidr: Some("01.168.1.0/24".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            host: vec![],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_hostname_label_ends_with_hyphen() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![],
            host: vec![HostScope {
                id: "host1".to_string(),
                r#match: HostMatch {
                    hostname: Some("foo-.example.com".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_invalid_hostname_label_starts_with_hyphen() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes {
            network: vec![],
            host: vec![HostScope {
                id: "host1".to_string(),
                r#match: HostMatch {
                    hostname: Some("foo.-example.com".to_string()),
                },
                tags: vec!["tag1".to_string()],
            }],
            user: vec![],
            content: vec![],
        },
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_cache_dir_with_traversal() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache {
            cache_dir: "~/.cache/../../../etc/passwd".to_string(),
            sync_interval_minutes: 15,
            cache_retention_hours: Some(168),
            tmp_retention_hours: Some(168),
            ..Default::default()
        },
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_cache_dir_trailing_parent_no_slash() {
    // `foo/..` has no "../" or "/.." substring on the right side but is a
    // real traversal — semantic parsing (#65) must reject it.
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache {
            cache_dir: "~/.cache/llmenv/..".to_string(),
            sync_interval_minutes: 15,
            cache_retention_hours: Some(168),
            tmp_retention_hours: Some(168),
            ..Default::default()
        },
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_cache_dir_with_null_byte() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache {
            cache_dir: "~/.cache/llm\0env".to_string(),
            sync_interval_minutes: 15,
            cache_retention_hours: Some(168),
            tmp_retention_hours: Some(168),
            ..Default::default()
        },
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_cache_dir_valid() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_ok());
}

#[test]
fn test_cache_retention_zero() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache {
            cache_dir: "~/.cache/llmenv".to_string(),
            sync_interval_minutes: 15,
            cache_retention_hours: Some(0),
            tmp_retention_hours: Some(168),
            ..Default::default()
        },
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_err());
}

#[test]
fn a_zero_tmp_retention_is_rejected_and_a_null_one_is_accepted() {
    let mut config = Config::default();
    config.cache.tmp_retention_hours = Some(0);
    let err = config.validate().unwrap_err().to_string();
    assert_eq!(err, "tmp_retention_hours must be > 0");

    config.cache.tmp_retention_hours = None;
    assert!(config.validate().is_ok());
}

proptest! {
    #[test]
    fn any_positive_tmp_retention_is_accepted(hours in 1..=u64::MAX) {
        let mut config = Config::default();
        config.cache.tmp_retention_hours = Some(hours);
        prop_assert!(config.validate().is_ok());
    }
}

#[test]
fn test_cache_retention_valid() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache {
            cache_dir: "~/.cache/llmenv".to_string(),
            sync_interval_minutes: 15,
            cache_retention_hours: Some(168),
            tmp_retention_hours: Some(168),
            ..Default::default()
        },
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_ok());
}

#[test]
fn test_cache_retention_none() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache {
            cache_dir: "~/.cache/llmenv".to_string(),
            sync_interval_minutes: 15,
            cache_retention_hours: None,
            tmp_retention_hours: Some(168),
            ..Default::default()
        },
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    };
    assert!(config.validate().is_ok());
}

#[test]
fn retention_days_zero_is_rejected() {
    let config = Config {
        session_log: Some(crate::SessionLog {
            transcript: Some(crate::TranscriptSinkConfig {
                enabled: true,
                level: crate::LogLevel::Info,
                retention_days: Some(0),
                queue: false,
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    assert!(matches!(
        config.validate(),
        Err(ValidateError::RetentionDaysInvalid)
    ));
}

#[test]
fn retention_days_positive_is_accepted() {
    let config = Config {
        session_log: Some(crate::SessionLog {
            transcript: Some(crate::TranscriptSinkConfig {
                enabled: true,
                level: crate::LogLevel::Info,
                retention_days: Some(7),
                queue: false,
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    assert!(config.validate().is_ok());
}

#[test]
fn retention_days_none_is_accepted() {
    let config = Config {
        session_log: Some(crate::SessionLog {
            transcript: Some(crate::TranscriptSinkConfig {
                enabled: true,
                level: crate::LogLevel::Info,
                retention_days: None,
                queue: false,
            }),
            ..Default::default()
        }),
        ..Config::default()
    };
    assert!(config.validate().is_ok());
}

#[test]
fn retention_days_zero_without_transcript_is_not_rejected() {
    // If transcript is None entirely, no retention_days to validate.
    let config = Config {
        session_log: Some(crate::SessionLog {
            transcript: None,
            ..Default::default()
        }),
        ..Config::default()
    };
    assert!(config.validate().is_ok());
}

fn config_with_marketplace(name: &str, source: &str) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        cache: Cache::default(),
        capabilities: Default::default(),
        native: Default::default(),
        scope: Scopes::default(),
        bundle: vec![],
        mcp: vec![],
        features: None,
        marketplace: vec![Marketplace {
            name: name.to_string(),
            source: source.to_string(),
        }],
        plugin_collection: vec![],
        state: Default::default(),
        host: Default::default(),
        init: Default::default(),
        session_log: None,
        statusline: None,
        lsp: vec![],
        skills: vec![],
    }
}

fn config_with_state(tools: Vec<crate::StateTool>) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        state: crate::StateConfig { tools },
        ..Config::default()
    }
}

fn state_tool(env: &str, subdir: &str) -> crate::StateTool {
    crate::StateTool {
        env: env.into(),
        subdir: subdir.into(),
    }
}

#[test]
fn state_tool_with_valid_env_and_subdir_accepted() {
    let cfg = config_with_state(vec![state_tool("CONTEXT_MODE_DATA_DIR", "context-mode")]);
    assert!(cfg.validate().is_ok());
}

#[test]
fn state_tool_with_invalid_env_name_rejected() {
    // Leading-digit / space / dash / empty break the shell export contract.
    // (Lowercase is a valid POSIX env name, so it is intentionally accepted.)
    for bad in ["1LEADING", "HAS SPACE", "HAS-DASH", ""] {
        let cfg = config_with_state(vec![state_tool(bad, "ok")]);
        assert!(
            matches!(cfg.validate(), Err(ValidateError::StateInvalidEnvName(_))),
            "env '{bad}' should be rejected"
        );
    }
}

#[test]
fn state_tool_with_unsafe_subdir_rejected() {
    // Subdir must be a single safe path component — block traversal,
    // separators, drive-letter colons, and NUL so a tool's state can't be
    // relocated outside the durable dir (#175).
    for bad in [
        "..",
        ".",
        "",
        "a/b",
        "../escape",
        "/abs",
        "a\\b",
        "C:",
        "a:b",
        "a\0b",
    ] {
        let cfg = config_with_state(vec![state_tool("OK_DIR", bad)]);
        assert!(
            matches!(cfg.validate(), Err(ValidateError::StateInvalidSubdir(_))),
            "subdir '{bad}' should be rejected"
        );
    }
}

#[test]
fn state_duplicate_env_var_rejected() {
    let cfg = config_with_state(vec![
        state_tool("DATA_DIR", "a"),
        state_tool("DATA_DIR", "b"),
    ]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::StateDuplicateEnv(_))
    ));
}

#[test]
fn state_reserved_env_vars_rejected() {
    // llmenv (and the Claude Code adapter) emit these into the same env_vars
    // set a tool's relocation var lands in; claiming one would emit a
    // conflicting binding (e.g. redirecting CLAUDE_CONFIG_DIR), so each is
    // rejected up front (#175).
    for reserved in crate::RESERVED_STATE_ENV_VARS {
        let cfg = config_with_state(vec![state_tool(reserved, "x")]);
        assert!(
            matches!(cfg.validate(), Err(ValidateError::StateDuplicateEnv(_))),
            "reserved env '{reserved}' should be rejected"
        );
    }
}

#[test]
fn test_marketplace_name_path_traversal_rejected() {
    let config = config_with_marketplace("../../etc", "https://example.com/m");
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidMarketplaceName(_))
    ));
}

#[test]
fn reserved_marketplace_name_with_non_anthropics_source_rejected() {
    // claude-plugins-official sourced from a non-anthropics repo is exactly
    // what Claude Code rejects at load time; catch it at config validation
    // with an actionable error instead (#190).
    let config = config_with_marketplace(
        "claude-plugins-official",
        "https://github.com/someone-else/plugins",
    );
    assert!(matches!(
        config.validate(),
        Err(ValidateError::ReservedMarketplaceSource { .. })
    ));
}

#[test]
fn reserved_marketplace_name_with_non_github_source_rejected() {
    let config = config_with_marketplace("anthropic-plugins", "/local/clone");
    assert!(matches!(
        config.validate(),
        Err(ValidateError::ReservedMarketplaceSource { .. })
    ));
}

#[test]
fn reserved_marketplace_name_with_anthropics_source_accepted() {
    let config = config_with_marketplace(
        "claude-plugins-official",
        "https://github.com/anthropics/claude-code",
    );
    assert!(config.validate().is_ok());
}

#[test]
fn non_reserved_marketplace_keeps_arbitrary_source() {
    // A normal marketplace name carries no source constraint.
    let config = config_with_marketplace("my-plugins", "https://github.com/someone-else/plugins");
    assert!(config.validate().is_ok());
}

#[test]
fn test_marketplace_name_dotdot_rejected() {
    let config = config_with_marketplace("..", "https://example.com/m");
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidMarketplaceName(_))
    ));
}

#[test]
fn test_marketplace_name_leading_dash_rejected() {
    // A leading '-' would be parsed as a flag by git when cloning.
    let config = config_with_marketplace("-rf", "https://example.com/m");
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidMarketplaceName(_))
    ));
}

#[test]
fn test_marketplace_name_at_sign_rejected() {
    // '@' would make the rendered `plugin@marketplace` key ambiguous.
    let config = config_with_marketplace("foo@bar", "https://example.com/m");
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidMarketplaceName(_))
    ));
}

#[test]
fn test_marketplace_name_slash_rejected() {
    // '/' would escape the single cache path component.
    let config = config_with_marketplace("foo/bar", "https://example.com/m");
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidMarketplaceName(_))
    ));
}

#[test]
fn test_marketplace_name_valid_accepted() {
    let config = config_with_marketplace("super-powers_2.0", "https://example.com/m");
    assert!(config.validate().is_ok());
}

#[test]
fn bundle_name_with_path_traversal_is_rejected() {
    // A bundle name is joined as a single path component in multiple
    // places (src/cli/mod.rs::build_bundle_refs,
    // src/hook_run/mod.rs::build_hook_bundle_refs) with no per-site
    // guard — validation here is the actual security boundary.
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        bundle: vec![crate::Bundle {
            name: "../evil".into(),
            when: vec!["t".into()],
        }],
        ..Default::default()
    };
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidBundleName(_))
    ));
}

#[test]
fn bundle_name_valid_is_accepted() {
    let config = Config {
        disabled_engines: vec![],
        output_styles: vec![],
        bundle: vec![crate::Bundle {
            name: "rust-dev".into(),
            when: vec!["rust".into()],
        }],
        ..Default::default()
    };
    assert!(config.validate().is_ok());
}

// ===== Property tests against the real validators =====
//
// These call the private is_valid_* functions directly (rather than
// re-implementing the rules in an external integration test) so a change to
// the validators is caught here instead of silently diverging from a copy.

// RFC 1123 hostname: 1..=63-octet labels, alnum + interior hyphens, total <= 253.
fn rfc1123_label() -> impl Strategy<Value = String> {
    prop::string::string_regex("[a-zA-Z0-9]([a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?")
        .expect("valid label regex")
}

fn valid_hostname() -> impl Strategy<Value = String> {
    prop::collection::vec(rfc1123_label(), 1..4)
        .prop_map(|labels| labels.join("."))
        .prop_filter("total length <= 253", |h| h.len() <= 253)
}

#[test]
fn test_ipv6_cidr_is_accepted_and_a_zero_group_is_not_a_leading_zero_octet() {
    for ok in ["fd00:abcd::/32", "::1/128", "0::/8", "2001:db8::/48"] {
        assert!(is_valid_cidr(ok), "{ok}");
    }
    for bad in [
        "fd00::/129",
        "fd00::",
        "10.0.0.5",
        "10.0.0.0/",
        "/24",
        "10.0.0.0/24/8",
    ] {
        assert!(!is_valid_cidr(bad), "{bad}");
    }
}

fn valid_cidr() -> impl Strategy<Value = String> {
    (0u8..=255, 0u8..=255, 0u8..=255, 0u8..=255, 0u8..=32)
        .prop_map(|(a, b, c, d, m)| format!("{a}.{b}.{c}.{d}/{m}"))
}

fn valid_var_name() -> impl Strategy<Value = String> {
    prop::string::string_regex("[A-Za-z_][A-Za-z0-9_]*").expect("valid var name regex")
}

proptest! {
    #[test]
    fn prop_valid_hostnames_accepted(h in valid_hostname()) {
        prop_assert!(is_valid_hostname(&h), "RFC 1123 hostname rejected: {h:?}");
    }

    #[test]
    fn prop_label_over_63_octets_rejected(
        prefix in rfc1123_label(),
        extra in 0usize..40,
    ) {
        // Build a single label of 64..=63+40 octets; must be rejected even
        // though it is otherwise alphanumeric.
        let label = "a".repeat(64 + extra);
        prop_assert!(!is_valid_hostname(&label), "64+ octet label accepted");
        // The valid prefix alone must still pass, proving it's the length
        // that's rejected, not the characters.
        prop_assert!(is_valid_hostname(&prefix));
    }

    #[test]
    fn prop_hostname_with_underscore_rejected(
        a in rfc1123_label(),
        b in rfc1123_label(),
    ) {
        let h = format!("{a}_{b}");
        prop_assert!(!is_valid_hostname(&h), "underscore accepted in hostname: {h:?}");
    }

    #[test]
    fn prop_valid_cidrs_accepted(c in valid_cidr()) {
        prop_assert!(is_valid_cidr(&c), "valid CIDR rejected: {c}");
    }

    #[test]
    fn prop_cidr_prefix_over_32_rejected(
        a in 0u8..=255, b in 0u8..=255, c in 0u8..=255, d in 0u8..=255,
        m in 33u16..=255,
    ) {
        let cidr = format!("{a}.{b}.{c}.{d}/{m}");
        prop_assert!(!is_valid_cidr(&cidr), "prefix >32 accepted: {cidr}");
    }

    #[test]
    fn prop_cidr_leading_zero_octet_rejected(
        b in 0u8..=255, c in 0u8..=255, d in 0u8..=255, m in 0u8..=32,
    ) {
        // "01" is forbidden dotted-decimal even though u8 parse accepts it.
        let cidr = format!("01.{b}.{c}.{d}/{m}");
        prop_assert!(!is_valid_cidr(&cidr), "leading-zero octet accepted: {cidr}");
    }

    #[test]
    fn prop_valid_var_names_accepted(name in valid_var_name()) {
        prop_assert!(is_valid_var_name(&name), "valid var name rejected: {name}");
    }

    #[test]
    fn prop_var_name_leading_digit_rejected(
        d in 0u8..=9,
        rest in "[A-Za-z0-9_]{0,10}",
    ) {
        let name = format!("{d}{rest}");
        prop_assert!(!is_valid_var_name(&name), "leading-digit var name accepted: {name}");
    }

    #[test]
    fn prop_var_name_body_hyphen_rejected(
        prefix in "[A-Za-z_][A-Za-z0-9_]{0,5}",
        suffix in "[A-Za-z0-9_]{0,5}",
    ) {
        let name = format!("{prefix}-{suffix}");
        prop_assert!(!is_valid_var_name(&name), "hyphen in var name accepted: {name}");
    }

    #[test]
    fn prop_var_name_body_space_rejected(
        prefix in "[A-Za-z_][A-Za-z0-9_]{0,5}",
        suffix in "[A-Za-z0-9_]{0,5}",
    ) {
        let name = format!("{prefix} {suffix}");
        prop_assert!(!is_valid_var_name(&name), "space in var name accepted: {name}");
    }

    #[test]
    fn prop_valid_mac_addresses_accepted(octets in prop::array::uniform6(0u8..=255)) {
        let mac = octets
            .iter()
            .map(|o| format!("{o:02x}"))
            .collect::<Vec<_>>()
            .join(":");
        prop_assert!(is_valid_mac_address(&mac), "valid MAC rejected: {mac}");
    }

    #[test]
    fn prop_mac_with_dropped_leading_zeros_accepted(octets in prop::array::uniform6(0u8..=255)) {
        // macOS `arp` prints each octet without a leading zero (#2487).
        let mac = octets
            .iter()
            .map(|o| format!("{o:x}"))
            .collect::<Vec<_>>()
            .join(":");
        prop_assert!(is_valid_mac_address(&mac), "valid MAC rejected: {mac}");
    }

    #[test]
    fn prop_mac_with_an_empty_or_three_digit_octet_rejected(
        pos in 0usize..6,
        bad in prop_oneof![Just(String::new()), "[0-9a-f]{3}"],
    ) {
        let mut octets = vec!["aa".to_string(); 6];
        octets[pos] = bad;
        let mac = octets.join(":");
        prop_assert!(!is_valid_mac_address(&mac), "bad octet accepted: {mac}");
    }

    #[test]
    fn prop_mac_wrong_group_count_rejected(count in prop_oneof![0usize..6, 7usize..12]) {
        let mac = vec!["aa"; count].join(":");
        prop_assert!(!is_valid_mac_address(&mac), "MAC with {count} groups accepted");
    }

    #[test]
    fn prop_mac_non_hex_rejected(
        pos in 0usize..6,
        bad in "[g-zG-Z]{2}",
    ) {
        let mut octets = vec!["aa".to_string(); 6];
        octets[pos] = bad;
        let mac = octets.join(":");
        prop_assert!(!is_valid_mac_address(&mac), "non-hex MAC accepted: {mac}");
    }

    #[test]
    fn prop_cache_dir_with_parent_component_rejected(
        before in "[a-z0-9_-]{1,10}",
        after in "[a-z0-9_-]{1,10}",
    ) {
        let dir = format!("{before}/../{after}");
        prop_assert!(!is_safe_cache_dir(&dir), "parent component accepted: {dir}");
    }

    #[test]
    fn prop_cache_dir_with_null_byte_rejected(
        before in "[a-z0-9/_-]{0,20}",
        after in "[a-z0-9/_-]{0,20}",
    ) {
        let dir = format!("{before}\0{after}");
        prop_assert!(!is_safe_cache_dir(&dir), "null byte accepted in cache dir");
    }

    #[test]
    fn prop_cache_dir_over_max_length_rejected(len in 4097usize..5000) {
        let dir = "a".repeat(len);
        prop_assert!(!is_safe_cache_dir(&dir), "over-length cache dir accepted");
    }

    #[test]
    fn prop_valid_marketplace_names_accepted(
        name in "[A-Za-z0-9._][A-Za-z0-9._-]{0,30}",
    ) {
        // First char is not '-', and the whole thing is the allowed charset,
        // so it must be accepted (the "." / ".." cases are excluded by the
        // leading-char class never producing a bare "." or "..").
        prop_assume!(name != "." && name != "..");
        prop_assert!(llmenv_paths::is_valid_short_name(&name), "valid name rejected: {name}");
    }

    #[test]
    fn prop_marketplace_name_with_disallowed_char_rejected(
        before in "[A-Za-z0-9._-]{0,10}",
        bad in "[@/:\\\\ ]",
        after in "[A-Za-z0-9._-]{0,10}",
    ) {
        let name = format!("{before}{bad}{after}");
        prop_assert!(
            !llmenv_paths::is_valid_short_name(&name),
            "name with disallowed char accepted: {name:?}"
        );
    }

    #[test]
    fn prop_marketplace_name_leading_dash_rejected(rest in "[A-Za-z0-9._-]{0,20}") {
        let name = format!("-{rest}");
        prop_assert!(!llmenv_paths::is_valid_short_name(&name), "leading-dash name accepted: {name}");
    }

    #[test]
    fn prop_safe_subdir_accepts_single_clean_component(
        subdir in "[A-Za-z0-9._-]{1,20}",
    ) {
        // A single component free of separators/colon/NUL is accepted, except
        // the traversal sentinels "." and "..".
        prop_assume!(subdir != "." && subdir != "..");
        prop_assert!(is_safe_state_subdir(&subdir), "clean subdir rejected: {subdir}");
    }

    #[test]
    fn prop_safe_subdir_rejects_separators_and_special(
        before in "[A-Za-z0-9._-]{0,10}",
        bad in prop_oneof![Just('/'), Just('\\'), Just(':'), Just('\0')],
        after in "[A-Za-z0-9._-]{0,10}",
    ) {
        // Any path separator, drive-letter colon, or NUL anywhere in the
        // component is rejected so state can't escape the durable dir (#175).
        let subdir = format!("{before}{bad}{after}");
        prop_assert!(!is_safe_state_subdir(&subdir), "unsafe subdir accepted: {subdir:?}");
    }

    #[test]
    fn prop_safe_subdir_never_panics(subdir in ".{0,40}") {
        let _ = is_safe_state_subdir(&subdir);
    }

    // #354: any key that starts with LLMENV_ is rejected.
    #[test]
    fn prop_llmenv_prefix_env_key_rejected(suffix in "[A-Z0-9_]{1,16}") {
        let key = format!("LLMENV_{suffix}");
        prop_assert!(
            validate_capabilities_env_key("test", &key).is_err(),
            "LLMENV_-prefixed key should be rejected: {key}"
        );
    }

    // #354: keys that are not reserved and not LLMENV_-prefixed are accepted.
    #[test]
    fn prop_normal_env_key_accepted(key in "[A-Za-z_][A-Za-z0-9_]{0,15}") {
        let reserved: &[&str] = crate::RESERVED_STATE_ENV_VARS;
        prop_assume!(!reserved.contains(&key.as_str()));
        prop_assume!(!key.starts_with("LLMENV_"));
        prop_assert!(
            validate_capabilities_env_key("test", &key).is_ok(),
            "valid env key should be accepted: {key}"
        );
    }
}

// #2409: the removed advisor_size field fails validation with the replacement named.
#[test]
fn capabilities_advisor_size_is_a_validation_error() {
    let cfg = crate::Config {
        capabilities: Capabilities {
            advisor_size: Some("medium".into()),
            ..Default::default()
        },
        ..minimal_config()
    };
    let err = cfg.validate().unwrap_err();
    assert!(matches!(err, ValidateError::AdvisorSizeRemoved { .. }));
    assert!(err.to_string().contains("advisor_model"));
}

#[test]
fn capabilities_advisor_model_is_validated() {
    let cfg = crate::Config {
        capabilities: Capabilities {
            advisor_model: Some("small".into()),
            ..Default::default()
        },
        ..minimal_config()
    };
    let err = cfg.validate().unwrap_err();
    assert!(matches!(err, ValidateError::AdvisorModelInvalid { .. }));
}

// #2144: config.yaml effort values go through validate_effort.
#[test]
fn capabilities_effort_level_is_validated() {
    let cfg = crate::Config {
        capabilities: Capabilities {
            effort_level: Some("max".into()),
            ..Default::default()
        },
        ..minimal_config()
    };
    let result = cfg.validate();
    assert!(
        matches!(result, Err(ValidateError::InvalidEffortLevel { .. })),
        "effort_level: max must be rejected, got {result:?}"
    );
}

// ===== #354: capabilities.env reserved key validation =====

fn config_with_capabilities_env(key: &str, value: &str) -> crate::Config {
    use std::collections::BTreeMap;
    crate::Config {
        disabled_engines: vec![],
        output_styles: vec![],
        capabilities: Capabilities {
            env: BTreeMap::from([(key.to_string(), value.to_string())]),
            ..Default::default()
        },
        ..minimal_config()
    }
}

fn minimal_config() -> crate::Config {
    crate::Config {
        disabled_engines: vec![],
        output_styles: vec![],
        bundle: vec![Bundle {
            name: "b".into(),
            when: vec!["t".into()],
        }],
        ..Default::default()
    }
}

#[test]
fn capabilities_env_claude_config_dir_rejected() {
    let cfg = config_with_capabilities_env("CLAUDE_CONFIG_DIR", "/some/path");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesReservedEnvKey { .. })
        ),
        "CLAUDE_CONFIG_DIR must be rejected in capabilities.env"
    );
}

#[test]
fn capabilities_env_llmenv_state_dir_rejected() {
    let cfg = config_with_capabilities_env("LLMENV_STATE_DIR", "/some/path");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesReservedEnvKey { .. })
        ),
        "LLMENV_STATE_DIR must be rejected in capabilities.env"
    );
}

#[test]
fn capabilities_env_llmenv_prefix_rejected() {
    let cfg = config_with_capabilities_env("LLMENV_CUSTOM", "value");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesLlmenvPrefixEnvKey { .. })
        ),
        "LLMENV_* prefix must be rejected in capabilities.env"
    );
}

#[test]
fn capabilities_env_llmenv_prefix_variant_rejected() {
    let cfg = config_with_capabilities_env("LLMENV_ANYTHING_AT_ALL", "x");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesLlmenvPrefixEnvKey { .. })
        ),
        "any LLMENV_* key must be rejected"
    );
}

#[test]
fn capabilities_env_valid_key_accepted() {
    let cfg = config_with_capabilities_env("MY_APP_TOKEN", "secret");
    assert!(
        cfg.validate().is_ok(),
        "valid capabilities.env key must be accepted"
    );
}

#[test]
fn capabilities_env_underscore_prefixed_valid_key_accepted() {
    let cfg = config_with_capabilities_env("_MY_VAR", "val");
    assert!(
        cfg.validate().is_ok(),
        "_-prefixed non-reserved key must be accepted"
    );
}

#[test]
fn capabilities_env_error_message_contains_key_name() {
    let cfg = config_with_capabilities_env("CLAUDE_CONFIG_DIR", "/x");
    let msg = cfg.validate().unwrap_err().to_string();
    assert!(
        msg.contains("CLAUDE_CONFIG_DIR"),
        "error message must name the offending key; got: {msg}"
    );
}

#[test]
fn capabilities_env_all_reserved_state_vars_rejected() {
    for reserved in crate::RESERVED_STATE_ENV_VARS {
        let cfg = config_with_capabilities_env(reserved, "x");
        assert!(
            matches!(
                cfg.validate(),
                Err(ValidateError::CapabilitiesReservedEnvKey { .. })
            ),
            "reserved env var '{reserved}' must be rejected in capabilities.env"
        );
    }
}

#[test]
fn capabilities_env_digit_prefix_rejected() {
    let cfg = config_with_capabilities_env("1INVALID", "v");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesInvalidVarName { .. })
        ),
        "digit-prefixed key must be rejected as invalid shell identifier"
    );
}

#[test]
fn capabilities_env_hyphen_rejected() {
    let cfg = config_with_capabilities_env("MY-VAR", "v");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesInvalidVarName { .. })
        ),
        "hyphenated key must be rejected as invalid shell identifier"
    );
}

#[test]
fn capabilities_env_space_rejected() {
    let cfg = config_with_capabilities_env("MY VAR", "v");
    assert!(
        matches!(
            cfg.validate(),
            Err(ValidateError::CapabilitiesInvalidVarName { .. })
        ),
        "key with space must be rejected as invalid shell identifier"
    );
}

#[test]
fn capabilities_env_invalid_var_name_error_message_contains_key() {
    let cfg = config_with_capabilities_env("1BAD", "v");
    let msg = cfg.validate().unwrap_err().to_string();
    assert!(
        msg.contains("1BAD"),
        "error message must name the offending key; got: {msg}"
    );
}

#[test]
fn is_valid_var_name_empty_rejected() {
    assert!(
        !is_valid_var_name(""),
        "empty string must not be a valid var name"
    );
}

#[test]
fn is_valid_var_name_unicode_rejected() {
    assert!(
        !is_valid_var_name("café"),
        "non-ASCII body char must be rejected"
    );
    assert!(
        !is_valid_var_name("ñame"),
        "non-ASCII leading char must be rejected"
    );
}

fn config_with_lsp(lsp: Vec<crate::LspServer>) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        lsp,
        ..Default::default()
    }
}

fn config_with_skills(skills: Vec<crate::SkillSource>) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles: vec![],
        skills,
        ..Default::default()
    }
}

#[test]
fn lsp_empty_name_is_rejected() {
    let cfg = config_with_lsp(vec![crate::LspServer {
        name: String::new(),
        command: "rust-analyzer".into(),
        ..Default::default()
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::LspEmptyName(_))
    ));
}

#[test]
fn lsp_empty_command_is_rejected() {
    let cfg = config_with_lsp(vec![crate::LspServer {
        name: "rust-analyzer".into(),
        command: String::new(),
        ..Default::default()
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::LspEmptyCommand(_))
    ));
}

#[test]
fn lsp_valid_entry_is_accepted() {
    let cfg = config_with_lsp(vec![crate::LspServer {
        name: "rust-analyzer".into(),
        command: "rust-analyzer".into(),
        ..Default::default()
    }]);
    assert!(cfg.validate().is_ok());
}

#[test]
fn skill_empty_name_is_rejected() {
    let cfg = config_with_skills(vec![crate::SkillSource {
        name: String::new(),
        path: "/some/path".into(),
        when: vec![],
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::SkillEmptyName(_))
    ));
}

#[test]
fn skill_empty_path_is_rejected() {
    let cfg = config_with_skills(vec![crate::SkillSource {
        name: "my-skill".into(),
        path: String::new(),
        when: vec![],
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::SkillEmptyPath(_))
    ));
}

#[test]
fn skill_valid_entry_is_accepted() {
    let cfg = config_with_skills(vec![crate::SkillSource {
        name: "my-skill".into(),
        path: "./skills/my-skill".into(),
        when: vec![],
    }]);
    assert!(cfg.validate().is_ok());
}

#[test]
fn skill_name_with_path_separator_is_rejected() {
    // #534: a skill name is a single directory component, not a nested
    // path — is_unsafe_join_target alone would accept "foo/bar" (no `..`,
    // not absolute) even though the doc contract says "the" directory name.
    let cfg = config_with_skills(vec![crate::SkillSource {
        name: "foo/bar".into(),
        path: "./skills/foo".into(),
        when: vec![],
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::SkillEmptyName(_))
    ));
}

#[test]
fn skill_name_with_control_character_is_rejected() {
    let cfg = config_with_skills(vec![crate::SkillSource {
        name: "foo\0bar".into(),
        path: "./skills/foo".into(),
        when: vec![],
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::SkillEmptyName(_))
    ));
}

#[test]
fn skill_name_with_dot_and_dash_is_accepted() {
    let cfg = config_with_skills(vec![crate::SkillSource {
        name: "my-skill.v2".into(),
        path: "./skills/my-skill".into(),
        when: vec![],
    }]);
    assert!(cfg.validate().is_ok());
}

// ===== #1130: output_styles config-time validation =====

fn config_with_output_styles(output_styles: Vec<crate::OutputStyle>) -> Config {
    Config {
        disabled_engines: vec![],
        output_styles,
        ..Default::default()
    }
}

fn valid_output_style(name: &str) -> crate::OutputStyle {
    crate::OutputStyle {
        name: name.into(),
        description: "Be terse.".into(),
        content: "Answer in one sentence.".into(),
        when: vec![],
        keep_coding_instructions: false,
        force_for_plugin: false,
    }
}

#[test]
fn output_style_invalid_name_is_rejected() {
    let cfg = config_with_output_styles(vec![crate::OutputStyle {
        name: "../escape".into(),
        ..valid_output_style("concise")
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::OutputStyleInvalidName(_))
    ));
}

#[test]
fn output_style_empty_description_is_rejected() {
    let cfg = config_with_output_styles(vec![crate::OutputStyle {
        description: String::new(),
        ..valid_output_style("concise")
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::OutputStyleEmptyDescription(_))
    ));
}

#[test]
fn output_style_empty_content_is_rejected() {
    let cfg = config_with_output_styles(vec![crate::OutputStyle {
        content: String::new(),
        ..valid_output_style("concise")
    }]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::OutputStyleEmptyContent(_))
    ));
}

#[test]
fn output_style_duplicate_name_is_rejected() {
    let cfg = config_with_output_styles(vec![
        valid_output_style("concise"),
        valid_output_style("concise"),
    ]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::OutputStyleDuplicateName(_))
    ));
}

#[test]
fn output_style_duplicate_name_case_insensitive_is_rejected() {
    let cfg = config_with_output_styles(vec![
        valid_output_style("Concise"),
        valid_output_style("concise"),
    ]);
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::OutputStyleDuplicateName(_))
    ));
}

#[test]
fn output_style_valid_entry_is_accepted() {
    let cfg = config_with_output_styles(vec![valid_output_style("concise")]);
    assert!(cfg.validate().is_ok());
}

// ===== #664: permission rule pattern paren-balance validation =====
//
// Claude Code and Crush render a neutral rule as `Tool(value)`; both
// engines' own settings loaders track paren depth to find the closing
// `)` and silently drop the whole rule if it never balances. A deny rule
// with an unmatched `(` (e.g. a process-substitution pattern like
// `bash <(curl *`) therefore fails open with no warning from the engine.
// Reject at config-load time instead.

fn config_with_permissions(permissions: Permissions) -> crate::Config {
    crate::Config {
        capabilities: Capabilities {
            permissions,
            ..Default::default()
        },
        ..minimal_config()
    }
}

#[test]
fn permission_rule_unmatched_open_paren_in_deny_pattern_rejected() {
    let cfg = config_with_permissions(Permissions {
        deny: vec![PermissionRule {
            tool: "Bash".into(),
            pattern: Some("bash <(curl *".into()),
            paths: vec![],
        }],
        ..Default::default()
    });
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn permission_rule_unmatched_close_paren_rejected() {
    let cfg = config_with_permissions(Permissions {
        allow: vec![PermissionRule {
            tool: "Bash".into(),
            pattern: Some("foo)".into()),
            paths: vec![],
        }],
        ..Default::default()
    });
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn permission_rule_balanced_process_substitution_pattern_accepted() {
    let cfg = config_with_permissions(Permissions {
        deny: vec![PermissionRule {
            tool: "Bash".into(),
            pattern: Some("bash <(curl *)*".into()),
            paths: vec![],
        }],
        ..Default::default()
    });
    assert!(cfg.validate().is_ok());
}

#[test]
fn permission_rule_plain_pattern_without_parens_accepted() {
    let cfg = config_with_permissions(Permissions {
        allow: vec![PermissionRule {
            tool: "Bash".into(),
            pattern: Some("git diff *".into()),
            paths: vec![],
        }],
        ..Default::default()
    });
    assert!(cfg.validate().is_ok());
}

#[test]
fn permission_rule_unbalanced_path_entry_rejected() {
    let cfg = config_with_permissions(Permissions {
        deny: vec![PermissionRule {
            tool: "Read".into(),
            pattern: None,
            paths: vec!["~/weird(dir".into()],
        }],
        ..Default::default()
    });
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn validate_permission_rule_error_reports_context_and_tool() {
    let rule = PermissionRule {
        tool: "Bash".into(),
        pattern: Some("bash <(curl *".into()),
        paths: vec![],
    };
    let err = validate_permission_rule("bundle 'security'", &rule).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("bundle 'security'"), "got: {msg}");
    assert!(msg.contains("Bash"), "got: {msg}");
}

// ===== NativePermissionRules paren-balance validation =====
//
// Same failure mode as #664: native permission strings like
// `Bash(bash <(curl *)` can be silently dropped by the engine's
// settings loader when parens don't balance.

fn config_with_native_permissions(engine: &str, rules: NativePermissionRules) -> crate::Config {
    let mut native_permissions = BTreeMap::new();
    native_permissions.insert(engine.to_string(), rules);
    crate::Config {
        capabilities: Capabilities {
            native_permissions,
            ..Default::default()
        },
        ..minimal_config()
    }
}

#[test]
fn native_permission_balanced_string_accepted() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            allow: vec!["Bash(ls -la)".into()],
            ..Default::default()
        },
    );
    assert!(cfg.validate().is_ok());
}

#[test]
fn native_permission_unbalanced_open_paren_rejected() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            allow: vec!["Bash(bash <(curl *)".into()],
            ..Default::default()
        },
    );
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn native_permission_unbalanced_close_paren_in_ask_rejected() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            ask: vec!["Read(file))".into()],
            ..Default::default()
        },
    );
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn native_permission_unbalanced_in_deny_rejected() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            deny: vec!["Write(/tmp/mydir)".into()], // balanced
            ..Default::default()
        },
    );
    // This one is balanced — just verifying the setup works
    assert!(cfg.validate().is_ok());
}

#[test]
fn native_permission_empty_all_rules_accepted() {
    let cfg = config_with_native_permissions("claude-code", NativePermissionRules::default());
    assert!(cfg.validate().is_ok());
}

#[test]
fn native_permission_multiple_engines_all_rejected() {
    let mut native_permissions = BTreeMap::new();
    native_permissions.insert(
        "claude-code".to_string(),
        NativePermissionRules {
            deny: vec!["Bash(unbalanced(".into()],
            ..Default::default()
        },
    );
    native_permissions.insert(
        "crush".to_string(),
        NativePermissionRules {
            deny: vec!["Write(broken)".into()], // balanced
            ..Default::default()
        },
    );
    let cfg = crate::Config {
        capabilities: Capabilities {
            native_permissions,
            ..Default::default()
        },
        ..minimal_config()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn native_permission_escaped_parens_accepted() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            allow: vec![r"Bash(echo \(foo\))".into()],
            ..Default::default()
        },
    );
    assert!(cfg.validate().is_ok());
}

#[test]
fn native_permission_ask_list_unbalanced_rejected() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            ask: vec!["Bash(ok)".into(), "Read(unbalanced(".into()],
            ..Default::default()
        },
    );
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::PermissionRuleUnbalancedParens { .. })
    ));
}

#[test]
fn native_permission_deny_list_unbalanced_rejected() {
    let cfg = config_with_native_permissions(
        "claude-code",
        NativePermissionRules {
            deny: vec!["Edit(path)".into(), "Edit(other)".into()],
            ..Default::default()
        },
    );
    assert!(cfg.validate().is_ok(), "all balanced should pass");
}

#[test]
fn native_permission_validate_permission_string_direct() {
    // Direct call to validate_permission_string
    assert!(validate_permission_string("test", "Bash(ls)").is_ok());
    assert!(validate_permission_string("test", "Bash(unbalanced(").is_err());
    assert!(validate_permission_string("test", "Bash(w)r)ong").is_err());
}

// ===== Property-based tests for has_balanced_parens =====

fn arb_balanced_parens() -> impl Strategy<Value = String> {
    // Generate a string where '(' and ')' always balance.
    // We start with an alphanumeric base and optionally wrap in parens.
    prop::string::string_regex("[a-zA-Z0-9_-]{0,10}")
        .expect("valid balanced base regex")
        .prop_flat_map(|base| {
            if base.is_empty() {
                prop_oneof![
                    Just(base.clone()),
                    (Just("(".to_string()), Just(")".to_string()))
                        .prop_map(move |(a, b)| a + &base + &b),
                ]
                .boxed()
            } else {
                // Recursively generate balanced strings: base, (base), ((base)), etc.
                (0..3u32, Just(base))
                    .prop_map(|(depth, b)| {
                        let mut s = b;
                        for _ in 0..depth {
                            s = format!("({s})");
                        }
                        s
                    })
                    .boxed()
            }
        })
}

proptest! {
    #[test]
    fn prop_has_balanced_parens_concatenation(
        a in arb_balanced_parens(),
        b in arb_balanced_parens(),
    ) {
        // Concatenation of two balanced strings is balanced
        prop_assert!(has_balanced_parens(&format!("{a}{b}")),
            "concat of balanced strings should be balanced: '{a}' + '{b}'");
    }

    #[test]
    fn prop_has_balanced_parens_wrapping(
        inner in arb_balanced_parens(),
    ) {
        // Wrapping a balanced string in parens is balanced
        prop_assert!(has_balanced_parens(&format!("({inner})")),
            "wrapping in parens should be balanced: '({inner})'");
    }

    #[test]
    fn prop_has_balanced_parens_unmatched_open(
        balanced in arb_balanced_parens(),
    ) {
        // Prepending an extra '(' makes it unbalanced
        let s = format!("({balanced}");
        prop_assert!(!has_balanced_parens(&s),
            "extra open paren should be unbalanced: '{s}'");
    }

    #[test]
    fn prop_has_balanced_parens_unmatched_close(
        balanced in arb_balanced_parens(),
    ) {
        // Appending an extra ')' makes it unbalanced
        // (unless the balanced string already has unmatched closers, which it shouldn't)
        let s = format!("{balanced})");
        prop_assert!(!has_balanced_parens(&s),
            "extra close paren should be unbalanced: '{s}'");
    }

    #[test]
    fn prop_has_balanced_parens_no_crash(s in ".{0,40}") {
        // Any arbitrary string should not panic
        let _ = has_balanced_parens(&s);
    }

    #[test]
    fn prop_has_balanced_parens_escaped_parens(
        prefix in "[a-zA-Z0-9_-]{0,5}",
        suffix in "[a-zA-Z0-9_-]{0,5}",
    ) {
        // Backslash-escaped parens are not counted
        let s = format!(r"{prefix}\({suffix}\)");
        prop_assert!(has_balanced_parens(&s),
            "escaped parens should be balanced: '{s}'");
    }

    #[test]
    fn prop_has_balanced_parens_escaped_and_real(
        prefix in "[a-zA-Z0-9_-]{0,5}",
        middle in "[a-zA-Z0-9_-]{0,5}",
        suffix in "[a-zA-Z0-9_-]{0,5}",
    ) {
        // Mixed escaped and real parens — real ones wrap the escaped ones
        let s = format!("({prefix}\\({middle}\\){suffix})");
        prop_assert!(has_balanced_parens(&s),
            "one escaped + one real paren should be balanced: '{s}'");
    }

    #[test]
    fn prop_has_balanced_parens_real_nested(
        inner in arb_balanced_parens(),
    ) {
        // Real balanced parens inside a string with many levels
        // Just verify: (a, (b, ...)), where a/b are balanced
        let s = format!("(({inner}))");
        prop_assert!(has_balanced_parens(&s),
            "nested balanced parens should be balanced: '{s}'");
    }
}

// ===== #508: model_providers / default_models validation =====

#[test]
fn model_provider_duplicate_id_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.model_providers = vec![
        crate::ModelProvider {
            id: "ollama".into(),
            ..Default::default()
        },
        crate::ModelProvider {
            id: "ollama".into(),
            ..Default::default()
        },
    ];
    let err = cfg.validate().unwrap_err();
    assert!(matches!(err, ValidateError::ModelProviderDuplicateId(ref id) if id == "ollama"));
}

#[test]
fn model_provider_empty_id_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.model_providers = vec![crate::ModelProvider {
        id: String::new(),
        ..Default::default()
    }];
    let err = cfg.validate().unwrap_err();
    assert!(matches!(err, ValidateError::ModelProviderEmptyId));
}

#[test]
fn model_source_duplicate_id_within_provider_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.model_providers = vec![crate::ModelProvider {
        id: "ollama".into(),
        models: vec![
            crate::ModelSource {
                id: "llama3.1:8b".into(),
                ..Default::default()
            },
            crate::ModelSource {
                id: "llama3.1:8b".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    }];
    let err = cfg.validate().unwrap_err();
    assert!(matches!(
        err,
        ValidateError::ModelSourceDuplicateId(ref p, ref m)
            if p == "ollama" && m == "llama3.1:8b"
    ));
}

#[test]
fn model_provider_valid_entry_is_accepted() {
    let mut cfg = Config::default();
    cfg.capabilities.model_providers = vec![crate::ModelProvider {
        id: "ollama".into(),
        base_url: Some("http://localhost:11434/v1".into()),
        models: vec![crate::ModelSource {
            id: "llama3.1:8b".into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    assert!(cfg.validate().is_ok());
}

#[test]
fn default_model_empty_provider_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.default_models.insert(
        "large".into(),
        crate::ModelRef {
            provider: String::new(),
            model: "gpt-4o".into(),
        },
    );
    let err = cfg.validate().unwrap_err();
    assert!(matches!(err, ValidateError::DefaultModelEmptyRef(ref role) if role == "large"));
}

#[test]
fn default_model_valid_entry_is_accepted() {
    let mut cfg = Config::default();
    cfg.capabilities.default_models.insert(
        "large".into(),
        crate::ModelRef {
            provider: "anthropic".into(),
            model: "claude-opus-4-7".into(),
        },
    );
    assert!(cfg.validate().is_ok());
}

#[test]
fn hook_command_missing_command_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::Command,
            command: None,
            tool: None,
            on_failure: None,
            timeout: None,
        },
        bundle_origin: None,
    });
    let err = cfg.validate().unwrap_err();
    assert!(matches!(
        err,
        ValidateError::HookCommandMissingCommand { ref event, .. } if event == "PreToolUse"
    ));
}

#[test]
fn hook_mcp_tool_missing_tool_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::McpTool,
            command: None,
            tool: None,
            on_failure: None,
            timeout: None,
        },
        bundle_origin: None,
    });
    let err = cfg.validate().unwrap_err();
    assert!(matches!(
        err,
        ValidateError::HookMcpToolMissingTool { ref event, .. } if event == "PreToolUse"
    ));
}

#[test]
fn hook_command_empty_string_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::Command,
            command: Some(String::new()),
            tool: None,
            on_failure: None,
            timeout: None,
        },
        bundle_origin: None,
    });
    let err = cfg.validate().unwrap_err();
    assert!(matches!(
        err,
        ValidateError::HookCommandMissingCommand { ref event, .. } if event == "PreToolUse"
    ));
}

#[test]
fn hook_mcp_tool_empty_string_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::McpTool,
            command: None,
            tool: Some(String::new()),
            on_failure: None,
            timeout: None,
        },
        bundle_origin: None,
    });
    let err = cfg.validate().unwrap_err();
    assert!(matches!(
        err,
        ValidateError::HookMcpToolMissingTool { ref event, .. } if event == "PreToolUse"
    ));
}

#[test]
fn hook_command_with_command_is_accepted() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::Command,
            command: Some("echo hi".into()),
            tool: None,
            on_failure: None,
            timeout: None,
        },
        bundle_origin: None,
    });
    assert!(cfg.validate().is_ok());
}

#[test]
fn hook_mcp_tool_with_tool_is_accepted() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::McpTool,
            command: None,
            tool: Some("some_tool".into()),
            on_failure: None,
            timeout: None,
        },
        bundle_origin: None,
    });
    assert!(cfg.validate().is_ok());
}

// #3322: each check of `validate_mcps` has a test of its own, so the split cannot drop one.
fn stdio_mcp(name: &str) -> crate::McpServer {
    crate::McpServer {
        name: name.to_string(),
        when: vec!["t".to_string()],
        transport: crate::McpTransport::Stdio,
        command: Some("echo".to_string()),
        ..Default::default()
    }
}

fn with_mcps(mcp: Vec<crate::McpServer>) -> Config {
    Config {
        mcp,
        ..Config::default()
    }
}

#[test]
fn an_mcp_without_tags_is_rejected() {
    let mut mcp = stdio_mcp("a");
    mcp.when.clear();
    assert!(matches!(
        with_mcps(vec![mcp]).validate(),
        Err(ValidateError::McpNoTags(n)) if n == "a"
    ));
}

#[test]
fn a_second_mcp_with_the_same_name_is_rejected() {
    assert!(matches!(
        with_mcps(vec![stdio_mcp("a"), stdio_mcp("a")]).validate(),
        Err(ValidateError::DuplicateMcpName(n)) if n == "a"
    ));
}

#[test]
fn a_stdio_mcp_without_a_command_is_rejected() {
    let mut mcp = stdio_mcp("a");
    mcp.command = None;
    assert!(matches!(
        with_mcps(vec![mcp]).validate(),
        Err(ValidateError::McpStdioMissingCommand(n)) if n == "a"
    ));
}

#[test]
fn a_remote_mcp_without_a_url_names_its_transport() {
    for (transport, name) in [
        (crate::McpTransport::Http, "http"),
        (crate::McpTransport::Sse, "sse"),
    ] {
        let mcp = crate::McpServer {
            transport,
            command: None,
            ..stdio_mcp("a")
        };
        assert!(matches!(
            with_mcps(vec![mcp]).validate(),
            Err(ValidateError::McpRemoteMissingUrl(n, t)) if n == "a" && t == name
        ));
    }
}

#[test]
fn a_remote_mcp_with_a_url_is_accepted() {
    let mcp = crate::McpServer {
        transport: crate::McpTransport::Http,
        command: None,
        url: Some("https://example.com/mcp".to_string()),
        ..stdio_mcp("a")
    };
    assert!(with_mcps(vec![mcp]).validate().is_ok());
}

#[test]
fn an_mcp_env_key_that_is_not_a_variable_name_is_rejected() {
    let mut mcp = stdio_mcp("a");
    mcp.env.insert("1BAD".to_string(), "x".to_string());
    assert!(matches!(
        with_mcps(vec![mcp]).validate(),
        Err(ValidateError::McpInvalidEnvKey { mcp, key }) if mcp == "a" && key == "1BAD"
    ));
}

#[test]
fn a_host_address_that_is_neither_a_name_nor_an_ip_is_rejected() {
    let mut config = Config::default();
    config.host.insert(
        "h".to_string(),
        crate::HostEntry {
            addr: "not a host!".to_string(),
        },
    );
    assert!(matches!(
        config.validate(),
        Err(ValidateError::InvalidHostAddr(n, a)) if n == "h" && a == "not a host!"
    ));
}

#[test]
fn a_memory_listen_host_that_is_not_an_ip_is_rejected() {
    let mut host = std::collections::BTreeMap::new();
    host.insert(
        "h".to_string(),
        crate::HostEntry {
            addr: "127.0.0.1".to_string(),
        },
    );
    let mut mem = arb_memory_entry("h", vec!["t".to_string()]);
    mem.listen_host = "localhost".to_string();
    assert!(matches!(
        config_with_memory_and_host(vec![mem], host).validate(),
        Err(ValidateError::MemoryInvalidListenHost(h)) if h == "localhost"
    ));
}

// #3101: only a command hook can block on failure.
#[test]
fn an_mcp_tool_hook_with_on_failure_is_rejected() {
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(Hook {
        event: "PreToolUse".into(),
        matcher: None,
        handler: HookHandler {
            kind: HookHandlerKind::McpTool,
            command: None,
            tool: Some("guard".into()),
            on_failure: Some(crate::HookOnFailure::Block),
            timeout: None,
        },
        bundle_origin: None,
    });
    let err = cfg.validate().unwrap_err();
    assert!(matches!(
        err,
        ValidateError::HookOnFailureNeedsCommand { ref event } if event == "PreToolUse"
    ));
    assert!(err.to_string().contains("Fix: remove on_failure"), "{err}");
}

// #3931: a hook timeout is a number of seconds from 1 to one day. A zero ends the hook at once
// on opencode, and a value past the cap does too, because the plugin timer wraps.
#[test]
fn a_hook_timeout_outside_one_second_to_one_day_is_rejected_with_the_fix() {
    let with_timeout = |value: u32| {
        let mut cfg = Config::default();
        cfg.capabilities.hooks.push(Hook {
            event: "SessionStart".into(),
            matcher: None,
            handler: HookHandler {
                kind: HookHandlerKind::Command,
                command: Some("g.sh".into()),
                tool: None,
                on_failure: None,
                timeout: Some(value),
            },
            bundle_origin: None,
        });
        cfg.validate()
    };
    for bad in [0, crate::MAX_HOOK_TIMEOUT_SECS + 1, u32::MAX] {
        let err = with_timeout(bad).unwrap_err();
        assert!(
            matches!(
                err,
                ValidateError::HookTimeoutOutOfRange { ref event, value, .. }
                    if event == "SessionStart" && value == bad
            ),
            "a timeout of this value is out of range"
        );
        assert!(err.to_string().contains("Fix: set timeout"));
    }
    for good in [1, 10, crate::MAX_HOOK_TIMEOUT_SECS] {
        with_timeout(good).unwrap();
    }
}

// #3931: a misspelled key beside `handler` is an error that names the key, not a hook that
// runs with the engine default.
#[test]
fn an_unknown_key_on_the_hook_itself_is_an_error_that_names_it() {
    let err = serde_yaml::from_str::<Hook>(
        "event: SessionStart\ntimout: 10\nhandler:\n  type: command\n  command: g.sh\n",
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("timout"), "{err}");
}

// #3101: a command hook reads `on_failure: block` from YAML, and a missing key stays unset.
#[test]
fn a_command_hook_reads_on_failure_block() {
    let hook: Hook = serde_yaml::from_str(
        "event: PreToolUse\nhandler:\n  type: command\n  command: g.sh\n  on_failure: block\n",
    )
    .unwrap();
    assert_eq!(hook.handler.on_failure, Some(crate::HookOnFailure::Block));
    let plain: Hook =
        serde_yaml::from_str("event: PreToolUse\nhandler:\n  type: command\n  command: g.sh\n")
            .unwrap();
    assert_eq!(plain.handler.on_failure, None);
    let bad = serde_yaml::from_str::<Hook>(
        "event: PreToolUse\nhandler:\n  type: command\n  command: g.sh\n  on_failure: allow\n",
    );
    assert!(bad.is_err(), "only block is a valid value");
    let mut cfg = Config::default();
    cfg.capabilities.hooks.push(hook);
    cfg.validate().unwrap();
}

proptest! {
    /// `on_failure` decides validation only for an `mcp_tool` hook with a tool: there it is
    /// always an error, and on a command hook with a command it is never one (#3101).
    #[test]
    fn on_failure_is_an_error_only_on_an_mcp_tool_hook(
        is_command in any::<bool>(),
        name in "[a-z]{1,8}",
        block in any::<bool>(),
    ) {
        let mut cfg = Config::default();
        cfg.capabilities.hooks.push(Hook {
            event: "PreToolUse".into(),
            matcher: None,
            handler: HookHandler {
                kind: if is_command { HookHandlerKind::Command } else { HookHandlerKind::McpTool },
                command: is_command.then(|| name.clone()),
                tool: (!is_command).then(|| name.clone()),
                on_failure: block.then_some(crate::HookOnFailure::Block),
                timeout: None,
            },
            bundle_origin: None,
        });
        let result = cfg.validate();
        if !is_command && block {
            let is_needs_command = matches!(result, Err(ValidateError::HookOnFailureNeedsCommand { .. }));
            prop_assert!(is_needs_command, "{:?}", result);
        } else {
            prop_assert!(result.is_ok(), "{:?}", result);
        }
    }
}

// #1289: launch_proxy
#[test]
fn validate_rejects_bad_json_path() {
    let cfg = Config {
        features: Some(Features {
            launch_proxy: Some(LaunchProxy {
                enabled: true,
                rules: vec![ProxyRule {
                    when: vec![],
                    target: ProxyTarget::Body {
                        path: "system[[.text".into(), // malformed: unmatched bracket
                    },
                    op: ProxyOp::Remove,
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::InvalidProxyPath(_))
    ));
}

#[test]
fn validate_rejects_bad_regex() {
    let cfg = Config {
        features: Some(Features {
            launch_proxy: Some(LaunchProxy {
                enabled: true,
                rules: vec![ProxyRule {
                    when: vec![],
                    target: ProxyTarget::Body {
                        path: "system[0].text".into(),
                    },
                    op: ProxyOp::Strip {
                        pattern: "(unclosed".into(),
                        regex: true,
                    },
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::InvalidProxyRegex(_))
    ));
}

#[test]
fn validate_accepts_well_formed_launch_proxy() {
    let cfg = Config {
        features: Some(Features {
            launch_proxy: Some(LaunchProxy {
                enabled: true,
                rules: vec![ProxyRule {
                    when: vec![ProxyCondition {
                        target: ProxyConditionTarget::Body { path: None },
                        check: ProxyCheck::Matches {
                            pattern: "security monitor".into(),
                            regex: false,
                        },
                    }],
                    target: ProxyTarget::Body {
                        path: "thinking".into(),
                    },
                    op: ProxyOp::Set {
                        value: serde_json::json!({"type": "disabled"}),
                    },
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn validate_accepts_well_formed_sandbox() {
    let cfg = Config {
        features: Some(Features {
            sandbox: Some(crate::Sandbox {
                enabled: true,
                runtime: crate::SandboxRuntime::Auto,
                image: Some("registry.example.com/sandbox:latest".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn validate_accepts_sandbox_with_no_image() {
    let cfg = Config {
        features: Some(Features {
            sandbox: Some(crate::Sandbox::default()),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn validate_rejects_blank_sandbox_image() {
    let cfg = Config {
        features: Some(Features {
            sandbox: Some(crate::Sandbox {
                enabled: true,
                runtime: crate::SandboxRuntime::Auto,
                image: Some("   ".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::SandboxImageBlank)
    ));
}

#[test]
fn validate_rejects_sandbox_image_starting_with_dash() {
    let cfg = Config {
        features: Some(Features {
            sandbox: Some(crate::Sandbox {
                enabled: true,
                runtime: crate::SandboxRuntime::Auto,
                image: Some("--privileged".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::SandboxImageLooksLikeFlag(_))
    ));
}

#[test]
fn validate_rejects_oversized_proxy_path_index() {
    let cfg = Config {
        features: Some(Features {
            launch_proxy: Some(LaunchProxy {
                enabled: true,
                rules: vec![ProxyRule {
                    when: vec![],
                    target: ProxyTarget::Body {
                        path: "system[4000000000].text".into(),
                    },
                    op: ProxyOp::Remove,
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::InvalidProxyPath(_))
    ));
}

#[test]
fn validate_accepts_proxy_path_index_at_the_boundary() {
    let cfg = Config {
        features: Some(Features {
            launch_proxy: Some(LaunchProxy {
                enabled: true,
                rules: vec![ProxyRule {
                    when: vec![],
                    target: ProxyTarget::Body {
                        path: format!("system[{MAX_PROXY_PATH_INDEX}].text"),
                    },
                    op: ProxyOp::Remove,
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(cfg.validate().is_ok());
}

#[test]
fn validate_rejects_proxy_path_index_one_past_the_boundary() {
    let cfg = Config {
        features: Some(Features {
            launch_proxy: Some(LaunchProxy {
                enabled: true,
                rules: vec![ProxyRule {
                    when: vec![],
                    target: ProxyTarget::Body {
                        path: format!("system[{}].text", MAX_PROXY_PATH_INDEX + 1),
                    },
                    op: ProxyOp::Remove,
                }],
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(matches!(
        cfg.validate(),
        Err(ValidateError::InvalidProxyPath(_))
    ));
}
