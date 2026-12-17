//! The child process that runs a consolidation backend: spawn it, wait for it, and kill
//! its process group on a timeout (#1093, #1165).

use std::process::Stdio;
use std::time::Duration;

use super::notice_with_fix;

/// Spawn `cmd` with piped stdio and `kill_on_drop` set. Without it, a child
/// whose future is dropped on timeout (e.g. `tokio::time::timeout` firing on
/// [`call_claude`]'s [`LLM_TIMEOUT`]) keeps running as an orphan — dropping a
/// `Child` handle is not termination (#1093, same root cause as the
/// `mcp-proxy` orphan fixed in #1087).
///
/// Also joins the child to its own process group (mirroring
/// [`crate::mcp::proxy::detach_process_group`]'s pattern) so
/// [`wait_with_timeout_or_kill_group`] can kill the whole group on timeout —
/// `kill_on_drop` alone only signals the direct pid, not any descendants the
/// child spawns (#1165).
pub(super) fn spawn_with_kill_on_drop(
    mut cmd: tokio::process::Command,
) -> std::io::Result<tokio::process::Child> {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    cmd.spawn()
}

/// Wait for `child` to exit, or kill its whole process group on `timeout`.
///
/// `kill_on_drop` (set by [`spawn_with_kill_on_drop`]) only signals `child`'s
/// own pid when the returned future is dropped — any descendants it spawned
/// (MCP servers, tool subprocesses) are not in that signal's blast radius and
/// survive as orphans. `spawn_with_kill_on_drop` makes `child` its own
/// process-group leader, so on timeout this sends `SIGKILL` to the whole
/// group (see [`kill_process_group`]) rather than relying on `kill_on_drop`
/// alone.
///
/// # Errors
/// Returns an error if `child` doesn't exit within `timeout` or if waiting on
/// it fails.
/// The child did not exit within the timeout, and its process group was killed.
#[derive(Debug)]
pub(super) struct WaitTimedOut {
    pid: Option<u32>,
    timeout: Duration,
}

impl std::fmt::Display for WaitTimedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "process (pid {:?}) timed out after {:?}",
            self.pid, self.timeout
        )
    }
}

impl std::error::Error for WaitTimedOut {}

pub(super) async fn wait_with_timeout_or_kill_group(
    mut child: tokio::process::Child,
    timeout: Duration,
) -> anyhow::Result<std::process::Output> {
    let pid = child.id();
    // The leader is reaped only after both pipes close, and the child stays owned until the group
    // is signaled. An unreaped leader keeps its pid, so the pid cannot name an unrelated process
    // (#4278). `wait_with_output` would drop the child first and leave the pid free for reuse.
    drop(child.stdin.take());
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    match tokio::time::timeout(timeout, collect_output(&mut child, stdout, stderr)).await {
        Ok(result) => Ok(result?),
        Err(_elapsed) => {
            if let Some(pid) = pid {
                kill_process_group(pid);
            }
            Err(WaitTimedOut { pid, timeout }.into())
        }
    }
}

/// Read the output pipes to the end, then wait for the exit, without taking ownership of `child`.
/// A read error ends the call at once, as in `Child::wait_with_output`. The wait comes last, so
/// a leader that exits while a group member holds a pipe stays unreaped until the pipes close.
async fn collect_output(
    child: &mut tokio::process::Child,
    stdout: Option<tokio::process::ChildStdout>,
    stderr: Option<tokio::process::ChildStderr>,
) -> std::io::Result<std::process::Output> {
    use tokio::io::AsyncReadExt;
    async fn read_all<R: tokio::io::AsyncRead + Unpin>(
        pipe: Option<R>,
    ) -> std::io::Result<Vec<u8>> {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            pipe.read_to_end(&mut buf).await?;
        }
        Ok(buf)
    }
    let (stdout, stderr) = tokio::try_join!(read_all(stdout), read_all(stderr))?;
    let status = child.wait().await?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Whether `pid` is safe to negate for a group-kill syscall. Rejects `<= 0`
