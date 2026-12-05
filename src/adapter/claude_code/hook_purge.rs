//! Removal of hooks that llmenv or a disabled plugin wrote into `settings.json`.

use std::path::{Path, PathBuf};

use super::normalized_hook;

/// Drop the on-disk hooks that this render replaces, and keep a foreign hook that llmenv never
/// rendered: the ones llmenv no longer renders (#991), the ones of a disabled plugin (#1793), and
/// the ones whose shape changed (#4210).
pub(super) fn purge_replaced_hooks(
    existing: &mut serde_json::Value,
    fresh: &serde_json::Value,
    fresh_obj: &serde_json::Map<String, serde_json::Value>,
    prev_owned: Option<&serde_json::Value>,
    prev_plugin_paths: Option<&serde_json::Value>,
) {
    purge_stale_owned_hooks(existing, prev_owned, fresh);
    purge_hooks_from_disabled_plugins(existing, prev_plugin_paths, fresh_obj.get("enabledPlugins"));
    supersede_replaced_hooks(existing, fresh);
}

/// The matcher and the commands of a hook entry. They identify the entry across a render that
/// changes its other keys, such as the `onFailure` that #4062 added to the tmp guard.
#[derive(PartialEq, Eq)]
struct HookIdentity {
    matcher: String,
    commands: Vec<String>,
}

/// Drop from the on-disk `existing` hooks doc any entry that a fresh entry replaces: the same
/// matcher and the same commands, in another shape. Without this, a render that adds a key to an
/// owned hook leaves both shapes in the file, and the hook runs twice (#4210). It needs no sidecar,
/// because a hook that runs the same command on the same matcher is the same hook.
fn supersede_replaced_hooks(existing: &mut serde_json::Value, fresh: &serde_json::Value) {
    let (Some(existing_obj), Some(fresh_obj)) = (existing.as_object_mut(), fresh.as_object())
    else {
        return;
    };
    for (event, fresh_entries) in fresh_obj {
        let Some(fresh_arr) = fresh_entries.as_array() else {
            continue;
        };
        if let Some(arr) = existing_obj.get_mut(event).and_then(|v| v.as_array_mut()) {
            arr.retain(|old| !is_replaced_by_a_fresh_entry(old, fresh_arr, event));
        }
    }
}

/// True when a fresh entry has the identity of `old` in another shape, so `old` is replaced and
/// must not stay beside it. An entry that already has the fresh shape stays where it is, so a
/// second render does not move it and the merge stays idempotent.
fn is_replaced_by_a_fresh_entry(
    old: &serde_json::Value,
    fresh: &[serde_json::Value],
    event: &str,
) -> bool {
    let Some(old_id) = hook_identity(old) else {
        return false;
    };
    let old_norm = normalized_hook(old);
    let replaced = fresh.iter().any(|new| {
        hook_identity(new).as_ref() == Some(&old_id) && normalized_hook(new) != old_norm
    });
    if replaced {
        // A hook that stops running is hard to trace, so the removal is in the log.
        tracing::debug!(
            event,
            matcher = %old_id.matcher,
            commands = ?old_id.commands,
            "replaced an on-disk hook entry with the fresh shape"
        );
    }
    replaced
}

/// The matcher and the commands of `entry`. `None` when llmenv cannot identify the entry, so an
/// entry it cannot read is never removed.
fn hook_identity(entry: &serde_json::Value) -> Option<HookIdentity> {
    let matcher = match entry.get("matcher") {
        // An event that passes no tool name has no matcher, and that is its identity too.
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(matcher)) => matcher.clone(),
        Some(_) => return None,
    };
    let commands = hook_commands(entry);
    (!commands.is_empty()).then_some(HookIdentity { matcher, commands })
}

