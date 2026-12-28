//! What each plugin adds to the opencode output.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::SUPPORTED_HOOK_EVENTS;
use super::plugin_parse::{parse_plugin_hooks, parse_plugin_mcp_entries};
use super::translate::{translate_agent_md, translate_command_md};
use crate::config::{Hook, SkillSource};
use crate::plugins::resolve::ResolvedPlugin;

/// A plugin, the folder of its payload, and the skills that the payload holds.
pub(super) type PluginPayload<'a> = (&'a ResolvedPlugin, PathBuf, Vec<SkillSource>);

/// What the plugins add to the output.
#[derive(Default)]
pub(super) struct FromPlugins {
    pub(super) mcp: BTreeMap<String, serde_json::Value>,
    pub(super) files: Vec<PathBuf>,
    pub(super) hooks: Vec<Hook>,
}

/// A folder of Markdown files in a plugin payload, and the form that opencode reads.
struct MarkdownDir {
    dir: &'static str,
    noun: &'static str,
    out_prefix: &'static str,
    translate: fn(&str) -> anyhow::Result<String>,
}

const MARKDOWN_DIRS: [MarkdownDir; 2] = [
    MarkdownDir {
        dir: "commands",
        noun: "command",
        out_prefix: "command/__plugin_",
        translate: translate_command_md,
    },
    // opencode 2.x reads agents from `agents/`; a file in `command/` is a slash command (#2844).
    MarkdownDir {
        dir: "agents",
        noun: "agent",
        out_prefix: "agents/",
        translate: translate_agent_md,
    },
];

/// The MCP servers, commands, agents, skills, and hooks of each plugin.
pub(super) fn translate_plugins(
    out: &Path,
    payloads: &[PluginPayload<'_>],
) -> anyhow::Result<FromPlugins> {
    let mut all = FromPlugins::default();
    // The bundle section writes into this folder too.
    std::fs::create_dir_all(out.join("command"))?;
    for (plugin, payload, skills) in payloads {
        let name = plugin.plugin.as_str();
        warn_context_mode(name);
        add_plugin_mcp(payload, name, &mut all.mcp);
        for kind in &MARKDOWN_DIRS {
            all.files.extend(translate_dir(out, name, payload, kind)?);
        }
        all.files
            .extend(crate::adapter::skills::write_first_class_skills(
                out, skills,
            )?);
        all.hooks.extend(plugin_hooks(payload, name));
    }
    Ok(all)
}

/// context-mode's native opencode plugin exports the 1.x shape, which opencode 2.0 refuses to
/// load (#2840), so only its MCP server and its hooks go through the llmenv bridge.
fn warn_context_mode(plugin: &str) {
    if plugin == crate::config::CONTEXT_MODE_PLUGIN {
        eprintln!(
            "warning: context-mode has no opencode 2.x plugin yet, so opencode gets its \
             MCP server and hooks only. Fix: none needed; this changes when context-mode \
             ships a 2.x build"
        );
    }
}

/// A missing file gives no server. A file that cannot be read or parsed gives a warning, and the
/// other plugins go on (#915).
fn add_plugin_mcp(payload: &Path, plugin: &str, mcp: &mut BTreeMap<String, serde_json::Value>) {
    match parse_plugin_mcp_entries(&payload.join("LLM_PROVIDER_MCP_JSON"), plugin) {
        Ok(entries) => mcp.extend(entries),
        Err(e) => eprintln!(
            "warning: {e} — skipping this plugin's MCP servers, other plugins \
             are unaffected."
        ),
    }
}

/// Translate each Markdown file of one plugin folder. Returns the paths that are written.
fn translate_dir(
    out: &Path,
    plugin: &str,
    payload: &Path,
    kind: &MarkdownDir,
) -> anyhow::Result<Vec<PathBuf>> {
    let mut written = Vec::new();
    let Some(entries) = crate::paths::read_dir_optional(&payload.join(kind.dir))? else {
        return Ok(written);
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "md") {
            continue;
        }
        let name = path.file_stem().and_then(|s| s.to_str()).ok_or_else(|| {
            anyhow::anyhow!(
                "plugin '{plugin}': {} file '{}' has no valid file stem",
                kind.noun,
                path.display(),
            )
        })?;
        let translated = (kind.translate)(&crate::paths::bounded::asset_text(&path)?)?;
        let out_name = PathBuf::from(format!("{}{name}.md", kind.out_prefix));
        write_translated(out, &out_name, &translated)?;
        written.push(out_name);
    }
    Ok(written)
}

/// The hooks of the first hooks manifest of a plugin that exists. A manifest that does not parse
/// gives a warning and no hooks (#915).
fn plugin_hooks(payload: &Path, plugin: &str) -> Vec<Hook> {
    for manifest_name in ["hooks.json", "claude-codex-hooks.json"] {
        let path = payload.join("hooks").join(manifest_name);
        match parse_plugin_hooks(&path, payload, plugin) {
            Ok(Some(mut hooks)) => {
                hooks.retain(|hook| is_supported(hook, plugin));
                return hooks;
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!(
                    "warning: failed to parse '{}' for plugin '{plugin}': {e} — \
                     skipping this plugin's hooks, other plugins are unaffected.",
                    path.display(),
                );
                break;
            }
        }
    }
    Vec::new()
}

fn is_supported(hook: &Hook, plugin: &str) -> bool {
    if !SUPPORTED_HOOK_EVENTS.contains(&hook.event.as_str()) {
        eprintln!(
            "warning: opencode adapter does not support hook event \
             '{}' from plugin '{plugin}' — skipping. Supported events: {}.",
            hook.event,
            SUPPORTED_HOOK_EVENTS.join(", ")
        );
        return false;
    }
    // `parse_plugin_hooks` gives command hooks only. The check stays in case that changes.
    if matches!(hook.handler.kind, crate::config::HookHandlerKind::McpTool) {
        eprintln!(
            "warning: opencode adapter does not support mcp_tool hook \
             from plugin '{plugin}' — skipping."
        );
        return false;
    }
    true
}

/// Write a translated file at `rel` under `out`.
pub(super) fn write_translated(out: &Path, rel: &Path, translated: &str) -> anyhow::Result<()> {
    let dest = out.join(rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::paths::write_owner_only(&dest, translated.as_bytes())
        .map_err(|e| anyhow::anyhow!("cannot write {}: {e}", dest.display()))
}
