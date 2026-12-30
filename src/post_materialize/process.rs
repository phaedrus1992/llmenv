//! One command as a child process: its folder, its time limit, and its output.

use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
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
/// While it runs, llmenv records the signal, stops the group, and then ends as the signal asks.
struct Signals {
    /// The number of the signal that arrived during a command, or 0.
    hit: Arc<AtomicUsize>,
    /// No command runs, so a signal has its default action.
    idle: Arc<AtomicBool>,
}

/// The handlers are registered one time for a process, because a second registration would run
/// after the first and could not take the signal from it.
static SIGNALS: OnceLock<Result<Signals, String>> = OnceLock::new();

impl Signals {
    fn register() -> std::io::Result<Self> {
        let signals = Self {
            hit: Arc::default(),
            idle: Arc::default(),
        };
        for signal in [SIGINT, SIGTERM, SIGHUP] {
            signal_hook::flag::register_conditional_default(signal, Arc::clone(&signals.idle))?;
            let number = usize::try_from(signal).unwrap_or_default();
            signal_hook::flag::register_usize(signal, Arc::clone(&signals.hit), number)?;
        }
        Ok(signals)
    }

    /// Record signals from now on, until [`Self::release`].
    fn hold() -> anyhow::Result<&'static Self> {
        let signals = SIGNALS
            .get_or_init(|| Self::register().map_err(|e| e.to_string()))
            .as_ref()
            .map_err(|e| anyhow::anyhow!("cannot watch for signals: {e}"))?;
        signals.hit.store(0, Ordering::SeqCst);
        signals.idle.store(false, Ordering::SeqCst);
        Ok(signals)
    }

    fn hit(&self) -> bool {
        self.hit.load(Ordering::SeqCst) != 0
    }

    /// Give the signals their default action again. A signal that arrived ends llmenv here.
    fn release(&self) {
        self.idle.store(true, Ordering::SeqCst);
        let signal = i32::try_from(self.hit.swap(0, Ordering::SeqCst)).unwrap_or_default();
        if signal != 0
            && let Err(e) = signal_hook::low_level::emulate_default_handler(signal)
        {
            tracing::error!("cannot stop for signal {signal}: {e}");
        }
    }
}

/// Keep every later signal from its default action. A caller that handles signals itself, such
/// as `llmenv launch`, calls this after it installs its handlers.
pub(crate) fn leave_signals_to_caller() {
    if let Some(Ok(signals)) = SIGNALS.get() {
        signals.idle.store(false, Ordering::SeqCst);
    }
}

/// Register the handlers as a finished command leaves them.
#[cfg(test)]
pub(super) fn hold_and_release_signals() -> anyhow::Result<()> {
    Signals::hold()?.release();
    Ok(())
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
    let limit = entry.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    let signals = Signals::hold()?;
    let spawned = command
        .spawn()
        .with_context(|| format!("{context}: cannot start '{first}'"));
    let ended =
        spawned.and_then(|mut child| wait(&mut child, Duration::from_secs(limit.into()), signals));
    let tail = show_output(&mut output);
    signals.release();
    let end = ended?;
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
