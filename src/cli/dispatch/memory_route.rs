//! The routing of the `llmenv memory` subcommands (#4060).
//!
//! The actions are passed in as functions, so a test checks which action each command runs
//! and with which argument, with no memory server and no state folder.

use crate::cli::MemoryCommand;
use crate::memory::consolidate::ConsolidateArgs;
use crate::memory::prune::PruneMode;

/// The actions that the memory subcommands run.
pub(super) struct MemoryActions {
    stats: fn() -> anyhow::Result<()>,
    list: fn() -> anyhow::Result<()>,
    diff: fn() -> anyhow::Result<()>,
    prune: fn(PruneMode) -> anyhow::Result<()>,
    consolidate: fn(&ConsolidateArgs) -> anyhow::Result<()>,
}

/// The actions of the real memory commands.
pub(super) const REAL: MemoryActions = MemoryActions {
    stats: crate::memory::stats,
    list: crate::memory::list,
    diff: crate::memory::diff,
    prune: crate::memory::prune,
    consolidate: crate::memory::consolidate::run,
};

/// Run the action that `command` names, and return its result as it is.
pub(super) fn route(command: MemoryCommand, actions: &MemoryActions) -> anyhow::Result<()> {
    match command {
        MemoryCommand::Stats => (actions.stats)(),
        MemoryCommand::List => (actions.list)(),
        MemoryCommand::Diff => (actions.diff)(),
        MemoryCommand::Prune {
            dry_run,
            all_projects,
        } => (actions.prune)(PruneMode {
            dry_run,
            all_projects,
            time_limit: None,
        }),
        MemoryCommand::Consolidate(args) => (actions.consolidate)(&args),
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

    /// Hold the turn of this test, with an empty call list.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        let guard = ONE_AT_A_TIME
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        taken();
        guard
    }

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
            prune: |mode| {
                note(&format!("prune {} {}", mode.dry_run, mode.all_projects));
                Ok(())
            },
            consolidate: |args| {
                note(&format!("consolidate {:?}", args.topic));
                Ok(())
            },
        }
    }

    /// Each command runs its own action, and no other.
    #[test]
    fn each_command_runs_only_its_own_action() {
        let _one = serial();
        let actions = fake();
        route(MemoryCommand::Stats, &actions).expect("stats");
        assert_eq!(taken(), ["stats"]);
        route(MemoryCommand::List, &actions).expect("list");
        assert_eq!(taken(), ["list"]);
        let _ = route(MemoryCommand::Diff, &actions);
        assert_eq!(taken(), ["diff"]);
        let args = ConsolidateArgs {
            topic: Some("t".into()),
            apply: false,
            yes: false,
            chunk_size: 20,
            restore: None,
            other_server: false,
        };
        route(MemoryCommand::Consolidate(args), &actions).expect("consolidate");
        assert_eq!(taken(), ["consolidate Some(\"t\")"]);
    }

    /// Each flag reaches the prune action in both states.
    #[test]
    fn prune_gets_its_flags_as_given() {
        let _one = serial();
        let actions = fake();
        for (dry_run, all_projects) in [(true, false), (false, true)] {
            let command = MemoryCommand::Prune {
                dry_run,
                all_projects,
            };
            route(command, &actions).expect("prune");
        }
        assert_eq!(taken(), ["prune true false", "prune false true"]);
    }

    /// An action error comes back unchanged, so the command exits with its message.
    #[test]
    fn an_action_error_is_returned_to_the_caller() {
        let _one = serial();
        let err = route(MemoryCommand::Diff, &fake()).expect_err("diff fails");
        assert_eq!(err.to_string(), "diff failed");
        taken();
    }
}
