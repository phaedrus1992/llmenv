//! What a set of recall calls returned, and how many failed (#2897).

use crate::hook_run::action::{Recalled, Reply};
use crate::hook_run::recall_breaker;
use crate::hook_run::recall_deadline::Cut;

/// What a set of recall calls returned.
#[derive(Debug, Default)]
pub(super) struct Outcome {
    pub(super) records: Vec<Recalled>,
    pub(super) calls: usize,
    pub(super) failed: usize,
    /// A call was cut off by the time budget. The server did not fail, and the answer is unknown.
    pub(super) cut: bool,
    /// The open breaker skipped a call, so its answer is unknown.
    pub(super) skipped: bool,
    /// The server was so slow that the second wave of recalls did not run.
    pub(super) slow: bool,
    /// The first error of a failed call.
    pub(super) cause: Option<String>,
}

impl Outcome {
    /// Record one call. `None` means no call ran, so nothing is counted.
    pub(super) fn push(&mut self, result: Option<anyhow::Result<Reply>>) {
        let Some(result) = result else {
            return;
        };
        // A call the open breaker skipped never ran, so it is neither a success nor a failure.
        if matches!(&result, Err(e) if e.is::<recall_breaker::Skipped>()) {
            self.skipped = true;
            return;
        }
        // A call that the time budget cut off is neither a success nor a failure of the server,
        // and the agent can do nothing about one slow turn (#4648).
        if let Err(e) = &result
            && let Some(cut) = e.downcast_ref::<Cut>()
        {
            self.cut = true;
            tracing::warn!("{}", cut.notice());
            return;
        }
        self.calls += 1;
        match result.and_then(Reply::into_records) {
            Ok(records) => self.records.extend(records),
            Err(e) => {
                self.failed += 1;
                tracing::error!("adaptive recall call failed, its records are skipped: {e:#}");
                self.cause.get_or_insert_with(|| format!("{e:#}"));
            }
        }
    }

    pub(super) fn merge(&mut self, other: Outcome) {
        self.records.extend(other.records);
        self.calls += other.calls;
        self.failed += other.failed;
        self.cut |= other.cut;
        self.skipped |= other.skipped;
        self.slow |= other.slow;
        self.cause = self.cause.take().or(other.cause);
    }

    /// Every call answered: none failed, and neither the budget nor the breaker stopped one.
    pub(super) fn complete(&self) -> bool {
        self.failed == 0 && !self.cut && !self.skipped
    }

    /// The records as text, one per line.
    #[cfg(test)]
    pub(super) fn text(&self) -> String {
        self.records
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(super) fn all_failed(&self) -> bool {
        self.calls > 0 && self.failed == self.calls
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_call_is_neither_a_failure_nor_a_record_and_the_set_is_not_complete() {
        let cut: anyhow::Result<Reply> =
            Err(crate::hook_run::recall_deadline::Deadline::turn_start(None)
                .cut_error()
                .into());
        let mut out = Outcome::default();
        out.push(Some(cut));
        assert_eq!((out.calls, out.failed), (0, 0));
        assert!(out.records.is_empty() && out.cut && !out.complete());
        assert!(!out.all_failed());
        let text = crate::agent_notice::current().unwrap_or_default();
        // #4648: one slow turn is for the log only.
        assert!(!text.contains("recall budget"), "{text}");
        assert!(Outcome::default().complete());
    }

    #[test]
    fn merging_keeps_the_skipped_and_slow_marks() {
        let mut total = Outcome::default();
        total.merge(Outcome {
            skipped: true,
            slow: true,
            ..Outcome::default()
        });
        assert!(total.skipped && total.slow);
    }

    #[test]
    fn merging_a_cut_set_marks_the_total_as_cut() {
        let mut total = Outcome::default();
        total.merge(Outcome {
            cut: true,
            ..Outcome::default()
        });
        assert!(total.cut && !total.complete());
        total.merge(Outcome::default());
        assert!(total.cut, "a later complete set does not clear the cut");
    }

    #[test]
    fn a_skipped_call_is_neither_a_failure_nor_a_record() {
        let skipped: anyhow::Result<Reply> = Err(recall_breaker::Skipped.into());
        let mut out = Outcome::default();
        out.push(Some(skipped));
        assert_eq!((out.calls, out.failed), (0, 0));
        assert!(out.records.is_empty());
        assert!(!out.all_failed());
    }
}
