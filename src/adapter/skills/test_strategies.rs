//! Proptest strategies shared by the adapter test modules, split from `skills.rs` for the module
//! budget.

/// Small string→string map for arbitrary environment/header fuzzing, shared
/// by adapter test modules. Keys are mixed-case — this codebase's proptest
/// string generators default to lowercase-only unless a field's real-world
/// values are meaningfully non-lowercase, and env var names (`API_TOKEN`)
/// and HTTP header names (`X-Api-Key`) join that list alongside URLs and
/// tool names like `Bash`. Values stay lowercase-only: unlike keys, map
/// values have no real-world casing convention to exercise.
#[cfg(test)]
pub(crate) fn arb_string_map()
-> impl proptest::prelude::Strategy<Value = std::collections::BTreeMap<String, String>> {
    proptest::collection::btree_map("[a-zA-Z][a-zA-Z0-9_-]{0,7}", "[a-z0-9_ ]{0,12}", 0..3)
}

/// Strategy for one `ResolvedMcp`'s kind/headers/timeout, keyed separately by
/// name so callers can build a name-unique list (see
/// [`arb_distinct_resolved_mcps`]) without the name generated here colliding
/// with a key generated elsewhere.
#[cfg(test)]
fn arb_resolved_mcp_body() -> impl proptest::prelude::Strategy<
    Value = (
        crate::mcp::resolve::ResolvedKind,
        std::collections::BTreeMap<String, String>,
        Option<u32>,
    ),
> {
    use proptest::prelude::*;

    use crate::mcp::resolve::ResolvedKind;

    let stdio = (
        "[a-z]{1,8}",
        proptest::collection::vec("[a-z]{1,6}", 0..3),
        arb_string_map(),
    )
        .prop_map(|(command, args, env)| ResolvedKind::Stdio { command, args, env });
    let remote = (
        "https?://[a-z0-9.]{3,20}",
        prop_oneof![
            Just(crate::config::McpTransport::Http),
            Just(crate::config::McpTransport::Sse),
        ],
    )
        .prop_map(|(url, transport)| ResolvedKind::Remote { url, transport });

    (
        prop_oneof![stdio, remote],
        arb_string_map(),
        proptest::option::of(0u32..10_000),
    )
}

/// A list of arbitrary `ResolvedMcp` with distinct names, keyed by name so
/// duplicates collapse naturally rather than needing a filter pass. Shared by
/// adapter test modules whose consuming code (`merge_mcp_into_claude_json`,
/// opencode's MCP-assembly loop) keys servers by name and can't handle
/// same-name-different-content collisions.
#[cfg(test)]
pub(crate) fn arb_distinct_resolved_mcps()
-> impl proptest::prelude::Strategy<Value = Vec<crate::mcp::resolve::ResolvedMcp>> {
    use proptest::prelude::*;

    use crate::mcp::resolve::ResolvedMcp;

    proptest::collection::btree_map("[a-z][a-z0-9_-]{0,10}", arb_resolved_mcp_body(), 0..5)
        .prop_map(|map| {
            map.into_iter()
                .map(|(name, (kind, headers, timeout))| ResolvedMcp {
                    always_load: None,
                    name,
                    kind,
                    headers,
                    timeout,
                    disabled_tools: vec![],
                    mcp_permissions: None,
                    memory_hook: None,
                })
                .collect()
        })
}

/// Strategy for a structured [`crate::config::PermissionRule`], shared by adapter
/// test modules (`claude_code.rs`, `opencode.rs`) that fuzz permission rendering.
/// Tool names are mixed-case (`Bash`, `WebFetch`) because real tool names are.
/// Patterns and paths stay paren-free so a generated value never resembles the
/// native `Tool(pattern)` grammar the renderers emit, which would make a
/// round-trip assertion pass for the wrong reason. The pattern may be an empty
/// string: `Some("")` is reachable from user config and both renderers must
/// handle it.
#[cfg(test)]
pub(crate) fn arb_permission_rule()
-> impl proptest::prelude::Strategy<Value = crate::config::PermissionRule> {
    use proptest::prelude::Strategy;

    (
        "[A-Za-z]{1,8}",
        proptest::option::of("[^()]{0,10}"),
        proptest::collection::vec("[^()]{1,8}", 0..3),
    )
        .prop_map(|(tool, pattern, paths)| crate::config::PermissionRule {
            tool,
            pattern,
            paths,
        })
}

