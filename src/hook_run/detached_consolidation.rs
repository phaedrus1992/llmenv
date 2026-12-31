//! Detaches post-session memory consolidation into a background child process so
//! the SessionEnd/PostSession hook returns immediately instead of blocking on MCP
//! round trips. Consolidation is fire-and-forget — the result text is not captured
//! for adapter context (PostSession is the final event).

use std::time::Duration;

use crate::consolidation;
use llmenv_mcp::mcp_client::McpHttpClient;

/// Per-call network timeout for the detached child's consolidation MCP calls.
const CONSOLIDATION_TIMEOUT: Duration = Duration::from_secs(30);

/// Child entrypoint: load config from disk, resolve the active memory backend
/// the same way a hook process would, and run post-session consolidation. The
/// parent points this child's stderr at a bounded log, and errors log via
/// `tracing::error!` rather than `warn!` because the default `EnvFilter`
/// (`RUST_LOG` unset) is ERROR-only and dropped the warning before it could
/// reach that log (#1133).
///
/// Emits a `[LLMENV_DETACHED] consolidation` trace line with wall time, CPU time,
/// and exit status when `LLMENV_TRACE_TIMING` is set (#3014).
///
/// With a `checkpoint` (#2396) the run records its phase there. The file stays after a failure
/// that a later run may fix, and goes away when nothing is left to do.
///
/// # Errors
/// Malformed or missing config, no active memory backend, invalid backend URL,
/// or an MCP call failure.
pub fn run_consolidation(
    config_path: &std::path::Path,
    checkpoint: Option<&std::path::Path>,
) -> anyhow::Result<()> {
    let t0 = std::time::Instant::now();
    let result = match checkpoint {
        // Two runs of one project have two checkpoints and one lock, so a second run stops while
        // the first runs (#3913, #4040).
        Some(path) => run_one_per_project(config_path, path),
        None => run_consolidation_at(config_path, None),
    };
    crate::trace::emit_detached_trace(&crate::trace::DetachedJob {
        kind: "consolidation",
        request_id: None,
        started: t0,
        exit: i32::from(result.is_err()),
    });
    // The child runs alone, so the notice reaches the agent through the spool (#3398). The notice
    // names the stage that failed and holds no error text. The cause is in the log (#4217, #3507).
    result.map_err(|failure| {
        crate::agent_notice::record_job_notice_with_cause(failure.notice, &failure.error);
        failure.error
    })
}

/// The notices of the stages of a consolidation run. Each names the part that failed, so the fix
/// points at that part (#4217).
const CONFIG_NOTICE: &str = "llmenv: memory consolidation cannot start, because the config, the \
     memory backend entry, or the project cannot be read. Fix: run `llmenv doctor` to check the \
     config and the working directory. The cause is in the llmenv log.";
const STATE_NOTICE: &str = "llmenv: memory consolidation cannot take its lock. Fix: check that \
     the state folder is writable. The cause is in the llmenv log.";
const RUNTIME_NOTICE: &str = "llmenv: memory consolidation cannot start its runtime. Fix: run \
     `llmenv doctor` to check the llmenv installation. The cause is in the llmenv log.";
const RUN_NOTICE: &str = "llmenv: memory consolidation failed. Fix: run `llmenv doctor` to check \
     the memory server and the consolidation backend. The cause is in the llmenv log.";

/// A failed stage: the notice for the agent, and the error for the log.
struct Failure {
    notice: &'static str,
    error: anyhow::Error,
}

/// The mapper of an error of the stage with `notice`.
fn at<E: Into<anyhow::Error>>(notice: &'static str) -> impl FnOnce(E) -> Failure {
    move |error| Failure {
        notice,
        error: error.into(),
    }
}

