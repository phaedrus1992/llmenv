//! The `permissions` object of the Claude Code `settings.json` (#34, #888, #946, #972, #1322).
//!
//! Neutral rules and native rules share the three arrays, and each array is rendered here. Deny
//! outranks ask, and ask outranks allow, so a native rule drops a neutral rule of a weaker action
//! only, and no source can weaken a deny.

use std::collections::BTreeSet;

use crate::adapter::claude_code::settings_managed;
use crate::adapter::claude_code::{
    CBM_DESTRUCTIVE, CBM_MCP_PREFIX, CBM_MUTATION, CBM_READ_ONLY, CTX_DESTRUCTIVE, CTX_MUTATION,
    CTX_READ_ONLY, ICM_DESTRUCTIVE, ICM_MCP_PREFIX, ICM_MUTATION, ICM_READ_ONLY, NativeCover,
    PermBuckets, apply_mcp_tier_permissions, normalize_deprecated_tool, permission_mode_str,
    render_permission_rule,
};
use crate::adapter::mcp_tiers::McpTier;
use crate::mcp::resolve::MEMORY_MCP_NAME;
use crate::merge::MergedManifest;
use crate::util::dedup;

/// The native rule strings of the three actions, with the deprecated `Write(...)` form rewritten
/// (#888). A bundle that follows an old example gets the same rewrite as a neutral rule, before
/// the suppression and before the rule reaches `settings.json`.
struct NativeRules {
    allow: Vec<String>,
    ask: Vec<String>,
    deny: Vec<String>,
}

impl NativeRules {
    fn of(manifest: &MergedManifest) -> Self {
        let native = manifest.capabilities.native_permissions.get("claude_code");
        let normalize = |select: fn(&crate::config::NativePermissionRules) -> &[String]| {
            native.map_or_else(Vec::new, |n| {
                select(n)
                    .iter()
                    .map(|s| normalize_deprecated_tool(s))
                    .collect()
            })
        };
        Self {
            allow: normalize(|n| &n.allow),
            ask: normalize(|n| &n.ask),
            deny: normalize(|n| &n.deny),
        }
    }
}

/// Insert `permissions` and `autoMode` into the settings. `autoMode` is read from the user
/// settings only, which is the file that llmenv renders (#4258).
pub(super) fn insert_permission_settings(
    settings: &mut serde_json::Map<String, serde_json::Value>,
    out: &std::path::Path,
    manifest: &MergedManifest,
) {
    if let Some(permissions) = render_permissions(manifest, out) {
        settings.insert("permissions".into(), permissions);
    }
    settings.insert(
        "autoMode".into(),
        settings_managed::auto_mode(manifest, out),
    );
}

/// The `permissions` object, or `None` when no rule and no default mode is set.
fn render_permissions(
    manifest: &MergedManifest,
    out: &std::path::Path,
) -> Option<serde_json::Value> {
    let perms = &manifest.capabilities.permissions;
    let native = NativeRules::of(manifest);
    // Only deny and ask can outrank a neutral rule (deny > ask > allow), so a native allow set is
    // never a suppressor.
    let native_ask: BTreeSet<&str> = native.ask.iter().map(String::as_str).collect();
    let native_deny: BTreeSet<&str> = native.deny.iter().map(String::as_str).collect();

    let mut allow = render_action(&perms.allow, &native.allow, &[&native_deny, &native_ask]);
    let mut ask = render_action(&perms.ask, &native.ask, &[&native_deny]);
    let mut deny = render_action(&perms.deny, &native.deny, &[]);

    let cover = NativeCover {
        deny: &native_deny,
        ask: &native_ask,
    };
    let mut buckets = PermBuckets {
        allow: &mut allow,
        ask: &mut ask,
        deny: &mut deny,
    };
    context_mode_tiers(manifest, &mut buckets, &cover);
    icm_tiers(manifest, &mut buckets, &cover);
    codebase_memory_tiers(manifest, &mut buckets, &cover);
    allow.extend(settings_managed::allow_rules(manifest, out));

    dedup(&mut allow);
    dedup(&mut ask);
    dedup(&mut deny);
    drop_overlaps(&mut allow, &mut ask, &deny);
    permissions_object(perms, allow, ask, deny)
}

