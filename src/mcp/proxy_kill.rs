//! Stop a proxy that ignored SIGTERM, with SIGKILL (#4265).

use std::ops::ControlFlow;
use std::path::Path;
use std::time::Duration;

use crate::mcp::proxy_ops::{StopOutcome, proxy_target, wait_for_exit};

/// Whether `pid` leads its own process group, so a signal to the group reaches only what that
/// process started. A pid that is gone, or that belongs to the group of another process, does
/// not lead its own group (#4278).
pub(crate) fn leads_own_group(pid: rustix::process::Pid) -> bool {
    rustix::process::getpgid(Some(pid)).is_ok_and(|group| group == pid)
}

/// The process group of `pid`, as `getpgid` reports it. macOS answers ESRCH for a zombie, so a
/// caller that owns an unreaped child reads ESRCH as an exited leader, not as a missing group.
pub(crate) fn process_group_of(
    pid: rustix::process::Pid,
) -> rustix::io::Result<rustix::process::Pid> {
    rustix::process::getpgid(Some(pid))
}

/// Send SIGKILL to the proxy that the pidfile names, and wait up to `wait` for it to exit. The
/// pidfile and the command line are checked again, so a pid that was reused after the SIGTERM wait
/// is not signaled. The proxy starts as the leader of its own process group, and `icm serve` runs
/// in that group, so one signal ends both. A proxy that is not a group leader gets the signal
/// alone: the group of another process is never signaled. The group check and the signal are two
/// system calls, so a pid that is reused between them is a residual race that the pid and command
/// checks only narrow.
///
/// # Errors
/// The pidfile cannot be read, or the system refuses the signal.
pub(crate) fn kill_proxy(pid_path: &Path, wait: Duration) -> anyhow::Result<StopOutcome> {
    let target = match proxy_target(pid_path)? {
        ControlFlow::Break(outcome) => return Ok(outcome),
        ControlFlow::Continue(target) => target,
    };
    let signal = rustix::process::Signal::KILL;
    let sent = if leads_own_group(target) {
        rustix::process::kill_process_group(target, signal)
    } else {
        rustix::process::kill_process(target, signal)
    };
    match sent {
        Ok(()) => wait_for_exit(target, wait, "SIGKILL"),
        Err(rustix::io::Errno::SRCH) => Ok(StopOutcome::Gone),
        Err(e) => Err(anyhow::anyhow!(
            "the system refused SIGKILL for mcp-proxy (pid {}): {e}. Fix: stop it as the user \
             that owns it, then run the restart again",
            target.as_raw_nonzero()
        )),
    }
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::mcp::proxy::is_alive;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::CommandExt;

    /// A script named `mcp-proxy` with the arguments of the real proxy, so `is_proxy_command`
    /// accepts it. `body` is the shell text after the shebang.
    fn fake_proxy(dir: &Path, body: &str, own_group: bool) -> std::process::Child {
        let script = dir.join("mcp-proxy");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut cmd = std::process::Command::new(&script);
        cmd.args([
            "--host",
            "127.0.0.1",
            "--port",
            "1",
            "--",
            "/usr/local/bin/icm",
            "serve",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
        if own_group {
            cmd.process_group(0);
        }
        cmd.spawn().unwrap()
    }

    /// Poll until `done` holds, for at most five seconds. A killed child is reaped by another
    /// process, so its end is not visible at the moment of the signal.
    fn wait_until(done: impl Fn() -> bool) -> bool {
        for _ in 0..100 {
            if done() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        done()
    }

    #[test]
    fn a_proxy_that_ignores_sigterm_ends_with_sigkill() {
        let dir = tempfile::tempdir().unwrap();
        let ready = dir.path().join("trap-ready");
        // The marker proves that the trap is in place, so the SIGTERM below cannot arrive early.
        let body = format!(
            "trap '' TERM\ntouch {}\nwhile true; do sleep 1; done",
            ready.display()
        );
        let child = fake_proxy(dir.path(), &body, false);
        assert!(
            wait_until(|| ready.exists()),
            "the script never set its trap"
        );
        let pid = child.id();
        let pid_path = dir.path().join("mcp-proxy.pid");
        std::fs::write(&pid_path, pid.to_string()).unwrap();
        // Reap the child in the background: a zombie still answers `kill -0`.
        let mut child = child;
        let reaper = std::thread::spawn(move || child.wait());

        let term = crate::mcp::proxy_ops::stop_proxy(&pid_path, Duration::from_millis(500));
        assert_eq!(term.unwrap(), StopOutcome::StillRunning);
        let outcome = kill_proxy(&pid_path, Duration::from_secs(5)).unwrap();
        assert_eq!(outcome, StopOutcome::Stopped);
        assert!(!reaper.join().unwrap().unwrap().success());
    }

    #[test]
    fn the_child_of_a_proxy_that_leads_its_group_ends_too() {
        let dir = tempfile::tempdir().unwrap();
        let child_pid_file = dir.path().join("child.pid");
        let body = format!("sleep 60 &\necho $! > {}\nwait", child_pid_file.display());
        let mut child = fake_proxy(dir.path(), &body, true);
        let pid_path = dir.path().join("mcp-proxy.pid");
        std::fs::write(&pid_path, child.id().to_string()).unwrap();
        assert!(wait_until(|| child_pid_file.exists()
            && std::fs::read_to_string(&child_pid_file)
                .is_ok_and(|t| !t.trim().is_empty())));
        let grandchild: u32 = std::fs::read_to_string(&child_pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(is_alive(grandchild), Some(true));
        let reaper = std::thread::spawn(move || child.wait());

        let outcome = kill_proxy(&pid_path, Duration::from_secs(5)).unwrap();
        reaper.join().unwrap().unwrap();
        assert_eq!(outcome, StopOutcome::Stopped);
        assert!(
            wait_until(|| is_alive(grandchild) != Some(true)),
            "the child is gone"
        );
    }

    #[test]
    fn a_pid_that_runs_another_command_is_not_signaled() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("mcp-proxy.pid");
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        std::fs::write(&pid_path, child.id().to_string()).unwrap();
        let outcome = kill_proxy(&pid_path, Duration::from_millis(200)).unwrap();
        assert!(
            matches!(&outcome, StopOutcome::NotProxy(c) if c.contains("sleep")),
            "{outcome:?}"
        );
        assert_eq!(
            is_alive(child.id()),
            Some(true),
            "the other process is untouched"
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn no_pidfile_means_nothing_to_kill() {
        let dir = tempfile::tempdir().unwrap();
        let outcome = kill_proxy(&dir.path().join("none.pid"), Duration::from_millis(50));
        assert_eq!(outcome.unwrap(), StopOutcome::NoPidfile);
    }
}
