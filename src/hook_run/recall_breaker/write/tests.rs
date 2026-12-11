//! Tests of the write breaker.

use super::*;
use crate::hook_run::recall_breaker::{FAILURE_THRESHOLD, Skipped, State, load};

async fn timeout_error() -> anyhow::Error {
    timeout_error_for_test().await
}

/// A refused connection from a real request: nothing listens on the port.
async fn refused_error() -> anyhow::Error {
    let port = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    let err = reqwest::get(format!("http://127.0.0.1:{port}/"))
        .await
        .unwrap_err();
    anyhow::Error::new(err).context("POST for icm_memory_store")
}

#[tokio::test]
async fn a_timeout_and_a_refused_connection_are_a_slow_server() {
    assert!(is_server_slow(&timeout_error().await));
    assert!(is_server_slow(&refused_error().await));
}

#[test]
fn a_skipped_call_and_a_plain_error_are_not_a_slow_server() {
    assert!(!is_server_slow(&anyhow::anyhow!(
        "icm_memory_store returned HTTP 400"
    )));
    assert!(!is_server_slow(&Skipped.into()));
}

#[tokio::test]
async fn a_later_run_can_fix_a_slow_server_and_a_skip_but_not_a_plain_error() {
    assert!(is_transient(&timeout_error().await));
    assert!(is_transient(&Skipped.into()));
    assert!(is_transient(
        &anyhow::Error::new(Skipped).context("recording")
    ));
    assert!(!is_transient(&anyhow::anyhow!(
        "icm_memory_store returned HTTP 400"
    )));
}

#[tokio::test]
async fn failed_writes_open_the_breaker_and_the_next_write_is_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(dir.path());
    for _ in 0..FAILURE_THRESHOLD {
        let err = timeout_error().await;
        let result = guard_write(&path, async { Err::<(), _>(err) }).await;
        assert!(result.is_err());
    }
    let mut ran = false;
    let skipped = guard_write(&path, async {
        ran = true;
        Ok(())
    })
    .await;
    assert!(skipped.unwrap_err().is::<Skipped>());
    assert!(!ran, "an open breaker must not run the write");
}

#[tokio::test]
async fn an_error_that_is_not_a_slow_server_leaves_the_breaker_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(dir.path());
    for _ in 0..(FAILURE_THRESHOLD * 2) {
        let result = guard_write(&path, async {
            Err::<(), _>(anyhow::anyhow!("icm_memory_store returned HTTP 400"))
        })
        .await;
        assert!(result.is_err());
    }
    assert_eq!(load(&path, 0).unwrap(), State::default());
}

#[tokio::test]
async fn a_success_closes_a_breaker_that_counted_failures() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(dir.path());
    let err = timeout_error().await;
    guard_write(&path, async { Err::<(), _>(err) })
        .await
        .unwrap_err();
    guard_write(&path, async { Ok(()) }).await.unwrap();
    assert_eq!(load(&path, 0).unwrap(), State::default());
}

// The breaker tells the agent once, on the call that opens it. A single slow call, a success, and
// a call after the trip add no notice.
#[tokio::test]
async fn the_trip_notice_comes_once_on_the_call_that_opens_the_breaker() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(dir.path());
    crate::agent_notice::forget_containing("memory writes are skipped");
    let seen = || {
        crate::agent_notice::current()
            .unwrap_or_default()
            .matches("memory writes are skipped")
            .count()
    };
    guard_write(&path, async { Ok(()) }).await.unwrap();
    assert_eq!(seen(), 0, "a success gives no notice");
    for _ in 0..(FAILURE_THRESHOLD - 1) {
        let err = timeout_error().await;
        guard_write(&path, async { Err::<(), _>(err) })
            .await
            .unwrap_err();
    }
    assert_eq!(seen(), 0, "failures below the threshold give no notice");
    let err = timeout_error().await;
    guard_write(&path, async { Err::<(), _>(err) })
        .await
        .unwrap_err();
    assert_eq!(
        seen(),
        1,
        "the call that opens the breaker gives the notice"
    );
    guard_write(&path, async { Ok(()) }).await.unwrap_err();
    assert_eq!(seen(), 1, "a skipped call adds none");
}

