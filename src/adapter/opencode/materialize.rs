//! The files that the opencode adapter writes, one step for each output (#4672).

use std::collections::BTreeMap;

use anyhow::Context as _;
use std::path::{Path, PathBuf};

use super::models::{render_opencode_default_models, render_opencode_providers};
use super::plugins::{FromPlugins, PluginPayload, translate_plugins, write_translated};
use super::translate::{translate_agent_md, translate_command_md};
use super::{
    LspServerEntry, McpEntry, OPENCODE_JSON_FILE, OPENCODE_SCHEMA_FILE, OPENCODE_SERVICE_FILE,
    OpencodeAdapter, OpencodeConfig, SUPPORTED_HOOK_EVENTS, hook_bridge, permissions, tiers,
};
use crate::adapter::AgentAdapter as _;
use crate::config::Hook;
use crate::mcp::resolve::{ResolvedKind, ResolvedMcp};
use crate::merge::MergedManifest;

/// Write each file of `manifest` under `out`, and return the paths that llmenv owns.
///
/// # Errors
/// A source file cannot be read or is not valid, or an output file cannot be written.
pub(super) fn write_all(manifest: &MergedManifest, out: &Path) -> anyhow::Result<Vec<PathBuf>> {
    crate::adapter::skills::create_dir_owner_only(out)?;
    let mut owned = Vec::new();
    write_agents_md(manifest, out, &mut owned)?;
    let instructions = write_rules(manifest, out, &mut owned)?;
    // Each payload is read one time, so the collision check and the write see the same skills.
    let payloads = plugin_payloads(manifest)?;
    write_skills(manifest, out, &payloads, &mut owned)?;
    let plugins = translate_plugins(out, &payloads)?;
    owned.extend(plugins.files.iter().cloned());
    crate::adapter::skills::validate_written_skills(out, &owned)?;
    write_config(manifest, out, instructions, &plugins.mcp, &mut owned)?;
    write_hooks(manifest, out, plugins, &mut owned)?;
    write_bundle_files(manifest, out, &mut owned)?;
    Ok(owned)
}

/// `AGENTS.md`. With no text there is no file, so an older copy is removed as a ghost (#1269).
fn write_agents_md(
    manifest: &MergedManifest,
    out: &Path,
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    crate::adapter::skills::reject_hardcoded_config_path(&manifest.agents_md, "AGENTS.md")?;
    if !manifest.agents_md.trim().is_empty() {
        crate::paths::write_owner_only(&out.join("AGENTS.md"), manifest.agents_md.as_bytes())?;
        owned.push(PathBuf::from("AGENTS.md"));
    }
    Ok(())
}

/// The rule files, written verbatim. Returns their paths for `instructions[]`.
fn write_rules(
    manifest: &MergedManifest,
    out: &Path,
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<Vec<String>> {
    // opencode 2.x looks for a relative entry upward from the session folder, not in the config
    // folder, so each entry is an absolute path (#2842).
    let out_abs = std::path::absolute(out)?;
    let mut instructions = Vec::new();
    for r in &manifest.rules {
        if crate::paths::is_unsafe_join_target(r.rel.to_string_lossy().as_ref()) {
            anyhow::bail!("path traversal in rules file: {}", r.rel.display());
        }
        crate::adapter::skills::reject_hardcoded_config_path(&r.raw, &r.rel.to_string_lossy())?;
        // `write_file_through_dirs`, not `create_dir_all` + `write_owner_only`: `out` persists
        // across renders (the agent's live config dir), and a prior render's directory could have
        // been replaced by a symlink between calls. `create_dir_all` would follow it (#1341-class
        // TOCTOU, #1427).
        crate::paths::dirfd::write_file_through_dirs(
            out,
            &r.rel,
            r.raw.as_bytes(),
            rustix::fs::Mode::from(0o600),
        )
        .with_context(|| format!("writing rules file {}", r.rel.display()))?;
        instructions.push(out_abs.join(&r.rel).to_string_lossy().into_owned());
        owned.push(r.rel.clone());
    }
    Ok(instructions)
}

fn plugin_payloads(manifest: &MergedManifest) -> anyhow::Result<Vec<PluginPayload<'_>>> {
    manifest
        .plugins
        .iter()
        .map(|plugin| {
            let payload = crate::adapter::resolve_plugin_payload(plugin, &manifest.marketplaces)?;
            let skills = crate::adapter::skills::discover_plugin_skills(&payload)?;
            anyhow::Ok((plugin, payload, skills))
        })
        .collect()
}

