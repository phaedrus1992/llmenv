//! `llmenv memory prune`: deletes old memories that nobody uses (#3420).
//!
//! A record is deleted only when its importance is low or medium, it was last written before the
//! `prune_after` age, its ICM weight is below the unused limit, and its topic is not shared by
//! other projects. Prune writes the records to a backup file before the first delete.
//!
//! An ICM record has no memory type, so the per-type durations of `memory.retention` cannot be
//! applied. When `retention` is set, prune refuses to run (#2386).

use std::path::{Path, PathBuf};

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::backup::Backup;
use crate::memory::recall_json::RecallRecord;
use crate::memory::scope::MemoryScope;
use crate::memory::{read, topics};

mod report;
mod rule;
use rule::{Rule, Verdict};

/// Which records a prune pass reads, and whether it deletes them.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PruneMode {
    pub dry_run: bool,
    pub all_projects: bool,
}

/// A record that prune deletes.
#[derive(Debug, Clone, PartialEq)]
struct Expired {
    record: RecallRecord,
    days: i64,
}

/// The counts of one prune pass.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PruneResult {
    /// Records that the pass read.
    pub(crate) total: usize,
    /// Topics that other projects use. The pass does not read them.
    protected_topics: usize,
    important: usize,
    young: usize,
    used: usize,
    unknown: usize,
    no_data: usize,
    /// Records that the pass deletes, or would delete in a dry run.
    expired: Vec<Expired>,
    /// Records that ICM deleted.
    pub(crate) forgotten: usize,
    dry_run: bool,
    /// How many records the recall left out, as a sentence.
    unread_note: Option<String>,
    backup: Option<PathBuf>,
}

/// The input of one pass, with every setting resolved.
struct Pass<'a> {
    /// The project name, or empty for every project.
    project: &'a str,
    global_topics: &'a [String],
    rule: Rule,
    dry_run: bool,
    state_dir: &'a Path,
}

/// Refuse to prune when the memory entry sets `retention`.
fn ensure_retention_unset(entry: Option<&crate::config::Memory>) -> anyhow::Result<()> {
    anyhow::ensure!(
        entry.is_none_or(|m| m.retention.is_none()),
        "memory prune cannot apply `memory.retention`: an ICM record has no memory type. Nothing \
         was deleted. Fix: remove `retention` from the config, and set `prune_after` to the age \
         for each importance, such as `prune_after: {{ low: 30d, medium: 90d }}`"
    );
    Ok(())
}

/// The project whose memories the pass reads. An empty name means every project, so a folder with
/// no usable project name is an error.
fn pass_project(mode: PruneMode, cwd: &Path) -> anyhow::Result<String> {
    if mode.all_projects {
        return Ok(String::new());
    }
    let project = super::project::session_project(cwd)?;
    anyhow::ensure!(
        project.chars().any(char::is_alphanumeric),
        "memory prune cannot use the project name {project:?} of this folder. Nothing was deleted. \
         Fix: run it inside a project folder, or give --all-projects"
    );
    Ok(project)
}

/// Run the prune command, and print its summary.
///
/// # Errors
/// The config cannot be read, or the pass fails.
#[expect(
    clippy::print_stdout,
    reason = "the summary is the output of the prune command"
)]
pub(crate) fn run(mode: PruneMode) -> anyhow::Result<PruneResult> {
    let scope = MemoryScope::load()?;
    let result = run_with(
        &scope.config,
        &scope.config_dir,
        &scope.active,
        &scope.memory,
        mode,
    )?;
    println!("{}", report::text(&result));
    Ok(result)
}

/// [`run`] for scopes and memory entries that the caller already resolved, so the caller's
/// `auto_prune` check and the pruned backend come from the same entry (#2947). It prints
/// nothing to stdout: `llmenv export` runs it, and the shell evaluates that stdout.
///
/// # Errors
/// The active entry sets `retention`, the memory server cannot be reached, a read fails, or the
/// backup cannot be written.
pub(super) fn run_with(
    config: &crate::config::Config,
    config_dir: &Path,
    active: &crate::scope::ActiveScopes,
    memory: &[crate::config::Memory],
    mode: PruneMode,
) -> anyhow::Result<PruneResult> {
    let entry = super::auto_prune::single_active(memory, &active.tags);
    ensure_retention_unset(entry)?;
    let ages = entry
        .and_then(|m| m.prune_after.clone())
        .unwrap_or_default()
        .ages()?;
    let client = super::client_for(config, config_dir, active)?;
    let cwd = std::env::current_dir().map_err(|e| {
        anyhow::anyhow!("cannot read the working directory to name the project: {e}")
    })?;
    let project = pass_project(mode, &cwd)?;
    let state_dir = crate::paths::state_dir()?;
    let pass = Pass {
        project: &project,
        global_topics: entry.map_or(&[], |m| m.global_topics.as_slice()),
        rule: Rule {
            ages,
            now: jiff::Timestamp::now(),
        },
        dry_run: mode.dry_run,
        state_dir: &state_dir,
    };
    super::blocking(|| prune(&client, &pass))
}

/// Read the topics of the pass, judge each record, and delete the expired ones.
async fn prune(client: &McpHttpClient, pass: &Pass<'_>) -> anyhow::Result<PruneResult> {
    let (protected, own): (Vec<_>, Vec<_>) = read::list_topics(client)
        .await?
        .into_iter()
        .filter(|t| topics::in_project(&t.name, pass.project))
        .partition(|t| topics::is_protected(&t.name, pass.global_topics));
    let read = read::read_topics(client, &own).await.map_err(|e| {
        anyhow::anyhow!("memory prune cannot read a topic: {e:#}. Nothing was deleted.")
    })?;
    let mut result = PruneResult {
        total: read.records.len(),
        protected_topics: protected.len(),
        dry_run: pass.dry_run,
        unread_note: read.unread_note(),
        ..PruneResult::default()
    };
    for record in read.records {
        match pass.rule.judge(&record) {
            Verdict::Important => result.important += 1,
            Verdict::Young => result.young += 1,
            Verdict::Used => result.used += 1,
            Verdict::UnknownImportance => result.unknown += 1,
            Verdict::NoData => result.no_data += 1,
            Verdict::Expired { days } => result.expired.push(Expired { record, days }),
        }
    }
    if !pass.dry_run && !result.expired.is_empty() {
        let records = result.expired.iter().map(|e| e.record.clone()).collect();
        result.backup = Some(Backup::new(records, Vec::new()).write(pass.state_dir, "prune")?);
        result.forgotten = forget_all(client, &result.expired).await;
    }
    Ok(result)
}

/// Delete each record, and give the count that ICM deleted. A failed delete is printed to stderr
/// and the rest still run.
#[expect(
    clippy::print_stderr,
    reason = "stdout belongs to the shell in an export"
)]
async fn forget_all(client: &McpHttpClient, expired: &[Expired]) -> usize {
    let mut forgotten = 0;
    for Expired { record, .. } in expired {
        let args = serde_json::json!({ "id": record.id });
        match client.call_tool("icm_memory_forget", args).await {
            Ok(_) => forgotten += 1,
            Err(e) => eprintln!(
                "  Cannot delete memory {}: {e:#}",
                crate::util::strip_unsafe_chars(&record.id)
            ),
        }
    }
    forgotten
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
