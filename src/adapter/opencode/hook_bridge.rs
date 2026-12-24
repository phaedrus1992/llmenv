//! The opencode 2.x hook bridge: the static plugin `plugin/llmenv.js` and its hook table
//! `plugin/llmenv-hooks.json` (#2840).
//!
//! opencode 2.0 loads a plugin only from a default export with an `id` and a `setup` function.
//! The plugin is a fixed asset, so the per-config part is the JSON table beside it. opencode
//! loads only `.js` and `.ts` files from `plugin/`, so the table is not read as a plugin.

use std::path::{Path, PathBuf};

use crate::adapter::hook_program::hook_command;

/// opencode supports exactly these hook events via its JS plugin API.
/// See spec §3 for the event mapping.
pub(super) const SUPPORTED_HOOK_EVENTS: &[&str] = &[
    "SessionStart",
    "SessionEnd",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
    "SubagentStart",
    "SubagentStop",
    "Notification",
    "PreCompact",
    "PostModelSwitch",
    "PostToolBatch",
];

/// The plugin module. It reads `llmenv-hooks.json` from its own folder.
const PLUGIN_JS: &str = include_str!("plugin.js");

/// The longest that one user hook may run, in milliseconds, as the 1.x shim allowed.
const USER_HOOK_TIMEOUT_MS: u64 = 30_000;

/// The longest that one built-in `llmenv` hook may run. Each one reads local state only.
const BUILTIN_HOOK_TIMEOUT_MS: u64 = 5_000;

/// The tools whose edits the config guard checks: the Claude Code file tools, and opencode's
/// `patch`, which keeps its own name and writes files through a patch text.
const CONFIG_GUARD_MATCHER: &str = "Write|Edit|MultiEdit|patch";

/// The events whose plugin call passes a tool name, so a matcher on them selects calls. The
/// plugin passes the name as the subject: a tool name, an agent name, a compaction reason, or a
/// notification type. Any other event has no subject, so a matcher on it is rejected (#3003).
const EVENTS_WITH_TOOL_NAME: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "Notification",
    "SessionStart",
];

/// The neutral tools that `hook-run pre_tool_use` must see on opencode: the codebase-memory
/// `index_repository` guard (#1331), and `Bash` for the commit gate of the task tracker (#2456).
pub(super) fn pre_tool_hook_tools(manifest: &crate::merge::MergedManifest) -> Vec<&'static str> {
    let mut tools = Vec::new();
    if manifest
        .mcps
        .iter()
        .any(|m| m.name == crate::mcp::resolve::CODEBASE_MEMORY_MCP_NAME)
    {
        tools.push(crate::hook_run::cbm_index_guard::INDEX_REPOSITORY_TOOL);
    }
    let enforce_commit = manifest
        .capabilities
        .features
        .as_ref()
        .and_then(|f| f.task_tracker.as_ref())
        .is_some_and(|t| t.enabled && t.enforce_commit);
    if enforce_commit {
        tools.push("Bash");
    }
    tools
}

/// A lifecycle registration that the engine-neutral events add to the hook table (#1439, #382).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LifecycleHook {
    /// The opencode event that runs the command.
    pub(super) event: &'static str,
    /// The `hook-run` command for one engine-neutral event.
    pub(super) command: String,
    /// Whether a failed or timed-out run blocks the tool call, as the gate does.
    pub(super) fail_closed: bool,
}