/// [`run_consolidation_at`] under the lock that the checkpoint names, which a resume also takes.
/// A run that finds the lock held stops, and its checkpoint stays for a later session.
fn run_one_per_project(
    config_path: &std::path::Path,
    checkpoint: &std::path::Path,
) -> Result<(), Failure> {
    use crate::hook_run::checkpoint::JobKind;
    use crate::hook_run::job_lock;
    let cwd = std::env::current_dir()
        .map_err(|e| anyhow::anyhow!("cannot read the working directory to name the project: {e}"))
        .map_err(at(CONFIG_NOTICE))?;
    let lock = match crate::hook_run::checkpoint::load(checkpoint) {
        Ok(job) => job_lock::of_checkpoint(checkpoint, &job),
        // The run itself reports a checkpoint that cannot be read.
        Err(_) => job_lock::of_project(checkpoint, JobKind::Consolidation, &cwd),
    }
    .map_err(at(STATE_NOTICE))?;
    job_lock::run_locked(&lock, JobKind::Consolidation, Some(checkpoint), || {
        run_consolidation_at(config_path, Some(checkpoint))
    })
    .map_err(at(STATE_NOTICE))
    .and_then(|ran| ran.unwrap_or(Ok(())))
}

/// Delete the checkpoint of a run that has nothing to do, such as consolidation switched off.
/// A checkpoint that stays is a notice, because a later session runs the job again (#3465).
fn settle(checkpoint: Option<&std::path::Path>) {
    crate::hook_run::checkpoint::finish(checkpoint);
}

