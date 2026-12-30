//! Parses a plugin hooks manifest into llmenv types.

use std::path::Path;

use super::PluginHooksManifest;

#[cfg(test)]
mod tests;

/// Parse a plugin hooks manifest (hooks.json or claude-codex-hooks.json) into
/// [`crate::config::Hook`] structs.
///
/// Resolves `${CLAUDE_PLUGIN_ROOT}` to `payload_path` and only emits
/// `command`-type hooks — other types are skipped with an actionable warning.
pub(super) fn parse_plugin_hooks(
    hooks_path: &Path,
    payload_path: &Path,
    plugin_name: &str,
) -> anyhow::Result<Option<Vec<crate::config::Hook>>> {
    // #915: `Ok(None)` means a manifest of this name is absent — the caller
    // tries the next candidate name. A real read error (e.g. permission
    // denied) propagates rather than being masked by a caller `exists()` guard.
    let source =
        match llmenv_paths::read_text_bounded(hooks_path, crate::paths::bounded::MAX_ASSET_BYTES) {
            Ok(Some(s)) => s,
            Ok(None) => return Ok(None),
            Err(e) => {
                return Err(
                    anyhow::Error::new(e).context(format!("reading {}", hooks_path.display()))
                );
            }
        };
    let manifest: PluginHooksManifest = serde_json::from_str(&source)?;

    let mut hooks = Vec::new();
    for (event, groups) in &manifest.hooks {
        for group in groups {
            for entry in &group.hooks {
                let kind = entry.kind.as_deref().unwrap_or("command");
                if kind != "command" {
                    eprintln!(
                        "warning: plugin '{plugin_name}' hooks manifest '{}': hook type '{kind}' \
                         is not supported by the opencode adapter — skipping. Only 'command' \
                         hooks are supported.",
                        hooks_path.display()
                    );
                    continue;
                }
                let Some(raw_command) = &entry.command else {
                    eprintln!(
                        "warning: plugin '{plugin_name}' hooks manifest '{}': a 'command' hook \
                         entry for event '{event}' is missing its 'command' field — skipping.",
                        hooks_path.display()
                    );
                    continue;
                };
                let resolved =
                    raw_command.replace("${CLAUDE_PLUGIN_ROOT}", &payload_path.to_string_lossy());
                hooks.push(crate::config::Hook {
                    event: event.clone(),
                    matcher: group.matcher.clone(),
                    handler: crate::config::HookHandler {
                        kind: crate::config::HookHandlerKind::Command,
                        command: Some(resolved),
                        tool: None,
                        on_failure: None,
                        timeout: plugin_hook_timeout(entry.timeout.as_ref(), plugin_name, event),
                    },
                    bundle_origin: None,
                });
            }
        }
    }

    Ok(Some(hooks))
}

/// The timeout of a plugin hook entry, in seconds. A value that is not a whole number of seconds
/// is dropped with a warning, so the hook runs with the default timeout (#4228).
fn plugin_hook_timeout(
    raw: Option<&serde_json::Value>,
    plugin_name: &str,
    event: &str,
) -> Option<u32> {
    let raw = raw?;
    let seconds = raw.as_u64().and_then(|n| u32::try_from(n).ok());
    if seconds.is_none() {
        eprintln!(
            "warning: plugin '{plugin_name}' hook for event '{event}' has a 'timeout' that is not \
             a whole number of seconds, so it runs with the default timeout."
        );
    }
    seconds
}
