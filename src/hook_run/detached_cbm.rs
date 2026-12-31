//! Runs the codebase-memory index as a detached child that observes the indexer's exit status
//! (#2396). The parent (`trigger_codebase_memory_index`) writes a checkpoint and starts this
//! wrapper in place of the indexer, so a failed index leaves the checkpoint for `llmenv doctor`.
//! The wrapper's stderr is the bounded `index.log`, and the indexer inherits it.

use std::path::Path;

use anyhow::Context;

use crate::hook_run::{checkpoint, job_lock};

/// The inputs of one index job: what the wrapper needs to build the indexer command.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct IndexInputs {
    pub(crate) project_root: String,
    pub(crate) index_path: Option<String>,
    /// `CBM_MEM_BUDGET_MB` for the indexer (#2154).
    #[serde(default)]
    pub(crate) mem_budget_mb: Option<u32>,
    /// The file that receives the indexer's JSON result on stdout (#2154).
    #[serde(default)]
    pub(crate) result_path: Option<String>,
}

/// Child entrypoint: read the inputs from `checkpoint_path`, run the indexer, wait for it, and
/// delete the checkpoint when it exits 0. A failure leaves the file and logs at error level.
///
/// Emits a `[LLMENV_DETACHED] cbm-index` trace line with wall time, CPU time,
/// and exit status when `LLMENV_TRACE_TIMING` is set (#3014).
///
/// # Errors
/// The checkpoint cannot be read, the indexer cannot start, or it exits non-zero.
pub fn run_cbm_index(checkpoint_path: &Path) -> anyhow::Result<()> {
    let t0 = std::time::Instant::now();
    let result = crate::path_lookup::resolve_program("codebase-memory-mcp").and_then(|program| {
        run_cbm_index_with(checkpoint_path, |root, index_path, budget| {
            crate::hook_run::index_command(&program, root, index_path, budget)
        })
    });
    crate::trace::emit_detached_trace(&crate::trace::DetachedJob {
        kind: "cbm-index",
        request_id: None,
        started: t0,
        exit: i32::from(result.is_err()),
    });
    result.inspect_err(|e| {
        // The child runs alone, so the notice reaches the agent through the spool (#3398).
        record_failure(e);
    })
}

/// Record the fixed notice for a failed index job.
fn record_failure(error: &anyhow::Error) {
    crate::agent_notice::record_job_notice_with_cause(failure_notice(error), error);
}

/// The fixed notice for a failed index job: the checkpoint, or the indexer (#4233).
fn failure_notice(error: &anyhow::Error) -> &'static str {
    if error.downcast_ref::<StateFault>().is_some() {
        STATE_NOTICE
    } else {
        INDEX_FAILED_NOTICE
    }
}

/// Marks an error of the lock or the checkpoint file in the state folder, so the notice names the
/// state folder and not the indexer (#4233).
#[derive(Debug)]
struct StateFault;

impl std::fmt::Display for StateFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the lock or checkpoint of the index job is not usable")
    }
}

/// The notice for an index job whose lock or checkpoint cannot be used. The cause is in the log
/// only.
const STATE_NOTICE: &str = "llmenv: the code index job cannot use its lock or checkpoint file, so \
     it did not run. Fix: run `llmenv doctor` to check the state folder. The cause is in the \
     llmenv log.";

/// The notice for an indexer that did not start or did not succeed (#4233).
const INDEX_FAILED_NOTICE: &str = "llmenv: the code index job failed. Fix: run `llmenv doctor` to \
     check codebase-memory-mcp. The cause is in the llmenv log.";

/// The notice `text` with the file it is about. A path is not error text, so it is safe in a
/// spooled notice.
fn at(text: &str, file: &Path) -> String {
    format!("{text} The file is {}.", file.display())
}

/// The notice for an index result file that cannot be created (#4233).
const RESULT_CREATE_NOTICE: &str = "llmenv: cannot create the index result file, so doctor cannot \
     report the result. Fix: check that the state folder is writable. The cause is in the llmenv \
     log.";

