//! Tests of the write breaker in the transcript drain (#4338).

use super::*;

/// A record call that the open write breaker skipped, as `Recorder::record` builds one.
fn skipped() -> Failure {
    Failure {
        notice: DRAIN_FAILED_NOTICE,
        error: anyhow::Error::new(crate::hook_run::recall_breaker::Skipped).context("recording"),
    }
}

/// A record call that timed out against the memory server, as `Recorder::record` builds one.
async fn timed_out() -> Failure {
    Failure {
        notice: DRAIN_FAILED_NOTICE,
        error: crate::hook_run::recall_breaker::write::timeout_error_for_test().await,
    }
}

// #4338: a drain that the open breaker stopped is not a failure of the job, and it is quiet
// because the breaker already told the agent.
#[test]
fn an_open_breaker_stops_the_drain_quietly_and_keeps_every_attempt() {
    let dir = tempfile::tempdir().unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");

    for _ in 0..5 {
        let result = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(skipped()),
            &mut || {},
        );
        assert_eq!(result.unwrap(), 0);
    }

    let jobs = pending_counted(dir.path()).unwrap().jobs;
    assert_eq!(jobs.len(), 1, "a skipped record must keep its job");
    assert_eq!(jobs[0].1.attempts, 1, "a skip must not use an attempt");
}

// #4338: the drop after three failures is the transcript loss. A slow server is not a failure of
// the job, so a long outage must not drop it.
#[tokio::test]
async fn a_slow_server_never_uses_up_the_attempts_of_a_queued_record() {
    let dir = tempfile::tempdir().unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");

    for _ in 0..5 {
        let mut failure = Some(timed_out().await);
        let result = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(failure.take().unwrap()),
            &mut || {},
        );
        assert!(
            result.is_err(),
            "a slow server still stops the drain with a notice"
        );
    }

    let jobs = pending_counted(dir.path()).unwrap().jobs;
    assert_eq!(jobs.len(), 1, "a slow server must not drop the job");
    assert_eq!(jobs[0].1.attempts, 1);
}

// #4446: a job that a slow server held for more than a day counts one failed record in each hour,
// so it ends when its 3 attempts are used and does not stay in `started` for the whole prune age.
#[tokio::test]
async fn an_aged_record_counts_one_slow_failure_each_hour_and_ends_at_three_attempts() {
    let dir = tempfile::tempdir().unwrap();
    let path = queue_at(dir.path(), "2026-12-04T04:00:01Z");
    let now = checkpoint::now_secs();
    let aged = |c: &mut Checkpoint| {
        c.created_at = now - 2 * 86_400;
        c.started_at = now - 2 * 86_400;
    };
    checkpoint::update(&path, aged).unwrap();

    let fail_once = async || {
        let mut failure = Some(timed_out().await);
        drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(failure.take().unwrap()),
            &mut || {},
        )
    };

    assert!(fail_once().await.is_err());
    let attempts = |dir: &Path| pending_counted(dir).unwrap().jobs[0].1.attempts;
    assert_eq!(
        attempts(dir.path()),
        2,
        "the first aged slow failure counts"
    );

    assert!(fail_once().await.is_err());
    assert_eq!(
        attempts(dir.path()),
        2,
        "a second failure in the same hour does not count"
    );

    checkpoint::update(&path, |c| c.started_at = now - 2 * 3_600).unwrap();
    assert!(fail_once().await.is_err());
    assert_eq!(attempts(dir.path()), 3, "the second aged failure counts");

    checkpoint::update(&path, |c| c.started_at = now - 2 * 3_600).unwrap();
    assert_eq!(
        fail_once().await.unwrap(),
        0,
        "the third failed record drops the job"
    );
    assert!(!path.exists());
}

// #4338: a slow server never uses up attempts, so a job that is older than the prune age is dropped
// by age, and it cannot hold the queue for longer than that.
#[test]
fn a_queued_record_older_than_the_prune_age_is_dropped_not_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let old = queue_at(dir.path(), "2026-12-04T04:00:01Z");
    checkpoint::update(&old, |c| c.created_at = 1).unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:02Z");

    let (recorded, times) = drain_times(dir.path());

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T04:00:02Z"]);
    assert!(!old.exists(), "an expired job is removed");
}

mod settle_properties {
    use super::*;
    use crate::hook_run::recall_breaker::Skipped;
    use crate::session_log::queue::{Settled, settle_failure};

    fn attempts_of(dir: &Path, path: &Path) -> Option<u32> {
        checkpoint::list(dir).into_iter().find_map(|e| match e {
            checkpoint::Entry::Ready(p, c) if p == path => Some(c.attempts),
            _ => None,
        })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(12))]

        // A skip or a slow server never moves the attempt count and never drops the job. A plain
        // failure always counts, and the job drops when it fails with the count at its cap.
        #[test]
        fn a_failure_moves_the_attempts_only_when_the_job_is_at_fault(
            kind in 0u8..3,
            layers in 0usize..4,
            start in 1u32..=checkpoint::MAX_ATTEMPTS,
        ) {
            let dir = tempfile::tempdir().unwrap();
            let path = queue_at(dir.path(), "2026-12-04T04:00:01Z");
            checkpoint::update(&path, |c| c.attempts = start).unwrap();
            let checkpoint = pending_counted(dir.path()).unwrap().jobs.remove(0).1;
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            let mut error = match kind {
                0 => anyhow::Error::new(Skipped),
                1 => rt.block_on(timed_out()).error,
                _ => anyhow::anyhow!("HTTP 400"),
            };
            for n in 0..layers {
                error = error.context(format!("layer {n}"));
            }
            let failure = Failure { notice: DRAIN_FAILED_NOTICE, error };
            let mut dropped = checkpoint::DroppedJobs::new();

            let settled = settle_failure(&path, &checkpoint, failure, &mut dropped);

            match kind {
                0 => {
                    prop_assert!(matches!(settled, Ok(Settled::Quiet)));
                    prop_assert_eq!(attempts_of(dir.path(), &path), Some(start));
                }
                1 => {
                    prop_assert!(settled.is_err());
                    prop_assert_eq!(attempts_of(dir.path(), &path), Some(start));
                }
                _ if start == checkpoint::MAX_ATTEMPTS => {
                    prop_assert!(matches!(settled, Ok(Settled::Dropped)));
                }
                _ => {
                    prop_assert!(settled.is_err());
                    prop_assert_eq!(attempts_of(dir.path(), &path), Some(start + 1));
                }
            }
        }
    }
}

