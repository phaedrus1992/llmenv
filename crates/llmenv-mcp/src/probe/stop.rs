//! Stopping the probe process and its process group.

/// Send `SIGTERM` to the process group that `pid` leads. The probe starts the server with
/// `process_group(0)`, so `pid` is the group's own id. A direct syscall: no `kill` process starts.
///
/// A pid that belongs to another group is refused, because the signal would reach the group of
/// another process (#4278). The caller MUST still own the unreaped child, so the pid stays its
/// own. An exited leader that is not reaped is a zombie: macOS reports no group for it, and the
/// signal still goes out, because its group keeps running.
fn signal_group(pid: u32) -> std::io::Result<()> {
    let pid = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        // A group of pid 1 would reach every process that this user may signal. A child that was
        // just spawned cannot have pid 1, so this is a guard against a wrong id.
        .ok_or_else(|| std::io::Error::other(format!("pid {pid} is not a process")))?;
    if pid.as_raw_nonzero().get() == 1 {
        return Err(std::io::Error::other(
            "refusing to signal the process group of pid 1",
        ));
    }
    match crate::mcp::proxy_kill::process_group_of(pid) {
        Ok(group) if group != pid => {
            return Err(std::io::Error::other(format!(
                "pid {} does not lead its own process group, so its group is not signaled",
                pid.as_raw_nonzero()
            )));
        }
        Ok(_) | Err(rustix::io::Errno::SRCH) => {}
        Err(e) => return Err(e.into()),
    }
    rustix::process::kill_process_group(pid, rustix::process::Signal::TERM)
        .map_err(std::io::Error::from)
}

/// Stop the child and its process group. `kill_on_drop` is only the backstop for an early return.
pub(super) async fn stop_group(child: &mut tokio::process::Child, command: &str) {
    if let Some(pid) = child.id()
        && let Err(e) = signal_group(pid)
    {
        // The server may still run, and hook stderr never reaches the agent (#3204).
        llmenv_util::agent_notice::record_logged(format!(
            "llmenv: cannot stop the process group of MCP server `{command}`: {e}. What the \
             server started may still run. Fix: stop that process by hand."
        ));
    }
    if let Err(e) = child.kill().await {
        llmenv_util::agent_notice::record_logged(format!(
            "llmenv: cannot stop the MCP text probe `{command}`: {e}. Fix: stop that process by \
             hand."
        ));
    }
}

#[cfg(all(test, unix))]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn signal_group_ends_a_group_leader_and_what_it_started() {
        use std::os::unix::process::CommandExt;
        let mut leader = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & wait"])
            .process_group(0)
            .spawn()
            .unwrap();
        signal_group(leader.id()).unwrap();
        let status = leader.wait().unwrap();
        assert!(!status.success());
    }

    // #4278: a pid that does not lead its own group names the group of another process, so the
    // signal is refused and the process stays.
    #[test]
    fn signal_group_refuses_a_pid_that_does_not_lead_its_group() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let err = signal_group(child.id()).unwrap_err().to_string();
        assert!(err.contains("does not lead its own process group"), "{err}");
        assert!(child.try_wait().unwrap().is_none(), "the child must stay");
        child.kill().unwrap();
        child.wait().unwrap();
    }

    // A leader that exited but is not reaped still holds its pid, and its group keeps running.
    // macOS answers `getpgid` of such a zombie with ESRCH, and the signal must still go out.
    #[test]
    fn signal_group_reaches_the_group_of_a_leader_that_already_exited() {
        use std::os::unix::process::CommandExt;
        let mut leader = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & exit 0"])
            .process_group(0)
            .spawn()
            .unwrap();
        let pgid = leader.id();
        // The leader stays a zombie until `wait`, so the pid is still its own.
        while !std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pgid.to_string()])
            .output()
            .unwrap()
            .stdout
            .starts_with(b"Z")
        {
            std::thread::yield_now();
        }
        signal_group(pgid).unwrap();
        leader.wait().unwrap();
        let alive = |pgid: u32| {
            let out = std::process::Command::new("ps")
                .args(["-eo", "pgid="])
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout)
                .split_whitespace()
                .any(|p| p == pgid.to_string())
        };
        let mut gone = false;
        for _ in 0..200 {
            if !alive(pgid) {
                gone = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(gone, "group {pgid} still has members 4s after the signal");
    }

    #[test]
    fn signal_group_reports_a_pid_that_is_not_a_process() {
        let err = signal_group(u32::MAX).unwrap_err().to_string();
        assert!(err.contains("not a process"), "{err}");
    }
}
