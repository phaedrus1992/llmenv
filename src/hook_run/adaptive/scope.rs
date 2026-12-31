//! The scope set of the adaptive recall: the scope-tagged recalls that run until the output
//! budget is full.

use crate::hook_run::action::{Action, Recalled};
use crate::hook_run::adaptive::AdaptiveCtx;
use crate::hook_run::adaptive::outcome::Outcome;
use crate::hook_run::recall::RecallBudget;
use crate::hook_run::recall_deadline::{Cut, Deadline};

/// The notice for scope recalls that the output budget cut off, or `None` when none were cut
/// (#2766). The recalls are unknown to the agent, not empty, so the notice says so.
pub(super) fn scope_cut_notice(skipped: usize) -> Option<String> {
    (skipped > 0).then(|| {
        format!(
            "llmenv: {skipped} recall action(s) were skipped because the output budget was full. \
             Those recalls are unknown, not empty. Fix: store shorter memories, so more recalls \
             fit the budget."
        )
    })
}

/// What each scope query of one run gave, keyed by the query. A query that did not run
/// because the output budget was full is in neither list.
#[derive(Debug, Default)]
pub(super) struct ScopeAnswers {
    pub(super) answered: Vec<(String, Vec<Recalled>)>,
    pub(super) missed: Vec<String>,
}

/// The key of one scope query in the saved copy (#4593).
pub(super) fn query_key(action: &Action) -> String {
    format!("{action:?}")
}

/// Run the scope recalls into `budget`, one after another, until it is full.
pub(super) async fn run_scope(
    ctx: &AdaptiveCtx<'_>,
    scope: Vec<Action>,
    budget: &mut RecallBudget,
) -> (Outcome, Option<String>, ScopeAnswers) {
    // The client holds the deadline, so the breaker counts a call that the budget cuts off.
    let deadline = ctx.client.recall_deadline();
    let mut outcome = Outcome::default();
    let mut actions = scope.into_iter();
    let mut cut = false;
    let mut answers = ScopeAnswers::default();
    // A refused or timed-out server would stall each remaining tag for one HOOK_TIMEOUT, so the
    // first failure ends the fallback for this turn (#2897).
    while !budget.is_full() && outcome.failed == 0 && !deadline.is_some_and(Deadline::has_passed) {
        let Some(action) = actions.next() else {
            break;
        };
        let key = query_key(&action);
        let (calls, failed) = (outcome.calls, outcome.failed);
        match action.run(ctx.client, "", "").await {
            // A call the budget cut off is not a server failure. The log names the budget.
            Err(e) if e.is::<Cut>() => {
                outcome.push(Some(Err(e)));
                cut = true;
                answers.missed.push(key);
                break;
            }
            result => outcome.push(Some(result)),
        }
        // A skipped call counts as no call, so it is missed like a failed one.
        if outcome.calls > calls && outcome.failed == failed {
            answers.answered.push((key, outcome.records.clone()));
        } else {
            answers.missed.push(key);
        }
        budget.add_records(std::mem::take(&mut outcome.records));
    }
    let stopped = cut || outcome.failed > 0 || deadline.is_some_and(Deadline::has_passed);
    let unrun: Vec<Action> = actions.collect();
    if stopped && !budget.is_full() {
        answers.missed.extend(unrun.iter().map(query_key));
    }
    // A deadline that passed before the first call also leaves recalls unrun, and the budget
    // is the reason, so the notice names it.
    let budget_cut = deadline.filter(|d| cut || (d.has_passed() && !unrun.is_empty()));
    // A cut scope set is unknown, not empty, so it is not complete and is not marked as sent.
    outcome.cut |= budget_cut.is_some();
    let notice = budget_cut
        .map(Deadline::cut_notice)
        .or_else(|| unrun_notice(unrun.len(), outcome.failed > 0, budget.is_full()));
    (outcome, notice, answers)
}

/// The notice for scope recalls that did not run, or `None` when none were skipped. A stop after
/// a failure is not retried this epoch, so the agent must hear about it (#2897). A cut by the
/// output budget has its own notice (#2766).
pub(super) fn unrun_notice(unrun: usize, failed: bool, budget_full: bool) -> Option<String> {
    if unrun == 0 {
        return None;
    }
    if budget_full {
        return scope_cut_notice(unrun);
    }
    failed.then(|| {
        format!(
            "llmenv: {unrun} scope recall action(s) did not run after a memory recall failed. \
             Fix: run `llmenv doctor` to check the memory server."
        )
    })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