/// The rendered strings of the neutral rules of one action, then the native rules of that action.
/// A neutral string is dropped when a more authoritative native action holds it, unless this
/// action's own native list holds it too, so an agreeing pair still emits.
fn render_action(
    neutral: &[crate::config::PermissionRule],
    native_rules: &[String],
    outranking: &[&BTreeSet<&str>],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for rule in neutral {
        for s in render_permission_rule(rule) {
            let outranked = outranking.iter().any(|set| set.contains(s.as_str()));
            if outranked && !native_rules.contains(&s) {
                continue;
            }
            out.push(s);
        }
    }
    out.extend(native_rules.iter().cloned());
    dedup(&mut out);
    out
}

/// The tiers of the context-mode MCP, when its plugin is enabled (#946).
fn context_mode_tiers(
    manifest: &MergedManifest,
    buckets: &mut PermBuckets<'_>,
    cover: &NativeCover<'_>,
) {
    let enabled = manifest.plugins.iter().any(|p| {
        p.marketplace == crate::config::CONTEXT_MODE_MARKETPLACE
            && p.plugin == crate::config::CONTEXT_MODE_PLUGIN
    });
    if !enabled {
        return;
    }
    let overrides = manifest
        .capabilities
        .features
        .as_ref()
        .and_then(|f| f.context_mode.as_ref())
        .and_then(|c| c.mcp_permissions.as_ref());
    apply_mcp_tier_permissions(
        buckets,
        crate::config::CONTEXT_MODE_MCP_PREFIX,
        [
            (CTX_READ_ONLY, McpTier::ReadOnly),
            (CTX_MUTATION, McpTier::Mutation),
            (CTX_DESTRUCTIVE, McpTier::Destructive),
        ],
        overrides,
        cover,
    );
}

/// The tiers of the memory MCP, when it is wired.
fn icm_tiers(manifest: &MergedManifest, buckets: &mut PermBuckets<'_>, cover: &NativeCover<'_>) {
    let Some(icm) = manifest.mcps.iter().find(|m| m.name == MEMORY_MCP_NAME) else {
        return;
    };
    apply_mcp_tier_permissions(
        buckets,
        ICM_MCP_PREFIX,
        [
            (ICM_READ_ONLY, McpTier::ReadOnly),
            (ICM_MUTATION, McpTier::Mutation),
            (ICM_DESTRUCTIVE, McpTier::Destructive),
        ],
        icm.mcp_permissions.as_ref(),
        cover,
    );
}

/// The tiers of the codebase-memory MCP, when it is wired.
fn codebase_memory_tiers(
    manifest: &MergedManifest,
    buckets: &mut PermBuckets<'_>,
    cover: &NativeCover<'_>,
) {
    let name = crate::mcp::resolve::CODEBASE_MEMORY_MCP_NAME;
    let Some(cbm) = manifest.mcps.iter().find(|m| m.name == name) else {
        return;
    };
    apply_mcp_tier_permissions(
        buckets,
        CBM_MCP_PREFIX,
        [
            (CBM_READ_ONLY, McpTier::ReadOnly),
            (CBM_MUTATION, McpTier::Mutation),
            (CBM_DESTRUCTIVE, McpTier::Destructive),
        ],
        cbm.mcp_permissions.as_ref(),
        cover,
    );
}

/// Remove from a weaker array each rule that a stronger array holds (#1322). The suppression
/// above resolves neutral against native rules only, so a rule authored in both `allow` and
/// `deny` would land in both. This pass covers every source of the three arrays.
fn drop_overlaps(allow: &mut Vec<String>, ask: &mut Vec<String>, deny: &[String]) {
    let deny_set: BTreeSet<&str> = deny.iter().map(String::as_str).collect();
    ask.retain(|s| !deny_set.contains(s.as_str()));
    allow.retain(|s| !deny_set.contains(s.as_str()));
    let ask_set: BTreeSet<&str> = ask.iter().map(String::as_str).collect();
    allow.retain(|s| !ask_set.contains(s.as_str()));
}

