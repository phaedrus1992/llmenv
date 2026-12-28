//! The user commands that run after llmenv writes an engine config folder (#4502).

use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context as _;

use crate::adapter::AgentAdapter;
use crate::config::Config;
use crate::materialize::manifest::CacheManifest;
use crate::merge::MergedManifest;
use crate::scope::ActiveScopes;
use llmenv_config::PostMaterialize;

const DEFAULT_TIMEOUT_SECS: u32 = 30;
const MAX_TIMEOUT_SECS: u32 = 300;
/// The lines of command output that an error shows.
const TAIL_LINES: usize = 20;
/// The variables that name the config folder of an engine.
const FOLDER_VARS: [&str; 3] = [
    "CLAUDE_CONFIG_DIR",
    "CRUSH_GLOBAL_CONFIG",
    "OPENCODE_CONFIG_DIR",
];

/// Check the entries of one source, `context`.
///
/// # Errors
/// An entry has no name or program, an unknown engine, or a time limit outside 1 to 300.
pub(crate) fn validate(context: &str, entries: &[PostMaterialize]) -> anyhow::Result<()> {
    for entry in entries {
        let name = &entry.name;
        anyhow::ensure!(
            !name.is_empty(),
            "{context}: a post_materialize entry has no name"
        );
        anyhow::ensure!(
            entry.command.first().is_some_and(|p| !p.is_empty()),
            "{context}: post_materialize '{name}' has no command. Set `command` to a list that \
             starts with a program."
        );
        let known = crate::adapter::known_engine_ids();
        if let Some(engine) = entry.engines.iter().find(|e| !known.contains(e)) {
            anyhow::bail!(
                "{context}: post_materialize '{name}' names the unknown engine '{engine}'. \
                 Known engines: {}.",
                known.join(", ")
            );
        }
        anyhow::ensure!(
            entry
                .timeout_secs
                .is_none_or(|t| (1..=MAX_TIMEOUT_SECS).contains(&t)),
            "{context}: post_materialize '{name}': timeout_secs must be 1 to {MAX_TIMEOUT_SECS}"
        );
    }
    Ok(())
}

/// The commands of config.yaml run first, then those of the bundles in merge order. A bundle
/// entry has a `bundle_origin`, and the sort keeps the order inside each half.
pub(crate) fn config_first(mut entries: Vec<PostMaterialize>) -> Vec<PostMaterialize> {
    entries.sort_by_key(|e| e.bundle_origin.is_some());
    entries
}

/// Put the commands of the top-level list of config.yaml before those of the bundles.
///
/// # Errors
/// An entry of the list is not valid.
pub(crate) fn add_from_config(
    config: &Config,
    manifest: &mut MergedManifest,
) -> anyhow::Result<()> {
    validate("config.yaml", &config.post_materialize)?;
    validate(
        "config.yaml capabilities",
        &config.capabilities.post_materialize,
    )?;
    let commands = &mut manifest.capabilities.post_materialize;
    commands.splice(0..0, config.post_materialize.iter().cloned());
    Ok(())
}

/// Run the commands of `manifest` for the folder that `adapter` wrote. After a failure, the folder
/// records no content hash, so the next build runs the commands again.
///
/// # Errors
/// A command cannot start, fails, or passes its time limit.
pub(crate) fn run_after_build(
    adapter: &dyn AgentAdapter,
    manifest: &MergedManifest,
    active: &ActiveScopes,
    adapter_root: &Path,
    folder: &Path,
) -> anyhow::Result<()> {
    let engine = adapter.name().replace('-', "_");
    let mut entries = manifest
        .capabilities
        .post_materialize
        .iter()
        .filter(|e| e.engines.is_empty() || e.engines.contains(&engine))
        .peekable();
    if entries.peek().is_none() {
        return Ok(());
    }
    let state_dir = crate::materialize::state::state_dir(adapter_root);
    let mut env: Vec<(String, String)> = adapter
        .env_vars(folder, &state_dir)?
        .into_iter()
        .filter(|(key, _)| FOLDER_VARS.contains(&key.as_str()))
        .collect();
    env.push(("LLMENV_ENGINE".to_string(), engine.clone()));
    env.push(("LLMENV_PROJECT".to_string(), project(active)));
    let result = entries.try_for_each(|entry| run_one(entry, folder, &env));
    if result.is_err() {
        forget_hash(folder);
    }
    result
}

