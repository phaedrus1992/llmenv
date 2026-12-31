//! `llmenv config-guard`: warn when a tool call edits a path inside the llmenv cache (#289).

use std::path::PathBuf;

use crate::paths;

/// The variable that holds the engine's config folder, and the adapter folder name in the cache
/// path. opencode does not set `CLAUDE_CONFIG_DIR`, so its guard reads `OPENCODE_CONFIG_DIR`
/// (#2841).
fn engine_config_var(engine: &str) -> (&'static str, &'static str) {
    match engine {
        "opencode" => ("OPENCODE_CONFIG_DIR", "opencode"),
        "crush" => ("CRUSH_GLOBAL_CONFIG", "crush"),
        "codex" => ("CODEX_HOME", "codex"),
        _ => ("CLAUDE_CONFIG_DIR", "claude-code"),
    }
}

/// The cache root of a config folder `dir`: the parent of the adapter folder `adapter_dir`, which
/// the materialized path holds. `None` when the folder has no such ancestor.
fn cache_root_in(dir: &std::path::Path, adapter_dir: &str) -> Option<PathBuf> {
    dir.ancestors()
        .skip(1)
        .find(|p| p.file_name().is_some_and(|n| n == adapter_dir))
        .and_then(|p| p.parent().map(PathBuf::from))
}

/// Read the engine's config folder variable `name` for the config guard. Unset means the default
/// cache root is used. A value that is not Unicode is an error, because the guard would
/// otherwise read a different cache from the one the engine started from (#2559).
fn config_dir_from_var(
    name: &str,
    value: Result<String, std::env::VarError>,
) -> Result<Option<String>, String> {
    match value {
        Ok(dir) => Ok(Some(dir)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!(
            "{name} is not valid UTF-8, so the guard did not run. Export the directory \
             again as a plain path."
        )),
    }
}

/// `llmenv config-guard`: warn on PreToolUse Write/Edit to managed cache paths (#289).
///
/// Reads the Claude Code hook payload from stdin. If the target path is inside the
/// llmenv cache directory, prints a redirection hint. Always exits 0 (fail-soft).
/// The default cache root, `~/.cache/llmenv`. On failure it prints that the guard is skipped and
/// returns `None`. Stdout reaches the agent from a hook. Stderr from an exit-0 hook does not.
fn config_guard_default_cache(engine: &str) -> Option<PathBuf> {
    match paths::expand_tilde("~/.cache/llmenv") {
        Ok(dir) => Some(PathBuf::from(dir)),
        Err(e) => {
            say(
                engine,
                &format!("\u{26a0} llmenv config-guard skipped: {e:#}"),
            );
            None
        }
    }
}

/// Print `message` in the form that `engine` shows the model. Crush reads only its JSON envelope,
/// and it appends `additionalContext` to the tool result (#4211).
fn say(engine: &str, message: &str) {
    println!("{}", model_message(engine, message));
}

/// The text that carries `message` to the model on `engine`.
fn model_message(engine: &str, message: &str) -> String {
    if engine == "crush" {
        serde_json::json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": message,
            }
        })
        .to_string()
    } else {
        message.to_string()
    }
}

/// `path` made absolute against the working folder of the session, as Crush joins the two before
/// it writes. A path that is already absolute, or starts with `~`, is returned as it is.
fn crush_absolute(path: &str, cwd: Option<&str>) -> String {
    if path.starts_with('/') || path.starts_with('~') {
        return path.to_string();
    }
    let base = cwd
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok());
    match base {
        Some(base) => crate::util::normalize_path(&base.join(path))
            .display()
            .to_string(),
        None => path.to_string(),
    }
}

/// The working folder that a Crush payload carries.
fn payload_cwd(stdin_buf: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(stdin_buf)
        .ok()?
        .get("cwd")?
        .as_str()
        .map(str::to_owned)
}

