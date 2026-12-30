//! The time budget for the recall calls of one hook run (#3899, #4023).
//!
//! Each recall call waited out its own timeout, so one hook run could take over a minute when
//! the memory server was slow. The budget bounds the whole recall chain. A call that misses the
//! deadline is dropped, and the agent hears about it.

use std::future::Future;
use std::time::Duration;

use tokio::time::Instant;

mod cut;

pub(crate) use cut::Cut;

/// The budget of a session start. A healthy local server answers in milliseconds, so a few
/// seconds covers a slow server. A config key can change it.
const DEFAULT_SESSION_START_BUDGET: Duration = Duration::from_secs(5);

/// The budget of a prompt and of a subagent start. The agent waits for these hooks, so the bound is
/// shorter than the session start one. A config key can change it.
const DEFAULT_WAITING_BUDGET: Duration = Duration::from_secs(3);

/// A hook flow that bounds the wall time of its recall calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    Session,
    Turn,
    Subagent,
}

impl Flow {
    fn name(self) -> &'static str {
        match self {
            Self::Session => "session start",
            Self::Turn => "turn start",
            Self::Subagent => "subagent start",
        }
    }

    /// The budget of the flow when no config key sets it.
    fn default_budget(self) -> Duration {
        match self {
            Self::Session => DEFAULT_SESSION_START_BUDGET,
            Self::Turn | Self::Subagent => DEFAULT_WAITING_BUDGET,
        }
    }
}

/// The instant when the budget of a flow runs out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Deadline {
    at: Instant,
    flow: Flow,
    budget: Duration,
    /// The timeout of one recall call, when a config key sets the budget.
    call_timeout: Option<Duration>,
}

impl Deadline {
    /// The deadline for a session start that begins now. `secs` is the configured budget.
    pub(crate) fn session_start(secs: Option<u32>) -> Self {
        Self::new(Flow::Session, secs)
    }

    /// The deadline for a prompt that begins now.
    pub(crate) fn turn_start(secs: Option<u32>) -> Self {
        Self::new(Flow::Turn, secs)
    }

    /// The deadline for a subagent start that begins now.
    pub(crate) fn subagent_start(secs: Option<u32>) -> Self {
        Self::new(Flow::Subagent, secs)
    }

    fn new(flow: Flow, secs: Option<u32>) -> Self {
        let configured = secs.map(|secs| Duration::from_secs(secs.into()));
        let budget = configured.unwrap_or_else(|| flow.default_budget());
        Self {
            at: Instant::now() + budget,
            flow,
            budget,
            // A larger budget does not help a slow server while each call still ends at the
            // default timeout.
            call_timeout: configured.map(|budget| (budget / 2).max(super::HOOK_TIMEOUT)),
        }
    }

    /// The timeout of one recall call, when it differs from the client timeout.
    pub(crate) fn call_timeout(self) -> Option<Duration> {
        self.call_timeout
    }

    /// True once the deadline has passed.
    pub(crate) fn has_passed(self) -> bool {
        Instant::now() >= self.at
    }

    /// The cut error when the deadline passed before the call began. Such a call never
    /// reaches the server, so it says nothing about the server.
    pub(crate) fn expired_cut(self) -> Option<Cut> {
        self.has_passed().then(|| self.cut())
    }

    /// The notice for a recall that the budget cut off.
    pub(crate) fn cut_notice(self) -> String {
        self.cut().notice()
    }

    /// A session start deadline that runs out after `wait`, for tests that need a short budget.
    #[cfg(test)]
    pub(crate) fn expiring_in(wait: Duration) -> Self {
        Self {
            at: Instant::now() + wait,
            flow: Flow::Session,
            budget: Flow::Session.default_budget(),
            call_timeout: None,
        }
    }

    /// The error of a call that this deadline cut off.
    #[cfg(test)]
    pub(crate) fn cut_error(self) -> Cut {
        self.cut()
    }

    fn cut(self) -> Cut {
        Cut::new(self.flow.name(), self.budget.as_secs())
    }
}

