//! One command as a child process: its folder, its time limit, and its output.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use llmenv_config::PostMaterialize;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

const DEFAULT_TIMEOUT_SECS: u32 = 30;
/// The lines of command output that an error shows.
const TAIL_LINES: usize = 20;
/// The bytes at the end of the output that the error lines come from.
const TAIL_BYTES: u64 = 64 * 1024;

/// How the wait for a command ended.
enum End {
    Exit(ExitStatus),
    TimedOut,
    Interrupted,
}

/// The signals that stop llmenv. A command has its own process group, so they do not reach it.
/// While it runs, llmenv records them and stops the group.
struct Signals {
    hit: Arc<AtomicBool>,
    idle: Arc<AtomicBool>,
}

impl Signals {
    fn watch() -> anyhow::Result<Self> {
        let (hit, idle) = (Arc::default(), Arc::new(AtomicBool::new(false)));
        for signal in [SIGINT, SIGTERM, SIGHUP] {
            // This handler runs first. It does the default action after the command ended.
            signal_hook::flag::register_conditional_default(signal, Arc::clone(&idle))?;
            signal_hook::flag::register(signal, Arc::clone(&hit))?;
        }
        Ok(Self { hit, idle })
    }

    fn hit(&self) -> bool {
        self.hit.load(Ordering::Relaxed)
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        self.idle.store(true, Ordering::Relaxed);
    }
}

/// A program with a path separator is relative to the folder of the file that declares it. A bare
/// name comes from `PATH`.
fn program(base: &Path, name: &str) -> PathBuf {
    let path = Path::new(name);
    if path.is_relative() && name.contains('/') {
        base.join(path)
    } else {
        path.to_path_buf()
    }
}

/// Run one command in the folder of the file that declares it, send its output to stderr, and
/// check its exit status. Stdout of llmenv stays clean, because the shell evaluates it.
pub(super) fn run_one(
    entry: &PostMaterialize,
    folder: &Path,
    env: &[(String, String)],
) -> anyhow::Result<()> {
    let (name, folder_text) = (&entry.name, folder.display());
    let context = format!("post_materialize '{name}' for {folder_text}");
    let (first, args) = entry
        .command
        .split_first()
        .with_context(|| format!("{context}: the command is empty"))?;
    // The folder of the shell can be a project that the user does not trust, so it is never the
    // folder of a command.
    let base = entry.bundle_origin.as_deref().unwrap_or(Path::new("/"));
    // A file takes the output, so a child that keeps the stream open cannot block llmenv.
    let mut output = tempfile::tempfile().context("cannot create the output file")?;
    let mut command = Command::new(program(base, first));
    command
        .args(args)
        .current_dir(base)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::from(output.try_clone()?))
        .stderr(Stdio::from(output.try_clone()?));
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let signals = Signals::watch().context("cannot watch for signals")?;
    let mut child = command
        .spawn()
        .with_context(|| format!("{context}: cannot start '{first}'"))?;
    let limit = entry.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    let end = wait(&mut child, Duration::from_secs(limit.into()), &signals)?;
    let tail = show_output(&mut output);
    match end {
        End::Exit(status) if status.success() => Ok(()),
        End::Exit(status) => anyhow::bail!("{context}: the command failed ({status})\n{tail}"),
        End::TimedOut => {
            anyhow::bail!("{context}: the command passed its limit of {limit} s\n{tail}")
        }
        End::Interrupted => anyhow::bail!("{context}: a signal stopped the command\n{tail}"),
    }
}

/// Copy the output to stderr, and return its last lines.
fn show_output(output: &mut std::fs::File) -> String {
    let mut tail = Vec::new();
    let read = output
        .rewind()
        .and_then(|()| std::io::copy(output, &mut std::io::stderr()))
        .and_then(|length| output.seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES))))
        .and_then(|_| output.read_to_end(&mut tail));
    if let Err(e) = read {
        tracing::error!("cannot read the command output: {e}");
    }
    let text = String::from_utf8_lossy(&tail);
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
}

/// Wait for the command. At the limit or on a signal, the whole process group is killed.
fn wait(child: &mut Child, limit: Duration, signals: &Signals) -> anyhow::Result<End> {
    let start = Instant::now();
    let end = loop {
        if let Some(status) = child.try_wait()? {
            return Ok(End::Exit(status));
        }
        if signals.hit() {
            break End::Interrupted;
        }
        if start.elapsed() >= limit {
            break End::TimedOut;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    kill_group(child);
    child.wait()?;
    Ok(end)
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
