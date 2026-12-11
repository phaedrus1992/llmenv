//! Tests of the recall circuit breaker, split from `recall_breaker.rs` for the module budget.

use super::*;

#[cfg(test)]
mod breaker_tests {
    use super::*;
    use crate::hook_run::action::Reply;
    use proptest::prelude::*;

    #[test]
    fn a_success_clears_the_failure_count() {
        let failing = State {
            consecutive_failures: 2,
            open_until_unix: 0,
        };
        assert_eq!(after(&failing, true, 100), State::default());
    }

    #[test]
    fn failures_below_the_threshold_do_not_open_the_breaker() {
        let once = after(&State::default(), false, 100);
        assert_eq!(once.consecutive_failures, 1);
        assert!(!is_open(&once, 100));
        let twice = after(&once, false, 101);
        assert_eq!(twice.consecutive_failures, 2);
        assert!(!is_open(&twice, 101));
    }

    #[test]
    fn the_threshold_failure_opens_the_breaker_for_the_window() {
        let mut state = State::default();
        for _ in 0..FAILURE_THRESHOLD {
            state = after(&state, false, 1_000);
        }
        assert!(is_open(&state, 1_000));
        assert!(is_open(&state, 1_000 + OPEN_FOR.as_secs() - 1));
        assert!(!is_open(&state, 1_000 + OPEN_FOR.as_secs()));
        assert_eq!(state.open_until_unix, 1_000 + OPEN_FOR.as_secs());
    }

    #[test]
    fn a_missing_state_file_is_a_closed_breaker() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(load(&dir.path().join("absent.json"), 0)?, State::default());
        Ok(())
    }

    #[test]
    fn a_corrupt_state_file_is_an_error() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("bad.json");
        std::fs::write(&path, b"{not json")?;
        assert!(load(&path, 0).is_err());
        Ok(())
    }

    #[test]
    fn a_window_past_the_longest_open_time_is_an_error() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("far.json");
        save(
            &path,
            &State {
                consecutive_failures: 0,
                open_until_unix: u64::MAX,
            },
        )?;
        assert!(load(&path, 1_000).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn the_open_breaker_skips_the_call_without_running_it() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("b.json");
        for _ in 0..FAILURE_THRESHOLD {
            let down = run_guarded(&path, None, async {
                Err::<Reply, _>(anyhow::anyhow!("server down"))
            })
            .await;
            assert!(down.is_err());
        }
        let mut ran = false;
        let skipped = run_guarded(&path, None, async {
            ran = true;
            Ok(Reply::Text(String::new()))
        })
        .await;
        let err = skipped
            .err()
            .ok_or_else(|| anyhow::anyhow!("expected a skip"))?;
        assert!(err.is::<Skipped>());
        assert!(!ran, "the call must not run while the breaker is open");
        Ok(())
    }

    // #4022: a server that is slower than the budget on every call opens the breaker.
    #[tokio::test]
    async fn a_call_the_budget_cuts_off_counts_as_a_failed_call() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("b.json");
        for _ in 0..FAILURE_THRESHOLD {
            let deadline = Deadline::expiring_in(Duration::from_millis(10));
            let slow = async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Ok(Reply::Text(String::new()))
            };
            let cut = run_guarded(&path, Some(deadline), slow).await;
            let err = cut.err().ok_or_else(|| anyhow::anyhow!("expected a cut"))?;
            assert!(err.is::<crate::hook_run::recall_deadline::Cut>(), "{err}");
        }
        let skipped = run_guarded(&path, None, async { Ok(Reply::Text(String::new())) }).await;
        let err = skipped
            .err()
            .ok_or_else(|| anyhow::anyhow!("expected a skip"))?;
        assert!(err.is::<Skipped>(), "the breaker must be open: {err}");
        Ok(())
    }

    // A call that starts after the shared deadline never reaches the server, so it is not a
    // failed call.
    #[tokio::test]
    async fn a_call_that_starts_after_the_deadline_leaves_the_breaker_alone() -> anyhow::Result<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("b.json");
        for _ in 0..FAILURE_THRESHOLD + 1 {
            let expired = Deadline::expiring_in(Duration::ZERO);
            let mut ran = false;
            let cut = guard_recall(Some(&path), Some(expired), async {
                ran = true;
                Ok(Reply::Text(String::new()))
            })
            .await;
            let err = cut.err().ok_or_else(|| anyhow::anyhow!("expected a cut"))?;
            assert!(err.is::<crate::hook_run::recall_deadline::Cut>(), "{err}");
            assert!(!ran, "an expired call must not run");
        }
        assert!(!path.exists(), "the state file must stay untouched");
        Ok(())
    }

    #[tokio::test]
    async fn a_success_resets_the_failure_run() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("b.json");
        for _ in 0..FAILURE_THRESHOLD - 1 {
            let _ = run_guarded(&path, None, async {
                Err::<Reply, _>(anyhow::anyhow!("down"))
            })
            .await;
        }
        let ok = run_guarded(&path, None, async { Ok(Reply::Text(String::new())) }).await;
        assert!(ok.is_ok());
        assert_eq!(load(&path, 0)?, State::default());
        Ok(())
    }

    proptest! {
        /// Saving then loading returns the same state for any window inside the open limit.
        #[test]
        fn saved_state_loads_back_for_any_valid_state(
            failures in any::<u32>(),
            window in 0u64..=OPEN_FOR.as_secs(),
        ) {
            let fail = |e: anyhow::Error| TestCaseError::fail(format!("{e:#}"));
            let dir = tempfile::tempdir().map_err(|e| fail(e.into()))?;
            let path = dir.path().join("state.json");
            let state = State { consecutive_failures: failures, open_until_unix: window };
            save(&path, &state).map_err(fail)?;
            prop_assert_eq!(load(&path, 0).map_err(fail)?, state);
        }

        /// Over any run of outcomes, the count stays below the threshold while the breaker is
        /// closed, an open window holds no failure count, and a success clears the state.
        #[test]
        fn outcomes_keep_the_breaker_consistent(
            outcomes in proptest::collection::vec(any::<bool>(), 0..40),
        ) {
            let mut state = State::default();
            for (step, ok) in outcomes.into_iter().enumerate() {
                let now = 1_000 + step as u64;
                // A call inside an open window is skipped, so its outcome never reaches `after`.
                if is_open(&state, now) {
                    prop_assert_eq!(state.consecutive_failures, 0);
                    continue;
                }
                state = after(&state, ok, now);
                prop_assert!(state.consecutive_failures < FAILURE_THRESHOLD);
                if ok {
                    prop_assert_eq!(state.clone(), State::default());
                }
            }
        }
    }
}

