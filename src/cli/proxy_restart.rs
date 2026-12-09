//! `llmenv doctor --restart-memory-proxy` (#2417).

use std::path::Path;
use std::time::Duration;

use crate::cli::{ProxyStart, ensure_local_memory_proxy};
use crate::{paths, scope};
use llmenv_mcp::proxy_kill::kill_proxy;
use llmenv_mcp::proxy_ops::{SpawnSource, StopOutcome, stop_proxy};

/// How long the proxy has to exit after SIGTERM. A machine under load can need far more than the
/// five seconds of the bind wait to finish the requests in flight (#4265).
const STOP_WAIT: Duration = Duration::from_secs(30);

/// How long the proxy has to exit after SIGKILL. The system ends the process at once, so only a
/// process that is stuck in the kernel needs this wait.
const KILL_WAIT: Duration = Duration::from_secs(5);

/// Stop the proxy that the pidfile names, then start it again.
pub(super) fn run(use_color: bool) -> anyhow::Result<()> {
    let pass = super::doctor_pass(use_color);
    let info = super::doctor_info(use_color);
    let config = crate::hook_run::load_cached_config(&paths::config_path()?)?;
    let config_dir = paths::config_dir()?;
    let active = scope::evaluate(&config, &scope::matcher::Env::detect_for_config(&config)?);
    let pid_path = crate::mcp::proxy::default_pid_path()?;
    let (outcome, escalated) = stop_or_kill(&pid_path)?;
    emit(report_stop(outcome, &pid_path, escalated)?, &pass, &info);
    let start = ensure_local_memory_proxy(&config, &config_dir, &active, SpawnSource::Restart);
    emit(report_start(start)?, &pass, &info);
    Ok(())
}

/// Stop the proxy with SIGTERM. A proxy that ignores SIGTERM for [`STOP_WAIT`] gets SIGKILL, and the
/// flag says that the run escalated (#4265).
fn stop_or_kill(pid_path: &Path) -> anyhow::Result<(StopOutcome, bool)> {
    match stop_proxy(pid_path, STOP_WAIT)? {
        StopOutcome::StillRunning => {
            tracing::info!(
                wait_secs = STOP_WAIT.as_secs(),
                "memory proxy ignored SIGTERM; sending SIGKILL to it and its process group"
            );
            Ok((kill_proxy(pid_path, KILL_WAIT)?, true))
        }
        other => Ok((other, false)),
    }
}