/// The commands of `entry`, whether it holds one `command` or a `hooks` list. They are sorted, so
/// a reordered `hooks` list still matches.
fn hook_commands(entry: &serde_json::Value) -> Vec<String> {
    let mut commands: Vec<String> = match entry.get("command") {
        Some(serde_json::Value::String(command)) => vec![command.clone()],
        _ => entry
            .get("hooks")
            .and_then(serde_json::Value::as_array)
            .map(|hooks| {
                hooks
                    .iter()
                    .filter_map(|hook| hook.get("command").and_then(serde_json::Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
    };
    commands.sort_unstable();
    commands
}

/// Drop from the on-disk `existing` hooks doc any entry that llmenv rendered in
/// the previous round (`prev_owned`) but is not rendering this round (`fresh`).
///
/// This is the owned-vs-foreign distinction (#991): an entry present in
/// `prev_owned` was llmenv's, so if it's gone from `fresh` the user removed it
/// from config and it must be purged rather than preserved by the union. A hook
/// never in `prev_owned` is foreign (a plugin self-registered it) and is left
/// for the union to keep. No-op when there's no sidecar (`prev_owned` is None).
fn purge_stale_owned_hooks(
    existing: &mut serde_json::Value,
    prev_owned: Option<&serde_json::Value>,
    fresh: &serde_json::Value,
) {
    let (Some(prev), Some(existing_obj)) = (
        prev_owned.and_then(|v| v.as_object()),
        existing.as_object_mut(),
    ) else {
        return;
    };
    for (event, prev_entries) in prev {
        let Some(prev_arr) = prev_entries.as_array() else {
            continue;
        };
        let fresh_norm: Vec<serde_json::Value> = fresh
            .get(event)
            .and_then(|v| v.as_array())
            .map(|a| a.iter().map(normalized_hook).collect())
            .unwrap_or_default();
        let stale: Vec<serde_json::Value> = prev_arr
            .iter()
            .map(normalized_hook)
            .filter(|e| !fresh_norm.contains(e))
            .collect();
        if stale.is_empty() {
            continue;
        }
        if let Some(arr) = existing_obj.get_mut(event).and_then(|v| v.as_array_mut()) {
            arr.retain(|e| !stale.contains(&normalized_hook(e)));
        }
    }
}
/// Remove a hook a plugin previously self-registered into `settings.json` once
/// that plugin is no longer enabled (#1793).
///
/// `prev_plugin_paths` is the `{"<plugin>@<marketplace>": "<install_path>"}`
/// sidecar recorded the last time each external plugin was rendered as enabled
/// (see `PLUGIN_INSTALL_PATHS_SIDECAR_FILE` in the parent module) — a plugin that has since been
/// disabled or removed is absent from this round's resolved plugin list, so its
/// install path can only come from what llmenv remembered on the prior render.
///
/// A hook is purged only when a whitespace-separated, path-like token of its
/// `command` resolves (after canonicalization) under a *remembered* install
/// path whose plugin id is missing from the current enabled set. A hook that
/// can't be traced to any remembered plugin directory — a first-party
/// plugin's hook (no separate install path to remember), a user's own hook,
/// or an llmenv-rendered hook — is always left alone. This is a benign-plugin
/// assumption, not a hardening boundary: a hook command that resolves through
/// a symlink placed inside the plugin's own install directory but pointing
/// outside it is untraceable and survives purge, same as any other
/// untraceable hook. A missing or non-object `enabledPlugins` is treated as
/// an empty enabled set, so removing every plugin still purges every one of
/// their previously-tracked hooks rather
/// than skipping the purge.
pub(super) fn purge_hooks_from_disabled_plugins(
    existing: &mut serde_json::Value,
    prev_plugin_paths: Option<&serde_json::Value>,
    enabled_plugins: Option<&serde_json::Value>,
) {
    let Some(prev_paths) = prev_plugin_paths.and_then(|v| v.as_object()) else {
        return;
    };
    let enabled_set: std::collections::HashSet<&str> = enabled_plugins
        .and_then(|v| v.as_object())
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();

    let disabled_roots = disabled_plugin_roots(prev_paths, &enabled_set);
    if disabled_roots.is_empty() {
        return;
    }

    let Some(existing_obj) = existing.as_object_mut() else {
        return;
    };
    for entries in existing_obj.values_mut() {
        let Some(arr) = entries.as_array_mut() else {
            continue;
        };
        arr.retain_mut(|entry| {
            let Some(hooks) = entry.get_mut("hooks").and_then(|h| h.as_array_mut()) else {
                return true;
            };
            hooks.retain(|hook| {
                let traced_to_disabled_plugin = hook
                    .get("command")
                    .and_then(|v| v.as_str())
                    .is_some_and(|cmd| {
                        disabled_roots
                            .iter()
                            .any(|root| command_points_under(cmd, root))
                    });
                !traced_to_disabled_plugin
            });
            !hooks.is_empty()
        });
    }
}

/// The remembered folders of the plugins that are no longer enabled. A folder that no longer
/// canonicalizes (the plugin's cache was pruned) is dropped, so it does not block the purge for
/// the other plugins.
fn disabled_plugin_roots(
    prev_paths: &serde_json::Map<String, serde_json::Value>,
    enabled_set: &std::collections::HashSet<&str>,
) -> Vec<PathBuf> {
    prev_paths
        .iter()
        .filter(|(id, _)| !enabled_set.contains(id.as_str()))
        .filter_map(|(id, path)| resolved_plugin_root(id, path))
        .collect()
}

/// The canonical folder of one remembered plugin path, or `None` when it no longer resolves.
fn resolved_plugin_root(id: &str, path: &serde_json::Value) -> Option<PathBuf> {
    let path = path.as_str()?;
    match Path::new(path).canonicalize() {
        Ok(root) => Some(root),
        Err(e) => {
            tracing::debug!(
                plugin = %id,
                path,
                error = %e,
                "remembered plugin install path no longer resolves; \
                 its hooks won't be traced this round"
            );
            None
        }
    }
}

/// True if a whitespace-separated, path-like token of `command` canonicalizes
/// to a path under `root`.
///
/// A self-registered hook's `command` is realistically a full shell
/// invocation (`"node <script>"`, `"bash <script> <args>"`), not a bare path —
/// canonicalizing the whole string as one path only ever matches a hook with
/// no interpreter prefix and no arguments, missing the common case entirely.
/// Mirrors the path-like-token heuristic `resolve_bundle_relative_paths`
/// already uses for the same class of hook-command string.
fn command_points_under(command: &str, root: &Path) -> bool {
    command.split_whitespace().any(|token| {
        token.contains('/')
            && Path::new(token)
                .canonicalize()
                .is_ok_and(|p| p.starts_with(root))
    })
}