/// The notice for an index result that cannot be saved (#4233).
const RESULT_SAVE_NOTICE: &str = "llmenv: cannot save the index result, so doctor shows an older \
     result. Fix: check that the state folder is writable. The cause is in the llmenv log.";

/// The notice for a pending index result that cannot be removed (#4233).
const RESULT_STALE_NOTICE: &str = "llmenv: cannot remove a stale pending index result. Fix: run \
     `llmenv clean` to remove it.";

/// [`run_cbm_index`] with the command builder injected, so a test can run a stub indexer.
fn run_cbm_index_with(
    checkpoint_path: &Path,
    build: impl FnOnce(&Path, Option<&str>, Option<u32>) -> std::process::Command,
) -> anyhow::Result<()> {
    // The lock comes first, so a job never starts from the checkpoint of a job that ended while
    // it waited. A second job of the same project stops here, and the first job settles the
    // checkpoint.
    let Some(_lock) = job_lock::take_unfinished(checkpoint_path, checkpoint::JobKind::CbmIndex)
        .map_err(|e| e.context(StateFault))?
    else {
        return Ok(());
    };
    let loaded = checkpoint::load(checkpoint_path).map_err(|e| e.context(StateFault))?;
    let inputs: IndexInputs = serde_json::from_value(loaded.inputs)
        .context("the checkpoint holds no project root for the indexer")
        .map_err(|e| e.context(StateFault))?;
    let mut cmd = build(
        Path::new(&inputs.project_root),
        inputs.index_path.as_deref(),
        inputs.mem_budget_mb,
    );
    // The parent points this process's stderr at the index log; the indexer shares it.
    cmd.stderr(std::process::Stdio::inherit());
    // The indexer writes its result to a file of its own, which replaces the last result when the
    // indexer exits. A run that is killed, or that cannot start, leaves the last result alone, and
    // two runs never write to one file.
    let pending = inputs.result_path.as_deref().and_then(|final_path| {
        let pending = pending_result_path(Path::new(final_path));
        match crate::hook_run::create_result_file(&pending) {
            Ok(file) => {
                cmd.stdout(std::process::Stdio::from(file));
                Some((pending, final_path.to_string()))
            }
            Err(e) => {
                tracing::error!(file = %pending.display(), "cannot create the index result file");
                crate::agent_notice::record_fixed_with_cause(
                    &at(RESULT_CREATE_NOTICE, &pending),
                    &e,
                );
                None
            }
        }
    });
    let status = cmd.status();
    if let Some((pending, final_path)) = &pending {
        publish_result(pending, Path::new(final_path), status.is_ok());
    }
    let status = status.context("cannot start codebase-memory-mcp")?;
    anyhow::ensure!(status.success(), "codebase-memory-mcp exited with {status}");
    // The index is built, so a checkpoint that stays is a notice, not a failed job (#3465).
    checkpoint::finish(Some(checkpoint_path));
    Ok(())
}

/// The file one run writes before it replaces the result: unique to this process.
fn pending_result_path(result: &Path) -> std::path::PathBuf {
    let name = result.file_name().unwrap_or_default().to_string_lossy();
    result.with_file_name(format!("{name}.{}.pending", std::process::id()))
}

/// Move the pending result over the last result when the indexer ran (`started`), and remove it
/// when the indexer never started.
fn publish_result(pending: &Path, result: &Path, started: bool) {
    if started {
        if let Err(e) = std::fs::rename(pending, result) {
            tracing::error!(file = %result.display(), "cannot save the index result");
            crate::agent_notice::record_fixed_with_cause(&at(RESULT_SAVE_NOTICE, result), &e);
        }
    } else {
        match std::fs::remove_file(pending) {
            Ok(()) => {}
            // A pending file that is already gone needs no removal (#3386).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracing::debug!(path = %pending.display(), "pending index result already gone");
            }
            Err(e) => {
                tracing::error!(file = %pending.display(), "cannot remove a pending index result");
                crate::agent_notice::record_fixed_with_cause(&at(RESULT_STALE_NOTICE, pending), &e);
            }
        }
    }
}

#[cfg(test)]
mod tests;