/// Runs `call` until `deadline`. With no deadline, `call` runs unbounded. A call that misses the
/// deadline is dropped, and it fails with `Cut`.
pub(crate) async fn within<T>(
    deadline: Option<Deadline>,
    call: impl Future<Output = anyhow::Result<T>>,
) -> anyhow::Result<T> {
    let Some(deadline) = deadline else {
        return call.await;
    };
    match tokio::time::timeout_at(deadline.at, call).await {
        Ok(result) => result,
        Err(_) => Err(deadline.cut().into()),
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[tokio::test]
    async fn a_call_that_misses_the_deadline_fails_with_the_budget_error() -> anyhow::Result<()> {
        let deadline = Deadline {
            at: Instant::now() + Duration::from_millis(20),
            flow: Flow::Session,
            budget: Flow::Session.default_budget(),
            call_timeout: None,
        };
        let slow = async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            Ok::<_, anyhow::Error>(1)
        };
        let err = within(Some(deadline), slow)
            .await
            .err()
            .ok_or_else(|| anyhow::anyhow!("a call past the deadline must fail"))?;
        assert_eq!(
            err.to_string(),
            "the session start recall budget of 5 s ran out"
        );
        assert!(err.is::<Cut>());
        Ok(())
    }

    #[tokio::test]
    async fn a_call_that_finishes_in_time_keeps_its_value() -> anyhow::Result<()> {
        let value = within(Some(Deadline::turn_start(None)), async {
            Ok::<_, anyhow::Error>(7)
        })
        .await?;
        assert_eq!(value, 7);
        Ok(())
    }

    proptest::proptest! {
        /// A call that finishes inside the budget gives its own result, value or error, with or
        /// without a deadline.
        #[test]
        fn a_fast_call_result_passes_through_unchanged(ok in any::<bool>(), n in any::<i32>()) {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let call = || async move {
                if ok { Ok(n) } else { Err(anyhow::anyhow!("failed {n}")) }
            };
            let bounded = runtime.block_on(within(Some(Deadline::turn_start(None)), call()));
            let unbounded = runtime.block_on(within(None, call()));
            for result in [bounded, unbounded] {
                match (ok, result) {
                    (true, Ok(got)) => proptest::prop_assert_eq!(got, n),
                    (false, Err(e)) => proptest::prop_assert_eq!(e.to_string(), format!("failed {n}")),
                    (_, other) => proptest::prop_assert!(false, "unexpected result {other:?}"),
                }
            }
        }
    }

    #[tokio::test]
    async fn no_deadline_runs_the_call_unbounded() -> anyhow::Result<()> {
        let value = within(None, async { Ok::<_, anyhow::Error>("done") }).await?;
        assert_eq!(value, "done");
        Ok(())
    }

    #[test]
    fn each_flow_names_its_own_budget_in_the_notice() {
        let start = Deadline::session_start(None).cut_notice();
        assert!(
            start.contains("session start recall budget of 5 s"),
            "{start}"
        );
        let turn = Deadline::turn_start(None).cut_notice();
        assert!(turn.contains("turn start recall budget of 3 s"), "{turn}");
        assert!(turn.contains("llmenv doctor"), "{turn}");
    }

    #[tokio::test]
    async fn a_call_is_cut_at_a_configured_budget() {
        let slow = || async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok::<_, anyhow::Error>(())
        };
        let error = within(Some(Deadline::turn_start(Some(1))), slow())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("budget of 1 s"), "{error}");
    }

    #[test]
    fn the_fanout_cutoff_is_half_of_the_turn_budget() {
        use super::super::adaptive::{WAVE2_CUTOFF, wave2_cutoff};
        assert_eq!(wave2_cutoff(Some(10)), Duration::from_secs(5));
        assert_eq!(wave2_cutoff(None), WAVE2_CUTOFF);
        assert_eq!(wave2_cutoff(Some(3)), WAVE2_CUTOFF);
    }

    #[test]
    fn a_configured_budget_sets_the_notice_and_the_call_timeout() {
        let turn = Deadline::turn_start(Some(12));
        assert!(turn.cut_notice().contains("budget of 12 s"));
        assert_eq!(turn.call_timeout(), Some(Duration::from_secs(6)));
        // A small budget keeps the default timeout of a call.
        let small = Deadline::session_start(Some(1));
        assert_eq!(small.call_timeout(), Some(super::super::HOOK_TIMEOUT));
        assert_eq!(Deadline::turn_start(None).call_timeout(), None);
    }

    #[test]
    fn the_subagent_start_notice_names_its_own_budget() {
        let text = Deadline::subagent_start(None).cut_notice();
        assert!(
            text.contains("subagent start recall budget of 3 s"),
            "{text}"
        );
    }

    #[test]
    fn a_deadline_in_the_past_has_passed_and_a_new_one_has_not() {
        assert!(!Deadline::turn_start(None).has_passed());
        let Some(earlier) = Instant::now().checked_sub(Duration::from_secs(1)) else {
            return;
        };
        let past = Deadline {
            at: earlier,
            flow: Flow::Turn,
            budget: Flow::Turn.default_budget(),
            call_timeout: None,
        };
        assert!(past.has_passed());
    }
}