pub(super) fn run(engine: &str) {
    use std::io::Read;

    let mut stdin_buf = String::new();
    // Fix C: surface stdin read failures via stderr instead of silently discarding
    // them — the guard becomes a no-op on failure, but the operator can see why.
    if let Err(e) = std::io::stdin().read_to_string(&mut stdin_buf) {
        eprintln!("llmenv config-guard: failed to read stdin: {e}");
        return;
    }

    // Locate the adapter dir (`claude-code`, `opencode`, `crush`) in the engine's config dir path
    // and take its parent as cache_root. This works for all hashing modes:
    //   Normal  → <root>/claude-code/<version>/<shape>  (3 levels below root)
    //   Loose   → <root>/claude-code/<shape>            (2 levels below root)
    //   Strict  → <root>/claude-code/<VERSION>-<hash>   (2 levels below root)
    // Walking up to find the adapter dir and taking its parent is invariant to depth.
    let (var, adapter_dir) = engine_config_var(engine);
    let cache_root = match config_dir_from_var(var, std::env::var(var)) {
        Ok(None) => {
            // Expected when not running inside a hook.
            let Some(default_cache) = config_guard_default_cache(engine) else {
                return;
            };
            default_cache
        }
        Err(msg) => {
            say(engine, &format!("\u{26a0} llmenv config-guard: {msg}"));
            return;
        }
        Ok(Some(dir)) => match cache_root_in(std::path::Path::new(&dir), adapter_dir) {
            Some(root) => root,
            None => {
                say(
                    engine,
                    &format!(
                        "\u{26a0} llmenv config-guard: could not locate the cache root from \
                         {var}={dir}, so it checks the default cache root instead."
                    ),
                );
                let Some(default_cache) = config_guard_default_cache(engine) else {
                    return;
                };
                default_cache
            }
        },
    };
    let cwd = (engine == "crush")
        .then(|| payload_cwd(&stdin_buf))
        .flatten();

    // One message for the call, because Crush reads the whole stdout as one JSON envelope, and a
    // patch can name several files.
    let warnings: Vec<String> = extract_hook_file_paths(&stdin_buf)
        .into_iter()
        .filter_map(|path_str| {
            // Crush joins a relative path to the working folder in the payload, and reads that file.
            let path_str = if engine == "crush" {
                crush_absolute(&path_str, cwd.as_deref())
            } else {
                path_str
            };
            cached_warning(&cache_root, &path_str)
        })
        .collect();
    if !warnings.is_empty() {
        say(engine, &warnings.join("\n"));
    }
}

/// The warning for `path_str` when it is inside the managed cache, or when it cannot be read.
fn cached_warning(cache_root: &std::path::Path, path_str: &str) -> Option<String> {
    let expanded = match paths::expand_tilde(path_str) {
        Ok(path) => path,
        Err(e) => return Some(format!("\u{26a0} llmenv config-guard skipped: {e:#}")),
    };
    if !crate::util::is_within(cache_root, &expanded) {
        return None;
    }
    let config_path = paths::config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "~/.config/llmenv/config.yaml".to_string());
    Some(format!(
        "\u{26a0} llmenv: {path_str} is inside the managed cache and will be overwritten \
         on the next config regeneration.\n\
         Edit your source config instead: {config_path}\n\
         Then run: llmenv regenerate"
    ))
}

/// The files that a hook payload writes: `tool_input.file_path`, or each file of an opencode
/// `patch` call, made absolute against the payload's `cwd`.
fn extract_hook_file_paths(stdin_buf: &str) -> Vec<String> {
    if let Some(path) = extract_hook_file_path(stdin_buf) {
        return vec![path];
    }
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(stdin_buf) else {
        return Vec::new();
    };
    if payload["tool_name"] != "patch" {
        return Vec::new();
    }
    let cwd = std::path::Path::new(payload["cwd"].as_str().unwrap_or_default());
    crate::util::patch_paths::patch_paths(
        payload["tool_input"]["patchText"]
            .as_str()
            .unwrap_or_default(),
    )
    .into_iter()
    .map(|p| cwd.join(p).display().to_string())
    .collect()
}

/// Extract `tool_input.file_path` from a raw hook payload JSON string.
///
/// Returns `None` on parse failure (logged to stderr unless the buffer is
/// empty, which is expected outside a hook invocation) or when the field is
/// missing/non-string.
pub(super) fn extract_hook_file_path(stdin_buf: &str) -> Option<String> {
    match serde_json::from_str::<serde_json::Value>(stdin_buf) {
        Ok(v) => v
            .get("tool_input")
            // A Crush `lsp_rename` writes inside its search folder, which it names `path`.
            .and_then(|ti| {
                ti.get("file_path")
                    .or_else(|| ti.get("path"))
                    .and_then(serde_json::Value::as_str)
            })
            .map(str::to_owned),
        Err(e) => {
            if !stdin_buf.trim().is_empty() {
                eprintln!("llmenv config-guard: failed to parse hook payload: {e}");
            }
            None
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