/// Strategy for a single [`crate::config::HookHandler`], covering both handler
/// kinds — `Command` (a shell command string) and `McpTool` (an MCP tool
/// name) — since a hook config can be either. Shared by adapter test modules.
///
/// The field strategies come from `llmenv_util::testkit` (#1281): their
/// character classes deliberately include JSON/shell/template-escaping-
/// relevant characters (`"`, `\`, newline, `$`, `` ` ``, `{`, `}`, `'`) —
/// found missing during #1265's pre-pr-review: the plain-alnum-only charset
/// this replaced could never stress the JSON escaping `generate_shim_js`
/// (opencode) and the `settings.json` renderer (claude_code) both rely on
/// when splicing a hook command into their output. Shared so
/// `llmenv-config`'s schema round-trip tests exercise the same charset.
#[cfg(test)]
fn arb_hook_handler() -> impl proptest::prelude::Strategy<Value = crate::config::HookHandler> {
    use proptest::prelude::*;

    prop_oneof![
        llmenv_util::testkit::arb_hook_command_str().prop_map(|command| {
            crate::config::HookHandler {
                kind: crate::config::HookHandlerKind::Command,
                command: Some(command),
                tool: None,
                on_failure: None,
                timeout: None,
            }
        }),
        llmenv_util::testkit::arb_hook_tool_str().prop_map(|tool| crate::config::HookHandler {
            kind: crate::config::HookHandlerKind::McpTool,
            command: None,
            tool: Some(tool),
            on_failure: None,
            timeout: None,
        }),
    ]
}

/// Strategy for a single [`crate::config::Hook`], shared by adapter test
/// modules (`claude_code.rs`, `opencode.rs`). Hoisted for #1265: the two
/// adapters used to define their own `arb_hook`, and they had already
/// drifted — opencode's covered strictly less of `Hook`'s shape (command-only
/// handler, no matcher, unconstrained event names) than claude_code's
/// (both handler kinds, optional matcher, a fixed list of real event names).
/// This generates the union of both: real event names *and* arbitrary alpha
/// event strings, both handler kinds, and an optional matcher.
#[cfg(test)]
pub(crate) fn arb_hook() -> impl proptest::prelude::Strategy<Value = crate::config::Hook> {
    use proptest::prelude::*;

    let event = prop_oneof![
        proptest::sample::select(vec![
            "SessionStart",
            "PreToolUse",
            "PostToolUse",
            "UserPromptSubmit",
            "Stop",
        ])
        .prop_map(str::to_owned),
        "[A-Za-z]{3,16}",
    ];
    (
        event,
        proptest::option::of(llmenv_util::testkit::arb_hook_matcher()),
        arb_hook_handler(),
    )
        .prop_map(|(event, matcher, handler)| crate::config::Hook {
            event,
            matcher,
            handler,
            bundle_origin: None,
        })
}

/// Recursively-shaped arbitrary YAML for fragment fuzzing, shared by adapter test
/// modules (`claude_code.rs`, `crush.rs`) that need to fuzz native-fragment merging.
/// Bounded depth keeps generation cheap while still exercising nested
/// mappings/sequences.
#[cfg(test)]
pub(crate) fn arb_yaml_value(
    depth: u32,
) -> impl proptest::prelude::Strategy<Value = serde_yaml::Value> {
    use proptest::prelude::*;
    let leaf = prop_oneof![
        Just(serde_yaml::Value::Null),
        any::<bool>().prop_map(serde_yaml::Value::Bool),
        any::<i64>().prop_map(|n| serde_yaml::Value::Number(n.into())),
        "[a-z]{0,8}".prop_map(serde_yaml::Value::String),
    ];
    leaf.prop_recursive(depth, 16, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(serde_yaml::Value::Sequence),
            proptest::collection::vec(("[a-z]{1,6}", inner), 0..4).prop_map(|pairs| {
                let mut m = serde_yaml::Mapping::new();
                for (k, v) in pairs {
                    m.insert(serde_yaml::Value::String(k), v);
                }
                serde_yaml::Value::Mapping(m)
            }),
        ]
    })
}