// Real config load, scope detection, and a live MCP network call end to end
// — there is no seam here to inject a fake config/client without a larger
// dependency-injection refactor, so mutation testing (which would otherwise
// flag a mutant that replaces this whole body with `Ok(())`) cannot say
// anything useful about it. The tests below still exercise the real function
// through `run_consolidation` and assert the no-panic invariant.
#[mutants::skip]
fn run_consolidation_at(
    config_path: &std::path::Path,
    checkpoint: Option<&std::path::Path>,
) -> Result<(), Failure> {
    let config = crate::config::Config::load(config_path).map_err(at(CONFIG_NOTICE))?;
    let env = crate::scope::matcher::Env::detect_for_config(&config).map_err(at(CONFIG_NOTICE))?;
    let active = crate::scope::evaluate(&config, &env);
    let config_dir = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("config path has no parent"))
        .map_err(at(CONFIG_NOTICE))?;
    // The merged list, so a bundle-declared memory entry's consolidation
    // settings count (#2355), the same as its endpoint does.
    let merged =
        crate::memory::merged_memory(&config, config_dir, &active).map_err(at(CONFIG_NOTICE))?;
    let Some(cc) = consolidation::active_consolidation(&merged.memory, &active.tags) else {
        settle(checkpoint);
        return Ok(());
    };
    let url = crate::memory::memory_url(&config, config_dir, &active)
        .and_then(|call| call.into_url())
        .map_err(at(CONFIG_NOTICE))?;
    let cache = llmenv_mcp::mcp_client::SessionCache::for_url(&url);
    let client = McpHttpClient::new(url, CONSOLIDATION_TIMEOUT)
        .map_err(|e| anyhow::anyhow!("invalid memory backend URL: {e}"))
        .map_err(at(CONFIG_NOTICE))?
        .with_session_cache(cache)
        .with_recall_breaker(crate::hook_run::recall_breaker::default_path());

    // The parent starts this child in the session's directory, the same one the
    // scope detection above reads.
    let cwd = std::env::current_dir()
        .map_err(|e| anyhow::anyhow!("cannot read the working directory to name the project: {e}"))
        .map_err(at(CONFIG_NOTICE))?;
    // The checkpoint stays unsettled on this error, so the next session retries the run.
    let project = crate::memory::project::session_project(&cwd)
        .map_err(|e| e.context(format!("cannot name the project of {}", cwd.display())))
        .map_err(at(CONFIG_NOTICE))?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(at(RUNTIME_NOTICE))?;
    let state_dir = crate::paths::state_dir()
        .inspect_err(|e| {
            crate::agent_notice::record_fixed_with_cause(
                "llmenv: memory consolidation has no state folder, so it skips the duplicate \
                 check and a rule can be stored twice. Fix: set HOME, or set LLMENV_STATE_DIR to \
                 a valid absolute path. The cause is in the llmenv log.",
                e,
            );
        })
        .ok();
    let _result = rt
        .block_on(consolidation::run(
            cc,
            &client,
            &project,
            state_dir.as_deref(),
            checkpoint,
        ))
        .map_err(at(RUN_NOTICE))?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_settled_checkpoint_that_stays_is_a_notice() {
        let dir = tempfile::tempdir().unwrap();
        let stuck = dir.path().join("consolidation-3465");
        std::fs::create_dir_all(stuck.join("inner")).unwrap();
        settle(Some(&stuck));
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains("its checkpoint stays"), "{notices}");
    }

    #[test]
    fn run_consolidation_reports_a_missing_config() {
        let dir = tempfile::tempdir().unwrap();
        let err = run_consolidation(&dir.path().join("config.yaml"), None).unwrap_err();
        assert!(!format!("{err:#}").is_empty());
    }

    #[test]
    fn run_consolidation_is_a_no_op_without_enabled_consolidation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "adapter:\n  engine: claude-code\n").unwrap();
        run_consolidation(&path, None).unwrap();
    }

    #[test]
    fn a_run_with_consolidation_off_deletes_its_checkpoint() {
        use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "adapter:\n  engine: claude-code\n").unwrap();
        let cp = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
        let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
        run_consolidation(&path, Some(&file)).unwrap();
        assert!(!file.exists(), "nothing left to do, so the checkpoint goes");
    }

    #[test]
    fn a_failed_run_keeps_its_checkpoint() {
        use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
        let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
        run_consolidation(&dir.path().join("missing.yaml"), Some(&file)).unwrap_err();
        assert!(
            file.exists(),
            "a failure a later run may fix keeps the file"
        );
    }

    /// #3913, #4040: a run stops while another run of the project holds the lock, even with a
    /// checkpoint of its own, and its checkpoint stays for a later session.
    #[test]
    fn a_second_run_of_the_project_stops_and_keeps_its_checkpoint() {
        use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
        use crate::hook_run::job_lock;
        let dir = tempfile::tempdir().unwrap();
        let first = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
        let first = checkpoint::write(dir.path(), &first).unwrap().unwrap();
        let second = Checkpoint::new(JobKind::Consolidation, serde_json::json!({"n": 2}), None);
        let second = checkpoint::write(dir.path(), &second).unwrap().unwrap();
        assert_ne!(first, second);
        let held = job_lock::of_project(
            &first,
            JobKind::Consolidation,
            &std::env::current_dir().unwrap(),
        )
        .unwrap();
        let _holder = job_lock::take(&held, JobKind::Consolidation)
            .unwrap()
            .unwrap();

        // The config is missing, so a run that did not stop would fail.
        run_consolidation(&dir.path().join("missing.yaml"), Some(&second)).unwrap();

        assert!(second.exists(), "a stopped run leaves its checkpoint");
    }

    #[test]
    fn a_run_that_finds_the_lock_free_runs() {
        use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
        let dir = tempfile::tempdir().unwrap();
        let cp = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
        let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
        run_consolidation(&dir.path().join("missing.yaml"), Some(&file)).unwrap_err();
    }

    /// #4699: the job takes the lock of the stored key, as a resume does.
    #[test]
    fn a_job_takes_the_lock_of_its_stored_key() {
        use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
        use crate::hook_run::job_lock;
        let dir = tempfile::tempdir().unwrap();
        let mut cp = Checkpoint::new(JobKind::Consolidation, serde_json::json!({}), None);
        cp.lock_key = Some("a-project-of-another-name".into());
        let file = checkpoint::write(dir.path(), &cp).unwrap().unwrap();
        let lock = job_lock::of_checkpoint(&file, &cp).unwrap();
        let _held = job_lock::take(&lock, JobKind::Consolidation)
            .unwrap()
            .unwrap();
        // A held lock stops the job before it reads the missing config.
        run_consolidation(&dir.path().join("missing.yaml"), Some(&file)).unwrap();
    }

    /// #4217: a config that cannot be read names the config, not the memory server, and the
    /// notice holds no part of the error.
    #[test]
    fn a_config_failure_names_the_config_and_holds_no_error_text() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("no-such-4217.yaml");
        run_consolidation(&missing, None).unwrap_err();
        let notices = crate::agent_notice::current().unwrap_or_default();
        let found = notices
            .lines()
            .find(|line| line.contains("consolidation cannot start"));
        assert!(found.is_some(), "no config notice: {notices}");
        let line = found.unwrap();
        assert!(line.contains("check the config"), "{line}");
        assert!(!line.contains("memory server"), "{line}");
        for part in ["no-such-4217", "No such file", "os error"] {
            assert!(
                !line.contains(part),
                "no part of the error ({part}): {line}"
            );
        }
    }
}