/// The declared skills, the built-in `llmenv` skill, and one skill for each output style.
fn write_skills(
    manifest: &MergedManifest,
    out: &Path,
    payloads: &[PluginPayload<'_>],
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    owned.extend(crate::adapter::skills::write_first_class_skills(
        out,
        &manifest.capabilities.skills,
    )?);
    owned.extend(crate::adapter::llmenv_skill::materialize_llmenv_skill(
        out, manifest,
    )?);
    // opencode has no output styles, so each one is a generated skill (#1130, #1333, #1335). A
    // plugin skill with the same name is an error.
    let projected: Vec<crate::adapter::output_styles::ProjectedPluginSkill> = payloads
        .iter()
        .flat_map(|(plugin, _, skills)| {
            skills.iter().map(
                move |s| crate::adapter::output_styles::ProjectedPluginSkill {
                    skill_name: s.name.clone(),
                    plugin_name: plugin.plugin.clone(),
                },
            )
        })
        .collect();
    crate::adapter::output_styles::reject_plugin_skill_collisions(
        &manifest.capabilities.output_styles,
        &projected,
    )?;
    for style in &manifest.capabilities.output_styles {
        owned.extend(crate::adapter::output_styles::write_output_style_as_skill(
            out, style,
        )?);
    }
    Ok(())
}

/// `opencode.json`, the service settings, and the JSON Schema file.
fn write_config(
    manifest: &MergedManifest,
    out: &Path,
    instructions: Vec<String>,
    plugin_mcp: &BTreeMap<String, serde_json::Value>,
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    let document = config_document(manifest, instructions, plugin_mcp)?;
    write_owned(out, OPENCODE_JSON_FILE, &document, owned)?;
    // opencode 2.x clients attach to one shared background server, which can run with the config
    // folder of another scope. `disabled` makes each client start a private server (#2845).
    write_owned(out, OPENCODE_SERVICE_FILE, br#"{"disabled":true}"#, owned)?;
    if let Some(schema) = OpencodeAdapter.config_schema() {
        let bytes = serde_json::to_vec_pretty(&schema)?;
        write_owned(out, OPENCODE_SCHEMA_FILE, &bytes, owned)?;
    }
    Ok(())
}

fn write_owned(
    out: &Path,
    name: &str,
    bytes: &[u8],
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    crate::paths::write_owner_only(&out.join(name), bytes)?;
    owned.push(PathBuf::from(name));
    Ok(())
}

/// The bytes of `opencode.json`: the modeled keys, then the native overlay.
fn config_document(
    manifest: &MergedManifest,
    instructions: Vec<String>,
    plugin_mcp: &BTreeMap<String, serde_json::Value>,
) -> anyhow::Result<Vec<u8>> {
    const MODELED_KEYS: &[&str] = &[
        "instructions",
        "mcp",
        "lsp",
        "permission",
        "permissions",
        "provider",
        "model",
        "small_model",
    ];
    let (model, small_model) = render_opencode_default_models(&manifest.capabilities);
    let mcp = mcp_config(manifest, plugin_mcp)?;
    let lsp = lsp_config(manifest)?;
    let permissions = permission_rules(manifest)?;
    let provider = provider_config(manifest)?;
    let native = manifest.native.get("opencode");
    if let Some(native) = native {
        crate::adapter::reject_modeled_native_keys(native, MODELED_KEYS, "opencode")?;
    }
    let config = OpencodeConfig {
        plugin: None,
        mcp,
        lsp,
        schema: format!("./{OPENCODE_SCHEMA_FILE}"),
        instructions: (!instructions.is_empty()).then_some(instructions),
        permissions,
        provider,
        model,
        small_model,
    };
    let mut document = serde_json::to_value(&config)?;
    crate::adapter::overlay_native_json(&mut document, native, "native.opencode")?;
    // A native null on a rendered key deletes the key (#1270). This runs after the last overlay.
    crate::adapter::strip_json_nulls(&mut document);
    Ok(serde_json::to_vec_pretty(&document)?)
}

fn mcp_entry(mcp: &ResolvedMcp) -> McpEntry {
    match &mcp.kind {
        ResolvedKind::Stdio { command, args, env } => McpEntry::Local {
            command: std::iter::once(command.clone())
                .chain(args.iter().cloned())
                .collect(),
            environment: env.clone(),
            headers: mcp.headers.clone(),
            timeout: mcp.timeout,
        },
        ResolvedKind::Remote { url, transport: _ } => McpEntry::Remote {
            url: url.clone(),
            headers: mcp.headers.clone(),
            timeout: mcp.timeout,
        },
    }
}

/// The `mcp` key: the manifest servers, the plugin servers with a free name, then
/// `native_mcp.opencode`.
fn mcp_config(
    manifest: &MergedManifest,
    plugin_mcp: &BTreeMap<String, serde_json::Value>,
) -> anyhow::Result<Option<serde_json::Value>> {
    let native = manifest.capabilities.native_mcp.get("opencode");
    if manifest.mcps.is_empty() && plugin_mcp.is_empty() && native.is_none() {
        return Ok(None);
    }
    let mut servers = serde_json::Map::new();
    for mcp in &manifest.mcps {
        let value = serde_json::to_value(mcp_entry(mcp)).map_err(|err| {
            anyhow::anyhow!(
                "MCP server '{}': failed to serialize entry: {err}",
                mcp.name
            )
        })?;
        servers.insert(mcp.name.clone(), value);
    }
    for (k, v) in plugin_mcp {
        if servers.contains_key(k) {
            eprintln!(
                "warning: a plugin has an MCP server '{k}' that llmenv already renders, so the \
                 plugin server is left out"
            );
        } else {
            servers.insert(k.clone(), v.clone());
        }
    }
    let mut value = serde_json::Value::Object(servers);
    crate::adapter::overlay_native_json(&mut value, native, "native_mcp.opencode")?;
    let empty = value.as_object().is_none_or(serde_json::Map::is_empty);
    Ok((!empty).then_some(value))
}

fn lsp_config(
    manifest: &MergedManifest,
) -> anyhow::Result<Option<BTreeMap<String, LspServerEntry>>> {
    let mut entries = BTreeMap::new();
    for srv in manifest.capabilities.lsp.iter().filter(|s| !s.disabled) {
        let init_options = srv
            .init_options
            .as_ref()
            .map(serde_json::to_value)
            .transpose()
            .map_err(|err| {
                anyhow::anyhow!(
                    "LSP server '{}': failed to convert init_options to JSON: {err}",
                    srv.name
                )
            })?;
        let entry = LspServerEntry {
            command: std::iter::once(srv.command.clone())
                .chain(srv.args.iter().cloned())
                .collect(),
            extensions: (!srv.filetypes.is_empty()).then(|| srv.filetypes.clone()),
            env: (!srv.env.is_empty()).then(|| srv.env.clone()),
            init_options,
        };
        entries.insert(srv.name.clone(), entry);
    }
    Ok((!entries.is_empty()).then_some(entries))
}

/// An ordered rule list. opencode applies the last rule that matches, so the tier rules come
/// first and a user rule wins.
fn permission_rules(manifest: &MergedManifest) -> anyhow::Result<Option<Vec<permissions::Rule>>> {
    let mut rules = tiers::tier_rules(manifest);
    if let Some(user) = permissions::render(
        &manifest.capabilities.permissions,
        manifest.capabilities.native_permissions.get("opencode"),
    )? {
        rules.extend(user);
    }
    Ok((!rules.is_empty()).then_some(rules))
}

fn provider_config(manifest: &MergedManifest) -> anyhow::Result<Option<serde_json::Value>> {
    let rendered = render_opencode_providers(&manifest.capabilities.model_providers);
    let mut value = serde_json::to_value(&rendered)?;
    crate::adapter::overlay_native_json(
        &mut value,
        manifest.capabilities.native_model_providers.get("opencode"),
        "native_model_providers.opencode",
    )?;
    let has_keys = value.as_object().is_some_and(|o| !o.is_empty());
    Ok(has_keys.then_some(value))
}

/// The hook bridge plugin, for the manifest hooks and the plugin hooks.
fn write_hooks(
    manifest: &MergedManifest,
    out: &Path,
    plugins: FromPlugins,
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    let mut all: Vec<Hook> = manifest
        .capabilities
        .hooks
        .iter()
        .filter(|hook| {
            crate::adapter::hook_support::engine_can_run_hook(
                "opencode",
                SUPPORTED_HOOK_EVENTS,
                hook,
            )
        })
        .cloned()
        .collect();
    all.extend(plugins.hooks);
    let mcp_servers: Vec<&str> = manifest
        .mcps
        .iter()
        .map(|m| m.name.as_str())
        .chain(plugins.mcp.keys().map(String::as_str))
        .collect();
    let (pre_tools, lifecycle) = super::registrations(manifest)?;
    owned.extend(hook_bridge::write(
        out,
        &all,
        &pre_tools,
        &mcp_servers,
        &lifecycle,
        &manifest.capabilities.env,
    )?);
    Ok(())
}

/// Translate the commands and agents of the bundles. The bundle copy at `rel` is already in a
/// folder that opencode reads, so the translation replaces it (#2844).
fn write_bundle_files(
    manifest: &MergedManifest,
    out: &Path,
    owned: &mut Vec<PathBuf>,
) -> anyhow::Result<()> {
    for (rel, abs) in &manifest.files {
        if crate::paths::is_unsafe_join_target(rel.to_string_lossy().as_ref()) {
            anyhow::bail!("path traversal in bundle file: {}", rel.display());
        }
        let rel_str = rel.to_string_lossy();
        let is_command = rel_str.starts_with("commands/");
        let is_agent = rel_str.starts_with("agents/");
        if !rel_str.ends_with(".md") || !(is_command || is_agent) {
            continue;
        }
        let source = crate::paths::bounded::asset_text(abs).map_err(|e| {
            anyhow::anyhow!("failed to read bundle file '{}': {e:#}", rel.display())
        })?;
        let translated = if is_command {
            translate_command_md(&source)?
        } else {
            let translated = translate_agent_md(&source)?;
            if owned.contains(rel) {
                eprintln!(
                    "warning: bundle agent '{}' replaces the plugin agent of the same name \
                     for opencode. Fix: rename one of the two agents",
                    rel.display()
                );
            }
            translated
        };
        write_translated(out, rel, &translated)?;
        owned.push(rel.clone());
    }
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