mod recorder {
    use super::*;
    use crate::hook_run::mcp_client::McpHttpClient;
    use std::time::Duration;
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn ok_body() -> serde_json::Value {
        json!({"jsonrpc":"2.0","id":1,"result":{"content":[{"type":"text","text":"ok"}]}})
    }

    async fn tool_calls(server: &MockServer) -> usize {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter_map(|r| serde_json::from_slice::<serde_json::Value>(&r.body).ok())
            .filter(|b| b["method"] == "tools/call")
            .count()
    }

    async fn all_requests(server: &MockServer) -> usize {
        server.received_requests().await.unwrap().len()
    }

    fn payload(id: &str) -> RecordPayload {
        serde_json::from_value(json!({
            "session_id": "01KXE1FNZCF1A0EAHK5X207RBW",
            "event": event("2026-12-04T04:00:01Z"),
            "request_id": id,
        }))
        .unwrap()
    }

    // #4338: the drain records through the write breaker. Three slow calls open it, and the
    // next record makes no call and fails with the skip that the drain treats as quiet.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_drain_client_stops_calling_a_slow_server_after_three_slow_records() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(ok_body())
                    .set_delay(Duration::from_millis(400)),
            )
            .mount(&server)
            .await;
        let uri = server.uri();
        let state = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let (state_path, cwd_path) = (state.path().to_path_buf(), cwd.path().to_path_buf());
        let (slow, skip) = tokio::task::spawn_blocking(move || {
            let mut recorder = crate::session_log::queue::Recorder::new(&state_path).unwrap();
            let mut errors = Vec::new();
            for n in 0..4 {
                let uri = uri.clone();
                errors.push(
                    recorder
                        .record_in(cwd_path.clone(), payload(&format!("r{n}")), move || {
                            McpHttpClient::test_new(uri, Duration::from_millis(50))
                        })
                        .unwrap_err(),
                );
            }
            let skip = errors.pop().unwrap();
            (errors, skip)
        })
        .await
        .unwrap();
        assert!(
            slow.iter()
                .all(|f| crate::hook_run::recall_breaker::write::is_server_slow(&f.error))
        );
        assert!(skip.error.is::<crate::hook_run::recall_breaker::Skipped>());
        // Each slow record times out on its first request, so three records sent three requests.
        assert_eq!(
            all_requests(&server).await,
            3,
            "the fourth record makes no request"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_record_that_the_server_accepts_succeeds_and_the_client_is_made_once_for_one_folder()
    {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(ok_body()))
            .mount(&server)
            .await;
        let uri = server.uri();
        let state = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let (state_path, cwd_path) = (state.path().to_path_buf(), cwd.path().to_path_buf());
        let made = tokio::task::spawn_blocking(move || {
            let mut recorder = crate::session_log::queue::Recorder::new(&state_path).unwrap();
            let mut made = 0;
            for n in 0..2 {
                let uri = uri.clone();
                recorder
                    .record_in(cwd_path.clone(), payload(&format!("ok{n}")), || {
                        made += 1;
                        McpHttpClient::test_new(uri, Duration::from_secs(2))
                    })
                    .unwrap();
            }
            made
        })
        .await
        .unwrap();
        assert_eq!(made, 1, "a second job in the same folder reuses the client");
        assert_eq!(tool_calls(&server).await, 2);
    }

    // `record` builds its client from the config of the job folder. A folder that is gone fails
    // before the config is read, so the failure names the local parts.
    #[test]
    fn record_fails_for_a_job_whose_folder_is_gone() {
        let state = tempfile::tempdir().unwrap();
        let mut recorder = crate::session_log::queue::Recorder::new(state.path()).unwrap();
        let mut gone = Checkpoint::new(JobKind::SessionLogRecord, json!({}), None);
        gone.cwd = Some("/definitely/not/a/folder".to_string());
        let err = recorder.record(&gone, payload("x")).unwrap_err();
        assert_eq!(err.notice, DRAIN_STATE_NOTICE);
    }

    #[test]
    fn a_client_that_cannot_be_made_names_the_local_parts() {
        let state = tempfile::tempdir().unwrap();
        let mut recorder = crate::session_log::queue::Recorder::new(state.path()).unwrap();
        let err = recorder
            .record_in(state.path().to_path_buf(), payload("y"), || {
                anyhow::bail!("no backend")
            })
            .unwrap_err();
        assert_eq!(err.notice, DRAIN_STATE_NOTICE);
    }
}

#[test]
fn a_failed_record_keeps_its_job_and_stops_the_drain() {
    let dir = tempfile::tempdir().unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");
    queue_at(dir.path(), "2026-12-04T04:00:02Z");

    let result = drain_with(
        dir.path(),
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, _payload| Err(failed("the memory backend is down")),
        &mut || {},
    );

    assert!(result.is_err(), "a failed record must stop the drain");
    assert_eq!(
        pending_counted(dir.path()).unwrap().jobs.len(),
        2,
        "a failed record must keep its job, and the job after it"
    );
}