/// The object for `settings.json`. All three arrays are emitted when any permission config
/// exists, so the shape matches the object schema of Claude Code even when one action is empty.
fn permissions_object(
    perms: &crate::config::Permissions,
    allow: Vec<String>,
    ask: Vec<String>,
    deny: Vec<String>,
) -> Option<serde_json::Value> {
    // The key of each boolean in `settings.json` (#3738, #3356).
    let scalars = [
        ("denyInsteadOfPrompting", perms.deny_instead_of_prompting),
        (
            "blockWritesOutsideWorkingDirectories",
            perms.block_writes_outside_working_directories,
        ),
        (
            "blockReadsOutsideWorkingDirectories",
            perms.block_reads_outside_working_directories,
        ),
    ];
    let empty = allow.is_empty() && ask.is_empty() && deny.is_empty();
    if empty && perms.default_mode.is_none() && scalars.iter().all(|(_, v)| v.is_none()) {
        return None;
    }
    let mut object = serde_json::Map::new();
    if let Some(mode) = perms.default_mode {
        object.insert(
            "defaultMode".into(),
            serde_json::json!(permission_mode_str(mode)),
        );
    }
    for (key, value) in scalars {
        if let Some(value) = value {
            object.insert(key.into(), serde_json::json!(value));
        }
    }
    object.insert("allow".into(), serde_json::json!(allow));
    object.insert("ask".into(), serde_json::json!(ask));
    object.insert("deny".into(), serde_json::json!(deny));
    Some(serde_json::Value::Object(object))
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::render_permissions;
    use crate::config::{PermissionMode, Permissions};
    use crate::merge::MergedManifest;
    use proptest::prelude::*;

    const KEYS: [&str; 3] = [
        "denyInsteadOfPrompting",
        "blockWritesOutsideWorkingDirectories",
        "blockReadsOutsideWorkingDirectories",
    ];

    fn rendered(permissions: Permissions) -> Option<serde_json::Value> {
        let mut manifest = MergedManifest::default();
        manifest.capabilities.permissions = permissions;
        render_permissions(&manifest, std::path::Path::new("/cfg"))
    }

    #[test]
    fn block_keys_render_with_their_own_value() {
        let object = rendered(Permissions {
            block_writes_outside_working_directories: Some(true),
            block_reads_outside_working_directories: Some(false),
            ..Default::default()
        })
        .expect("a set scalar must produce a permissions object");
        assert_eq!(
            object["blockWritesOutsideWorkingDirectories"],
            serde_json::json!(true)
        );
        assert_eq!(
            object["blockReadsOutsideWorkingDirectories"],
            serde_json::json!(false)
        );
    }

    #[test]
    fn unset_scalars_leave_no_key() {
        let object = rendered(Permissions {
            default_mode: Some(PermissionMode::Plan),
            ..Default::default()
        })
        .expect("a default mode must produce a permissions object");
        for key in KEYS {
            assert!(object.get(key).is_none(), "{key} must be absent: {object}");
        }
    }

    #[test]
    fn nothing_set_renders_only_the_read_rules_of_the_rendered_folders() {
        let object = rendered(Permissions::default()).expect("the managed rule is rendered");
        let allow = object["allow"].as_array().expect("allow is a list");
        let reads: Vec<&serde_json::Value> = allow
            .iter()
            .filter(|r| r.as_str().is_some_and(|r| r.starts_with("Read(")))
            .collect();
        assert!(
            reads
                .iter()
                .all(|r| r.as_str().is_some_and(|r| r.starts_with("Read(//cfg/")))
        );
        assert!(!allow.iter().any(|r| r == "Read(//cfg/**)"));
        for key in KEYS {
            assert!(object.get(key).is_none(), "{key} must not be set");
        }
        assert!(object.get("defaultMode").is_none());
    }

    proptest! {
        // Each key is present exactly when its scalar is set, with the same value, and a lone
        // scalar is enough to produce the object.
        #[test]
        fn each_key_is_present_iff_its_scalar_is_set(
            deny in proptest::option::of(any::<bool>()),
            writes in proptest::option::of(any::<bool>()),
            reads in proptest::option::of(any::<bool>()),
        ) {
            let object = rendered(Permissions {
                deny_instead_of_prompting: deny,
                block_writes_outside_working_directories: writes,
                block_reads_outside_working_directories: reads,
                ..Default::default()
            });
            let expected = [deny, writes, reads];
            let object = object.expect("the managed rule always produces an object");
            for (key, want) in KEYS.iter().zip(expected) {
                prop_assert_eq!(object.get(key).and_then(serde_json::Value::as_bool), want);
            }
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod served_icm_tests;