/// One line of progress for the user: a step that worked, or a step that had nothing to do.
#[derive(Debug, PartialEq, Eq)]
enum Note {
    Pass(&'static str),
    Info(&'static str),
    /// The proxy ignored SIGTERM and SIGKILL stopped it.
    Killed,
}

fn emit(note: Note, pass: &str, info: &str) {
    match note {
        Note::Pass(text) => eprintln!("{pass} {text}"),
        Note::Info(text) => eprintln!("{info} {text}"),
        Note::Killed => eprintln!(
            "{pass} Stopped the memory proxy with SIGKILL, because it ignored SIGTERM for {} seconds",
            STOP_WAIT.as_secs()
        ),
    }
}

/// What the stop step tells the user. An outcome that blocks the restart is an error. `escalated`
/// says that SIGKILL ran after SIGTERM failed.
fn report_stop(outcome: StopOutcome, pid_path: &Path, escalated: bool) -> anyhow::Result<Note> {
    match outcome {
        StopOutcome::StillRunning => anyhow::bail!(
            "mcp-proxy did not exit within {} seconds of SIGKILL. It may be stuck in the \
             kernel. Find its pid in {}, check that `ps -o command= -p <pid>` shows \
             `mcp-proxy`, and restart the machine if it stays.",
            KILL_WAIT.as_secs(),
            pid_path.display()
        ),
        StopOutcome::NotProxy(command) => anyhow::bail!(
            "the pid in {} runs `{}`, not mcp-proxy, so llmenv did not signal it. Delete the \
             pidfile and run this command again.",
            pid_path.display(),
            crate::util::display_safe(&command)
        ),
        StopOutcome::Stopped if escalated => Ok(Note::Killed),
        StopOutcome::Stopped => Ok(Note::Pass("Stopped the memory proxy")),
        StopOutcome::Gone => Ok(Note::Info(
            "The memory proxy in the pidfile was not running",
        )),
        StopOutcome::OtherUser => Ok(Note::Info(
            "The pid in the pidfile belongs to another user, so llmenv did not stop it",
        )),
        StopOutcome::NoPidfile => Ok(Note::Info("No memory proxy pidfile")),
    }
}

/// What the start step tells the user. A start that did not happen, and should have, is an error.
fn report_start(start: ProxyStart) -> anyhow::Result<Note> {
    match start {
        ProxyStart::Started => Ok(Note::Pass("Started the memory proxy")),
        ProxyStart::AlreadyRunning => anyhow::bail!(
            "something that llmenv does not track already holds the memory proxy address, \
             so no new proxy started. Find it with `lsof -iTCP:<port> -sTCP:LISTEN`, stop \
             it, and run this command again."
        ),
        ProxyStart::NotLocal => Ok(Note::Info("This host does not serve memory")),
        ProxyStart::Failed(cause) => anyhow::bail!("cannot start the memory proxy: {cause}"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn stop(outcome: StopOutcome) -> anyhow::Result<Note> {
        report_stop(outcome, Path::new("/state/mcp-proxy.pid"), false)
    }

    #[test]
    fn a_stop_that_cleared_the_way_is_reported_as_progress() {
        assert_eq!(
            stop(StopOutcome::Stopped).unwrap(),
            Note::Pass("Stopped the memory proxy")
        );
        assert!(matches!(stop(StopOutcome::Gone).unwrap(), Note::Info(_)));
        assert!(matches!(
            stop(StopOutcome::NoPidfile).unwrap(),
            Note::Info(_)
        ));
    }

    #[test]
    fn a_proxy_that_survives_sigkill_is_an_error_with_the_manual_fix() {
        let err = stop(StopOutcome::StillRunning).unwrap_err().to_string();
        assert!(err.contains("/state/mcp-proxy.pid"), "{err}");
        assert!(err.contains("SIGKILL"), "{err}");
    }

    #[test]
    fn a_stop_after_sigkill_says_so() {
        let note = report_stop(
            StopOutcome::Stopped,
            Path::new("/state/mcp-proxy.pid"),
            true,
        );
        assert_eq!(note.unwrap(), Note::Killed);
    }

    #[test]
    fn a_pid_that_is_not_the_proxy_is_an_error_naming_the_command() {
        let err = stop(StopOutcome::NotProxy("vim notes.md".into()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("vim notes.md"), "{err}");
        assert!(err.contains("did not signal"), "{err}");
    }

    #[test]
    fn a_command_line_with_control_characters_is_cleaned_in_the_error() {
        let err = stop(StopOutcome::NotProxy("evil\u{1b}[2Jcmd".into()))
            .unwrap_err()
            .to_string();
        assert!(!err.contains('\u{1b}'), "{err:?}");
    }

    #[test]
    fn start_results_map_to_progress_or_an_error() {
        assert_eq!(
            report_start(ProxyStart::Started).unwrap(),
            Note::Pass("Started the memory proxy")
        );
        assert!(matches!(
            report_start(ProxyStart::NotLocal).unwrap(),
            Note::Info(_)
        ));
        let held = report_start(ProxyStart::AlreadyRunning)
            .unwrap_err()
            .to_string();
        assert!(held.contains("lsof"), "{held}");
        let failed = report_start(ProxyStart::Failed("no binary".into()))
            .unwrap_err()
            .to_string();
        assert!(failed.contains("no binary"), "{failed}");
    }
}
