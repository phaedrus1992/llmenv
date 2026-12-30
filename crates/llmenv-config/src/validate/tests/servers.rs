//! Generators for the server, plugin, and throttle entries of a config.

use super::*;

fn arb_transport() -> impl Strategy<Value = McpTransport> {
    prop_oneof![
        Just(McpTransport::Stdio),
        Just(McpTransport::Http),
        Just(McpTransport::Sse),
    ]
}

pub(super) fn arb_mcp_server() -> impl Strategy<Value = McpServer> {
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

pub(super) fn arb_marketplace() -> impl Strategy<Value = Marketplace> {
    (arb_string(), arb_string()).prop_map(|(name, source)| Marketplace { name, source })
}

pub(super) fn arb_plugin_collection() -> impl Strategy<Value = PluginCollection> {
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

pub(super) fn arb_throttle() -> impl Strategy<Value = Throttle> {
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