/// Write the plugin and its hook table into `out/plugin`, and return the owned paths.
///
/// `pre_tools` are the neutral tool names that get `hook-run pre_tool_use`: the
/// `index_repository` name guard (#1331) and the commit gate (#2456). A hook that runs on every
/// tool call costs each call, so the entry names these tools only, and none means no entry.
/// opencode 2.x has no todo tool, so the tracker has nothing to redirect there.
pub(super) fn write(
    out: &Path,
    hooks: &[crate::config::Hook],
    pre_tools: &[&str],
    mcp_servers: &[&str],
    lifecycle: &[LifecycleHook],
    bundle_env: &std::collections::BTreeMap<String, String>,
) -> anyhow::Result<Vec<PathBuf>> {
    use anyhow::Context as _;

    let mut table = hook_table(hooks, pre_tools, mcp_servers, lifecycle)?;
    // The plugin sets the temp variables, so a value of a bundle must reach it (#4260).
    table["env"] = serde_json::json!(crate::adapter::temp_dir::bundle_temp_vars(bundle_env));
    let plugin_dir = out.join("plugin");
    std::fs::create_dir_all(&plugin_dir)
        .with_context(|| format!("creating {}", plugin_dir.display()))?;
    for (name, bytes) in [
        ("llmenv.js", PLUGIN_JS.as_bytes().to_vec()),
        ("llmenv-hooks.json", serde_json::to_vec(&table)?),
    ] {
        let path = plugin_dir.join(name);
        crate::paths::write_owner_only(&path, &bytes)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(vec![
        PathBuf::from("plugin/llmenv.js"),
        PathBuf::from("plugin/llmenv-hooks.json"),
    ])
}

/// The hook table: the user hooks and the built-in hooks, the opencode tool map, and the MCP
/// namespaces. A hook keeps its matcher, so it runs only for the tools it names.
pub(super) fn hook_table(
    hooks: &[crate::config::Hook],
    pre_tools: &[&str],
    mcp_servers: &[&str],
    lifecycle: &[LifecycleHook],
) -> anyhow::Result<serde_json::Value> {
    let mut entries: Vec<serde_json::Value> = Vec::new();
    for hook in hooks {
        entries.extend(user_hook_entry(hook)?);
    }
    let builtin = |event: &str, matcher: Option<&str>, command: &str| {
        serde_json::json!({
            "event": event,
            "matcher": matcher,
            "command": command,
            "timeout": BUILTIN_HOOK_TIMEOUT_MS,
        })
    };
    entries.push(builtin(
        "SessionStart",
        None,
        &hook_command("check-stale --engine opencode")?,
    ));
    entries.push(builtin(
        "SessionStart",
        None,
        &hook_command("config-context --engine opencode")?,
    ));
    entries.push(builtin(
        "PreToolUse",
        Some(CONFIG_GUARD_MATCHER),
        &hook_command("config-guard --engine opencode")?,
    ));
    // A guard that denies on purpose blocks the call when its run times out or cannot start.
    let fail_closed = |mut entry: serde_json::Value| {
        entry["timeout"] = USER_HOOK_TIMEOUT_MS.into();
        entry["failClosed"] = true.into();
        entry
    };
    // #4052: deny a write under /tmp.
    entries.push(fail_closed(builtin(
        "PreToolUse",
        Some(&crate::hook_run::tmp_guard::opencode_tools().join("|")),
        &hook_command("tmp-guard --engine opencode")?,
    )));
    if !pre_tools.is_empty() {
        // The commit gate and the index guard.
        entries.push(fail_closed(builtin(
            "PreToolUse",
            Some(&pre_tools.join("|")),
            &hook_command("hook-run pre_tool_use --engine opencode")?,
        )));
    }
    for hook in lifecycle {
        let mut entry = builtin(hook.event, None, &hook.command);
        if hook.fail_closed {
            entry["timeout"] = USER_HOOK_TIMEOUT_MS.into();
            entry["failClosed"] = true.into();
        }
        entries.push(entry);
    }
    let mut namespaces = serde_json::Map::new();
    for server in mcp_servers {
        let namespace = crate::adapter::tools::opencode_hooks::mcp_namespace(server);
        if let Some(other) = namespaces.insert(namespace.clone(), serde_json::Value::from(*server))
        {
            eprintln!(
                "warning: the MCP servers {other} and {server} share the opencode tool prefix \
                 `{namespace}_`, so a hook sees the tools of both as tools of {server}. Fix: \
                 rename one of the two servers"
            );
        }
    }
    Ok(serde_json::json!({
        "hooks": super::hook_entries::dedup_entries(entries),
        "tools": crate::adapter::tools::opencode_hooks::tools_json(),
        "mcpServers": namespaces,
    }))
}

/// The table entry for one user hook, or `None` for a hook with no command. Such a hook (an
/// `mcp_tool` handler) cannot run from the plugin, so it is skipped with a warning.
fn user_hook_entry(hook: &crate::config::Hook) -> anyhow::Result<Option<serde_json::Value>> {
    let Some(command) = hook.handler.command.as_deref() else {
        eprintln!(
            "warning: a {} hook has no command, so opencode skips it. Fix: give the hook a \
             `command`, or remove it from the opencode scope",
            hook.event
        );
        return Ok(None);
    };
    check_matcher_subject(hook)?;
    let command = match &hook.bundle_origin {
        // `None` means no word of the command is a bundle-relative path, so it runs as written.
        Some(bundle_dir) => super::super::resolve_bundle_relative_paths(command, bundle_dir)
            .unwrap_or_else(|| command.to_string()),
        None => command.to_string(),
    };
    Ok(Some(serde_json::json!({
        "event": hook.event,
        "matcher": hook.matcher,
        "command": command,
        // The config gives seconds and the plugin takes milliseconds (#3931).
        "timeout": hook
            .handler
            .timeout
            .map_or(USER_HOOK_TIMEOUT_MS, |seconds| u64::from(seconds) * 1000),
    })))
}

/// Rejects a matcher on an event whose plugin call passes no tool name. The plugin checks a
/// matcher against that name, so with none the matcher would be ignored without a word (#3003).
/// A match-all matcher (`*` or empty) selects every call, so it never needs the name.
pub(super) fn check_matcher_subject(hook: &crate::config::Hook) -> anyhow::Result<()> {
    let Some(matcher) = hook.matcher.as_deref() else {
        return Ok(());
    };
    if matcher.is_empty() || matcher == "*" || EVENTS_WITH_TOOL_NAME.contains(&hook.event.as_str())
    {
        return Ok(());
    }
    anyhow::bail!(
        "the {event} hook has the matcher `{matcher}`, but opencode gives a {event} call no tool \
         name to match. Fix: remove the matcher, or move the hook to an event that takes one",
        event = hook.event
    )
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, clippy::panic, reason = "test code")]
mod tests;