#[test]
fn the_notices_name_the_window_and_the_fix() {
    let trip = trip_notice();
    assert!(
        trip.contains("memory writes are skipped for 300 seconds"),
        "{trip}"
    );
    assert!(trip.contains("llmenv doctor"), "{trip}");
    let problem = problem_notice("was not saved", &anyhow::anyhow!("disk full"));
    assert!(
        problem.contains("write breaker was not saved: disk full"),
        "{problem}"
    );
    assert!(problem.contains("llmenv doctor"), "{problem}");
}

// A state file that cannot be read does not stop the write. The agent hears about it.
#[tokio::test]
async fn an_unreadable_state_file_reports_a_notice_and_the_write_still_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = path_in(dir.path());
    std::fs::write(&path, b"{not json").unwrap();
    crate::agent_notice::forget_containing("write breaker cannot be read");
    let value = guard_write(&path, async { Ok(7) }).await.unwrap();
    assert_eq!(value, 7);
    let notices = crate::agent_notice::current().unwrap_or_default();
    assert!(
        notices.contains("write breaker cannot be read"),
        "{notices}"
    );
}

// #4338: with a proxy variable set, the proxy note turns the send error into a flat message. The
// classifier must still see the timeout under the note, or the breaker never opens.
#[tokio::test]
async fn a_proxy_note_does_not_hide_a_slow_server() {
    let noted = llmenv_mcp::proxy_note::ProxyNoted::new(
        timeout_error().await,
        "HTTPS_PROXY is set, but llmenv sends this request without a proxy",
    );
    let error = anyhow::Error::new(noted);
    assert!(is_server_slow(&error));
    assert!(is_transient(&error));
    let plain = llmenv_mcp::proxy_note::ProxyNoted::new(anyhow::anyhow!("HTTP 400"), "note");
    assert!(!is_server_slow(&anyhow::Error::new(plain)));
}

mod properties {
    use super::*;
    use proptest::prelude::*;

    /// One runtime for a whole property, because a case builds real timeout errors.
    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn layered(mut error: anyhow::Error, layers: usize) -> anyhow::Error {
        for n in 0..layers {
            error = error.context(format!("layer {n}"));
        }
        error
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(12))]

        // The classification must not depend on how many callers added context.
        #[test]
        fn the_classifier_ignores_context_layers(layers in 0usize..6) {
            let rt = runtime();
            let slow = layered(rt.block_on(timeout_error()), layers);
            prop_assert!(is_server_slow(&slow));
            prop_assert!(is_transient(&slow));
            let skipped = layered(Skipped.into(), layers);
            prop_assert!(!is_server_slow(&skipped));
            prop_assert!(is_transient(&skipped));
            let plain = layered(anyhow::anyhow!("HTTP 400"), layers);
            prop_assert!(!is_server_slow(&plain));
            prop_assert!(!is_transient(&plain));
        }

        // Only a success and a slow-server error move the breaker. Replaying the counted outcomes
        // through the pure state machine gives the state that the file holds.
        #[test]
        fn the_breaker_state_is_the_fold_of_the_counted_outcomes(
            outcomes in proptest::collection::vec(0u8..3, 0..6),
        ) {
            let rt = runtime();
            let dir = tempfile::tempdir().unwrap();
            let path = path_in(dir.path());
            let mut model = State::default();
            for outcome in outcomes {
                let result = match outcome {
                    0 => Ok(()),
                    1 => Err(rt.block_on(timeout_error())),
                    _ => Err(anyhow::anyhow!("HTTP 400")),
                };
                let counted = match outcome {
                    0 => Some(true),
                    1 => Some(false),
                    _ => None,
                };
                let now = u64::try_from(crate::hook_run::session_state::unix_now()).unwrap();
                if crate::hook_run::recall_breaker::is_open(&model, now) {
                    break;
                }
                if let Some(ok) = counted {
                    model = crate::hook_run::recall_breaker::after(&model, ok, now);
                }
                let _ = rt.block_on(guard_write(&path, async { result }));
            }
            let now = u64::try_from(crate::hook_run::session_state::unix_now()).unwrap();
            prop_assert_eq!(load(&path, now).unwrap(), model);
        }
    }
}
