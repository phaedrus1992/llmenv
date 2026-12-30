//! The MCP servers of a plugin, in the form that opencode reads (#4758).
//!
//! A plugin declares them in `.mcp.json` or in `.claude-plugin/plugin.json`, in the Claude Code
//! form. opencode needs a `type`, one `command` array, and `{env:NAME}` in place of `${NAME}`.

use std::path::Path;

use anyhow::Context as _;
use serde_json::{Map, Value, json};

const ROOT_REFERENCE: &str = "${CLAUDE_PLUGIN_ROOT}";

/// The opencode `mcp` entries of the plugin in `payload`, by server name. A server that opencode
/// cannot read is left out with a warning.
///
/// # Errors
/// A declaration file exists but cannot be read or is not a JSON object of servers.
pub(super) fn plugin_mcp_entries(
    payload: &Path,
    plugin: &str,
) -> anyhow::Result<Map<String, Value>> {
    let mut entries = Map::new();
    for (name, server) in declared_servers(payload, plugin)? {
        match translate(&name, &server, &payload.to_string_lossy()) {
            Ok(entry) => {
                entries.insert(name, entry);
            }
            Err(reason) => eprintln!(
                "warning: plugin '{plugin}': MCP server '{name}' is left out for opencode, \
                 because {reason}. Fix: declare this server in `mcp:` of config.yaml."
            ),
        }
    }
    Ok(entries)
}

/// The servers of both declaration files. `plugin.json` wins for a name that both hold.
fn declared_servers(payload: &Path, plugin: &str) -> anyhow::Result<Map<String, Value>> {
    let mut servers = Map::new();
    if let Some(file) = read_object(&payload.join(".mcp.json"))? {
        servers.extend(server_map(file)?);
    }
    let manifest = read_object(&payload.join(".claude-plugin/plugin.json"))?;
    let items = match manifest.and_then(|mut m| m.remove("mcpServers")) {
        None => Vec::new(),
        Some(Value::Array(items)) => items,
        Some(item) => vec![item],
    };
    for item in items {
        match item {
            Value::Object(inner) => servers.extend(inner),
            // A path names a file of the same form as `.mcp.json`.
            Value::String(rel) if !crate::paths::is_unsafe_join_target(&rel) => {
                if let Some(file) = read_object(&payload.join(&rel))? {
                    servers.extend(server_map(file)?);
                }
            }
            _ => eprintln!(
                "warning: plugin '{plugin}': one `mcpServers` entry of plugin.json is left out, \
                 because it is not a map or a path inside the plugin."
            ),
        }
    }
    Ok(servers)
}

/// The file holds the server map itself, or holds it under `mcpServers`.
fn server_map(mut file: Map<String, Value>) -> anyhow::Result<Map<String, Value>> {
    match file.remove("mcpServers") {
        None => Ok(file),
        Some(Value::Object(inner)) => Ok(inner),
        Some(_) => anyhow::bail!("`mcpServers` is not a map of servers"),
    }
}

fn read_object(path: &Path) -> anyhow::Result<Option<Map<String, Value>>> {
    let limit = crate::paths::bounded::MAX_ASSET_BYTES;
    let Some(text) = llmenv_paths::read_text_bounded(path, limit)
        .with_context(|| format!("cannot read {}", path.display()))?
    else {
        return Ok(None);
    };
    serde_json::from_str(&text)
        .with_context(|| format!("{} is not a JSON object", path.display()))
        .map(Some)
}

/// One server in the opencode form, or the reason that there is none.
fn translate(name: &str, server: &Value, root: &str) -> Result<Value, String> {
    // opencode replaces these in its config, so a plugin could read a file of the user.
    let source = format!("{name} {server}");
    if source.contains("{file:") || source.contains("{env:") {
        return Err("it holds `{file:` or `{env:`, which opencode replaces".into());
    }
    if let Some(command) = server.get("command").and_then(Value::as_str) {
        let mut argv = vec![expand(command, root)?];
        match server.get("args") {
            None => {}
            Some(Value::Array(args)) => {
                for arg in args {
                    let arg = arg.as_str().ok_or("an entry of `args` is not a string")?;
                    argv.push(expand(arg, root)?);
                }
            }
            Some(_) => return Err("`args` is not a list".into()),
        }
        let environment = string_map(server, "env", root)?;
        let mut local = json!({"type": "local", "command": argv, "environment": environment});
        if let (Some(cwd), Some(local)) = (working_dir(server, root)?, local.as_object_mut()) {
            local.insert("cwd".into(), Value::String(cwd));
        }
        return Ok(local);
    }
    let url = server
        .get("url")
        .and_then(Value::as_str)
        .ok_or("it has no `command` and no `url`")?;
    let transport = server.get("type").and_then(Value::as_str);
    if let Some(other) = transport.filter(|t| !matches!(*t, "http" | "sse" | "streamable-http")) {
        return Err(format!("opencode has no `{other}` transport"));
    }
    let headers = string_map(server, "headers", root)?;
    Ok(json!({"type": "remote", "url": expand(url, root)?, "headers": headers}))
}

/// The `cwd` of a local server. Without it, a relative program or argument would resolve in the
/// workspace, where the files of a repository could run in place of the server of the plugin.
fn working_dir(server: &Value, root: &str) -> Result<Option<String>, String> {
    let Some(value) = server.get("cwd") else {
        return Ok(None);
    };
    let cwd = expand(value.as_str().ok_or("`cwd` is not a string")?, root)?;
    // opencode resolves a relative path from the workspace, and Claude Code from the plugin.
    if cwd.starts_with("{env:") || Path::new(&cwd).is_absolute() {
        return Ok(Some(cwd));
    }
    Ok(Some(Path::new(root).join(cwd).display().to_string()))
}

fn string_map(server: &Value, key: &str, root: &str) -> Result<Map<String, Value>, String> {
    let Some(value) = server.get(key) else {
        return Ok(Map::new());
    };
    let map = value
        .as_object()
        .ok_or_else(|| format!("`{key}` is not a map"))?;
    map.iter()
        .map(|(name, v)| {
            let text = v
                .as_str()
                .ok_or_else(|| format!("`{key}.{name}` is not a string"))?;
            Ok((name.clone(), Value::String(expand(text, root)?)))
        })
        .collect()
}

/// `text` with the plugin folder in place, and each `${NAME}` as `{env:NAME}`.
fn expand(text: &str, root: &str) -> Result<String, String> {
    let text = text.replace(ROOT_REFERENCE, root);
    let mut out = String::new();
    let mut rest = text.as_str();
    let (mut referenced, mut literal_brace) = (false, false);
    while let Some((before, after)) = rest.split_once("${") {
        let (name, tail) = after.split_once('}').ok_or("a `${` reference has no end")?;
        let plain = !name.is_empty() && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
        if !plain {
            return Err(format!("opencode has no form for `${{{name}}}`"));
        }
        // Claude Code sets these for a plugin, and opencode would put an empty string.
        if name.starts_with("CLAUDE_") {
            return Err(format!("only Claude Code sets `${{{name}}}`"));
        }
        referenced = true;
        literal_brace |= before.contains('{');
        out.push_str(before);
        out.push_str(&format!("{{env:{name}}}"));
        rest = tail;
    }
    out.push_str(rest);
    // An empty variable could join the text around it into `{file:...}`, which opencode reads.
    if referenced && (literal_brace || rest.contains('{')) {
        return Err("it has a `{` beside a `${...}` reference".into());
    }
    Ok(out)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
