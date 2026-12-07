//! The routing of the `llmenv memory` subcommands (#4060).
//!
//! The four actions are passed in as functions, so a test checks which action each command runs
//! and with which argument, with no memory server and no state folder.

use crate::cli::MemoryCommand;

/// The actions that the memory subcommands run.
pub(super) struct MemoryActions {
    pub(super) stats: fn() -> anyhow::Result<()>,
    pub(super) list: fn() -> anyhow::Result<()>,
    pub(super) diff: fn() -> anyhow::Result<()>,
    pub(super) prune: fn(bool) -> anyhow::Result<()>,
}

/// The actions of the real memory commands.
pub(super) const REAL: MemoryActions = MemoryActions {
    stats: crate::memory::stats,
    list: crate::memory::list,
    diff: crate::memory::diff,
    prune: crate::memory::prune,
};

/// Run the action that `command` names, and return its result as it is.
pub(super) fn route(command: MemoryCommand, actions: &MemoryActions) -> anyhow::Result<()> {
    match command {
        MemoryCommand::Stats => (actions.stats)(),
        MemoryCommand::List => (actions.list)(),
        MemoryCommand::Diff => (actions.diff)(),
        MemoryCommand::Prune { dry_run } => (actions.prune)(dry_run),
    }
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// The calls of the fake actions, in order. A test holds the lock for its whole run, so two
    /// tests of this module never mix their calls.
    static CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn note(call: &str) {
        CALLS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(call.to_string());
    }

    fn taken() -> Vec<String> {
        std::mem::take(
            &mut *CALLS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn fake() -> MemoryActions {
        MemoryActions {
            stats: || {
                note("stats");
                Ok(())
            },
            list: || {
                note("list");
                Ok(())
            },
            diff: || {
                note("diff");
                Err(anyhow::anyhow!("diff failed"))
            },
            prune: |dry_run| {
                note(&format!("prune dry_run={dry_run}"));
                Ok(())
            },
        }
    }

    /// Each command runs its own action, and no other.
    #[test]
    fn each_command_runs_only_its_own_action() {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        taken();
        let actions = fake();
        route(MemoryCommand::Stats, &actions).expect("stats");
        assert_eq!(taken(), ["stats"]);
        route(MemoryCommand::List, &actions).expect("list");
        assert_eq!(taken(), ["list"]);
        let _ = route(MemoryCommand::Diff, &actions);
        assert_eq!(taken(), ["diff"]);
    }

    /// The `--dry-run` flag reaches the prune action in both states.
    #[test]
    fn prune_gets_the_dry_run_flag_as_given() {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        taken();
        let actions = fake();
        route(MemoryCommand::Prune { dry_run: true }, &actions).expect("dry run");
        route(MemoryCommand::Prune { dry_run: false }, &actions).expect("prune");
        assert_eq!(taken(), ["prune dry_run=true", "prune dry_run=false"]);
    }

    /// An action error comes back unchanged, so the command exits with its message.
    #[test]
    fn an_action_error_is_returned_to_the_caller() {
        let _one = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        taken();
        let err = route(MemoryCommand::Diff, &fake()).expect_err("diff fails");
        assert_eq!(err.to_string(), "diff failed");
        taken();
    }
}