/// (not a valid pid, or 0 = the caller's own group) *and* `1`: negated for
/// `kill(2)`, pid 1 becomes `-1`, which the kernel special-cases as "every
/// process the caller may signal, except pid 1" rather than "process group
/// 1" — the exact broadcast disaster a `pid <= 0` guard alone would miss
/// (#1165, found during pre-pr-review's security-audit pass).
fn is_safe_kill_target(pid: i32) -> bool {
    pid > 1
}

/// Send `SIGKILL` to `pid`'s whole process group. `pid` must be a
/// process-group leader (its own pgid), as [`spawn_with_kill_on_drop`]
/// arranges via `process_group(0)` — killing an arbitrary pid's group could
/// otherwise take out unrelated siblings.
///
/// Goes through `rustix::process::kill_process_group` (a direct syscall)
/// rather than fork+exec'ing the `kill` binary, so no `kill` process start adds latency.
/// Best-effort: a failure here just means the timeout error below is the
/// only signal.
fn kill_process_group(pid: u32) {
    #[cfg(unix)]
    {
        let Ok(pid_i32) = i32::try_from(pid) else {
            return;
        };
        if !is_safe_kill_target(pid_i32) {
            return;
        }
        let Some(pid) = rustix::process::Pid::from_raw(pid_i32) else {
            return;
        };
        // ESRCH means the group already exited, which is the normal outcome. Any other error
        // (EPERM, for one) leaves a child running, so it is logged (#2666).
        match rustix::process::kill_process_group(pid, rustix::process::Signal::KILL) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => {}
            Err(e) => {
                // The cause goes to the log below, and the agent gets a fixed text (#4217).
                notice_with_fix(&format!(
                    "consolidation cannot stop the process group {pid_i32}, so it can still run. \
                     Fix: stop that process group by hand. The cause is in the llmenv log."
                ));
                tracing::error!(
                    pid = pid_i32,
                    error = %e,
                    "cannot kill the consolidation process group"
                )
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::*;

    // -- child-process timeout lifecycle (#1093) --

    /// A timed-out LLM-backend child must not be orphaned: dropping the
    /// timeout future (which drops the `Child`) has to actually kill the
    /// process, not just close our handle to it. Uses `sleep 30` in place of
    /// `claude` so the test doesn't depend on the `claude` binary being
    /// installed.
    #[tokio::test]
    async fn timeout_kills_the_child_instead_of_orphaning_it() {
        let mut cmd = tokio::process::Command::new("sleep");
        cmd.arg("30");
        let mut child = spawn_with_kill_on_drop(cmd).expect("spawn sleep 30");
        let pid = child.id().expect("child has a pid");

        let result = tokio::time::timeout(Duration::from_millis(50), child.wait()).await;
        assert!(result.is_err(), "`sleep 30` should not exit within 50ms");

        drop(child); // triggers kill_on_drop if set

        // kill_on_drop's SIGKILL + async reap isn't instantaneous — poll with
        // a generous bound rather than asserting immediately after drop.
        let mut still_alive = true;
        for _ in 0..100 {
            if crate::mcp::proxy::is_own_process_alive(pid) != Some(true) {
                still_alive = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !still_alive,
            "pid {pid} was still alive 2s after dropping the timed-out child"
        );
    }

    /// #1165: `kill_on_drop` only signals the direct child pid — `claude -p`'s
    /// own descendants (MCP servers, tool subprocesses) are not touched by it.
    /// Uses `sh -c "sleep 30 & wait"` as a stand-in that spawns its own child,
    /// unlike the bare `sleep 30` above, so it can actually catch this: a fix
    /// that only kills the direct pid leaves the grandchild running.
    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_kills_the_whole_process_group_not_just_the_direct_child() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg("sleep 30 & wait");
        let child = spawn_with_kill_on_drop(cmd).expect("spawn sh");
        let pid = child.id().expect("child has a pid");

        // Give the grandchild (`sleep 30`) time to actually spawn and join
        // the group before the timeout fires.
        tokio::time::sleep(Duration::from_millis(200)).await;

        let result = wait_with_timeout_or_kill_group(child, Duration::from_millis(50)).await;
        let err = result.expect_err("sh should not exit within 50ms");
        assert!(
            err.downcast_ref::<WaitTimedOut>().is_some(),
            "a timeout must be the typed error, got {err:#}"
        );

        // No process anywhere should still carry this pgid — proves the
        // whole group (the direct `sh` child and its `sleep 30` grandchild)
        // was reaped, not just whatever kill_on_drop already covered.
        let mut group_alive = true;
        for _ in 0..100 {
            if !any_process_has_pgid(pid) {
                group_alive = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !group_alive,
            "process group {pid} still has members 2s after timeout"
        );
    }

    #[cfg(unix)]
    fn any_process_has_pgid(pgid: u32) -> bool {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-eo", "pgid="])
            .output()
        else {
            return false;
        };
        let pgid = pgid.to_string();
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .any(|p| p == pgid)
    }

    /// The wait returns what `Child::wait_with_output` returns: both pipes and the exit status.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_wait_collects_both_pipes_and_the_exit_status() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg("cat; echo out; echo err >&2; exit 3");
        let mut child = spawn_with_kill_on_drop(cmd).expect("spawn sh");
        {
            use tokio::io::AsyncWriteExt;
            let mut stdin = child.stdin.take().expect("piped stdin");
            stdin.write_all(b"in\n").await.expect("write stdin");
        }
        let output = wait_with_timeout_or_kill_group(child, Duration::from_secs(10))
            .await
            .expect("the child exits");
        assert_eq!(output.status.code(), Some(3));
        assert_eq!(output.stdout, b"in\nout\n");
        assert_eq!(output.stderr, b"err\n");
    }

    /// #4278: a leader that exited while a grandchild holds the pipes still has its group killed
    /// on the timeout, so the check of a group leader cannot replace the owned handle.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_kills_the_group_of_a_leader_that_already_exited() {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg("sleep 30 & exit 0");
        let child = spawn_with_kill_on_drop(cmd).expect("spawn sh");
        let pgid = child.id().expect("child has a pid");
        tokio::time::sleep(Duration::from_millis(200)).await;

        let result = wait_with_timeout_or_kill_group(child, Duration::from_millis(100)).await;
        let err = result.expect_err("the sleeper holds the pipes open");
        assert!(err.downcast_ref::<WaitTimedOut>().is_some(), "{err:#}");

        let mut group_alive = true;
        for _ in 0..100 {
            if !any_process_has_pgid(pgid) {
                group_alive = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            !group_alive,
            "group {pgid} still has members 2s after timeout"
        );
    }

    // #1165 (found during pre-pr-review, security-audit): a raw pid of 1
    // negated for a group-kill syscall becomes `kill(-1, sig)`, which the
    // kernel special-cases as "signal every process the caller may sign for,
    // except pid 1" — the same broadcast disaster a naive `pid <= 0` guard
    // was meant to prevent, just reached via a different value.
    #[test]
    fn is_safe_kill_target_rejects_broadcast_self_group_and_init() {
        assert!(!is_safe_kill_target(-5), "negative pid must be rejected");
        assert!(
            !is_safe_kill_target(0),
            "pid 0 (caller's own group) must be rejected"
        );
        assert!(
            !is_safe_kill_target(1),
            "pid 1 (would broadcast as -1) must be rejected"
        );
        assert!(is_safe_kill_target(2), "an ordinary pid must be accepted");
        assert!(
            is_safe_kill_target(12345),
            "an ordinary pid must be accepted"
        );
    }
}