#[cfg(test)]
mod trip_notice_tests {
    use super::*;

    #[test]
    fn the_trip_notice_is_only_for_the_call_that_opens_the_window() {
        let closed = State::default();
        let one_failure = after(&closed, false, 100);
        assert!(trip_notice(&closed, &one_failure, 100).is_none());
        let mut opened = State::default();
        for _ in 0..FAILURE_THRESHOLD {
            opened = after(&opened, false, 100);
        }
        let notice = trip_notice(&closed, &opened, 100);
        assert!(notice.is_some_and(|text| text.contains("after 3 failed calls in a row")));
        assert!(trip_notice(&opened, &opened, 101).is_none());
    }
}

#[cfg(test)]
mod notice_text_tests {
    use super::*;

    #[test]
    fn a_problem_notice_names_the_state_the_cause_and_the_fix() {
        let text = notice_problem("cannot be read", &anyhow::anyhow!("permission denied"));
        assert!(text.contains("cannot be read"), "{text}");
        assert!(text.contains("permission denied"), "{text}");
        assert!(text.contains("llmenv doctor"), "{text}");
    }
}

#[cfg(test)]
mod path_and_read_tests {
    use super::*;

    #[test]
    fn the_default_path_is_the_state_file_in_the_state_directory() {
        assert!(default_path().is_some_and(|p| p.ends_with(STATE_FILE)));
    }

    #[test]
    fn a_read_error_other_than_a_missing_file_is_reported() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        // A directory is not a readable state file, and the error is not a missing file.
        assert!(load(dir.path(), 0).is_err());
        Ok(())
    }
}

// #4338: the state file is written beside other state, so a link planted at its path must not
// send the write to the link target.
#[cfg(unix)]
#[test]
fn saving_over_a_symlink_replaces_the_link_and_leaves_its_target_alone() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let target = dir.path().join("target.txt");
    std::fs::write(&target, "keep")?;
    let path = dir.path().join("b.json");
    std::os::unix::fs::symlink(&target, &path)?;
    save(
        &path,
        &State {
            consecutive_failures: 1,
            open_until_unix: 0,
        },
    )?;
    assert_eq!(std::fs::read_to_string(&target)?, "keep");
    assert!(!std::fs::symlink_metadata(&path)?.file_type().is_symlink());
    assert_eq!(load(&path, 0)?.consecutive_failures, 1);
    Ok(())
}