/// The id of the deepest active project scope, or an empty string.
fn project(active: &ActiveScopes) -> String {
    active
        .scopes
        .iter()
        .filter(|s| s.kind == "project")
        .max_by_key(|s| s.project_root.as_ref().map_or(0, |r| r.as_os_str().len()))
        .map(|s| s.id.clone())
        .unwrap_or_default()
}

fn forget_hash(folder: &Path) {
    let cleared = CacheManifest::read(folder).and_then(|found| match found {
        Some(mut recorded) => {
            recorded.content_hash = String::new();
            recorded.write(folder)
        }
        None => Ok(()),
    });
    if let Err(e) = cleared {
        tracing::error!(folder = %folder.display(), "cannot clear the content hash: {e:#}");
    }
}

/// A program with a path separator is relative to the bundle that declares it. A bare name comes
/// from `PATH`.
fn program(entry: &PostMaterialize, name: &str) -> PathBuf {
    let path = Path::new(name);
    match &entry.bundle_origin {
        Some(bundle) if path.is_relative() && name.contains('/') => bundle.join(path),
        _ => path.to_path_buf(),
    }
}

/// Run one command, send its output to stderr, and check its exit status. Stdout of llmenv stays
/// clean, because the shell evaluates it.
fn run_one(entry: &PostMaterialize, folder: &Path, env: &[(String, String)]) -> anyhow::Result<()> {
    let (name, folder_text) = (&entry.name, folder.display());
    let context = format!("post_materialize '{name}' for {folder_text}");
    let (first, args) = entry
        .command
        .split_first()
        .with_context(|| format!("{context}: the command is empty"))?;
    // A file takes the output, so a child that keeps the stream open cannot block llmenv.
    let mut output = tempfile::tempfile().context("cannot create the output file")?;
    let mut command = Command::new(program(entry, first));
    command
        .args(args)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::from(output.try_clone()?))
        .stderr(Stdio::from(output.try_clone()?));
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .spawn()
        .with_context(|| format!("{context}: cannot start '{first}'"))?;
    let limit = entry.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    let status = wait(&mut child, Duration::from_secs(limit.into()))?;
    let text = read_output(&mut output);
    eprint!("{text}");
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    match status {
        Some(status) if status.success() => Ok(()),
        Some(status) => anyhow::bail!("{context}: the command failed ({status})\n{tail}"),
        None => anyhow::bail!("{context}: the command passed its limit of {limit} s\n{tail}"),
    }
}

fn read_output(output: &mut std::fs::File) -> String {
    let mut bytes = Vec::new();
    if let Err(e) = output
        .rewind()
        .and_then(|()| output.read_to_end(&mut bytes))
    {
        tracing::error!("cannot read the command output: {e}");
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The exit status, or `None` after the whole process group is killed at `limit`.
fn wait(child: &mut Child, limit: Duration) -> anyhow::Result<Option<ExitStatus>> {
    let start = Instant::now();
    while start.elapsed() < limit {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    kill_group(child);
    child.wait()?;
    Ok(None)
}

fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    if let Some(group) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        // The child leads its own group, so the signal reaches its children only.
        if let Err(e) = rustix::process::kill_process_group(group, rustix::process::Signal::KILL) {
            tracing::debug!("cannot kill the process group: {e}");
        }
    }
    if let Err(e) = child.kill() {
        tracing::debug!("cannot kill the command: {e}");
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
