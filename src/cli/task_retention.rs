//! The task step of `llmenv clean`: abandon stale tasks and finish stale sessions (#4253).

use super::doctor::cache_gc::GcOutput;
use crate::config::Config;
use crate::task::retention::{self, Limits, Stale};

/// Close the stale tasks and sessions, or list them in a dry run. Returns the number of items
/// that could not be read or closed. Nothing is deleted: a task is abandoned and keeps its file.
pub(super) fn sweep(config: &Config, out: GcOutput<'_>) -> usize {
    let state_dir = match crate::paths::state_dir() {
        Ok(dir) => dir,
        Err(e) => return skipped(out, &format!("{e:#}")),
    };
    let tasks = match crate::task::list_tasks_strict(&state_dir) {
        Ok(tasks) => tasks.into_vec(),
        Err(e) => return skipped(out, &format!("{e:#}")),
    };
    let sessions = match crate::task::session::list_sessions_strict(&state_dir) {
        Ok(sessions) => sessions,
        Err(e) => return skipped(out, &format!("{e:#}")),
    };
    let limits = Limits::from_config(&config.cache.task_retention);
    let stale = retention::plan(&tasks, &sessions, &limits, std::time::SystemTime::now());
    if stale.is_empty() {
        return 0;
    }
    if out.dry_run {
        eprintln!("Would close {} stale task item(s):", stale.len());
        print_each(&stale);
        return 0;
    }
    let swept = retention::apply(&state_dir, &stale, &limits, std::time::SystemTime::now());
    eprintln!(
        "{} Closed {} stale task item(s), and kept every task file",
        out.pass, swept.closed
    );
    if swept.skipped > 0 {
        eprintln!(
            "{} {} item(s) changed after the check and were left as they are",
            out.pass, swept.skipped
        );
    }
    for (item, cause) in &swept.failed {
        eprintln!("{} cannot close {item}: {cause}", out.warn);
    }
    swept.failed.len()
}

/// Warn in `llmenv doctor` about the stale tasks and sessions, so the pile shows before it grows
/// (#4253). Prints nothing when none is stale or the store cannot be read, and the cleanup step
/// names a store that cannot be read.
pub(in crate::cli) fn report(config: &Config, state_dir: &std::path::Path, warn: &str) {
    let (tasks, sessions) = match (
        crate::task::list_tasks_strict(state_dir),
        crate::task::session::list_sessions_strict(state_dir),
    ) {
        (Ok(tasks), Ok(sessions)) => (tasks, sessions),
        (Err(e), _) => return unreadable(warn, &format!("{e:#}")),
        (_, Err(e)) => return unreadable(warn, &format!("{e:#}")),
    };
    let limits = Limits::from_config(&config.cache.task_retention);
    let now = std::time::SystemTime::now();
    let stale = retention::plan(&tasks.into_vec(), &sessions, &limits, now);
    if stale.is_empty() {
        return;
    }
    let sessions = stale
        .iter()
        .filter(|s| matches!(s, Stale::Session { .. }))
        .count();
    eprintln!(
        "{warn} {} stale task(s) and {sessions} stale session(s). Fix: run `llmenv clean --dry-run` to list them, then `llmenv clean`",
        stale.len() - sessions
    );
}

/// The doctor report could not read the store, so it says so and does not claim a clean store.
fn unreadable(warn: &str, cause: &str) {
    eprintln!(
        "{warn} cannot check for stale tasks: {cause}. Fix: repair or remove the file that the error names"
    );
}

/// One line for each stale item, with the rule that made it stale.
fn print_each(stale: &[Stale]) {
    for item in stale {
        eprintln!("  {}: {}", item.label(), item.rule());
    }
}

/// The step could not read the store, so it did not run. The message says why.
fn skipped(out: GcOutput<'_>, cause: &str) -> usize {
    eprintln!(
        "{} cleanup of stale tasks skipped: {cause}. Fix: repair or remove the file that the error names",
        out.warn
    );
    1
}
