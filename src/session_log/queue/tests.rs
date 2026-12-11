use std::path::{Path, PathBuf};

use proptest::prelude::*;
use serde_json::json;

use crate::hook_run::checkpoint::{self, Checkpoint, JobKind};
use crate::hook_run::session_state::try_lock_state_file;
use crate::session_log::Failure;
use crate::session_log::detached::RecordPayload;
use crate::session_log::event::{EventKind, EventScope, SessionLogEvent};

use super::{
    DRAIN_FAILED_NOTICE, DRAIN_LOCK, DRAIN_STATE_NOTICE, MAX_DRAIN_PER_RUN, drain_with, enqueue_in,
    event_millis, pending_records, start_drainer_with,
};

/// A record call that failed, as `Recorder::record` builds one.
fn failed(cause: &str) -> Failure {
    Failure {
        notice: DRAIN_FAILED_NOTICE,
        error: anyhow::anyhow!(cause.to_string()),
    }
}

fn event(ts: &str) -> SessionLogEvent {
    SessionLogEvent {
        ts: ts.to_string(),
        kind: EventKind::Prompt,
        scope: EventScope::AgentSession,
        role: "user".to_string(),
        tool_name: None,
        tokens: None,
        level: None,
        content: "hello".to_string(),
        fields: json!({}),
        trace_fields: None,
    }
}

/// Write one queued record with `ts`. Returns its checkpoint path.
fn queue_at(dir: &Path, ts: &str) -> PathBuf {
    queue_at_with_id(dir, ts, ts)
}

/// Write one queued record with `ts` and its own request id, so two records with the same time
/// stay two jobs.
fn queue_at_with_id(dir: &Path, ts: &str, request_id: &str) -> PathBuf {
    let payload = json!({
        "session_id": "session-1",
        "event": event(ts),
        "request_id": request_id,
    });
    checkpoint::begin(
        Some(dir),
        JobKind::SessionLogRecord,
        &payload,
        Some("session-1"),
    )
    .unwrap()
}

/// Record every queued event and return their times, in the order recorded.
fn drain_times(dir: &Path) -> (usize, Vec<String>) {
    let mut times = Vec::new();
    let recorded = drain_with(
        dir,
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, payload| {
            times.push(payload.event.ts);
            Ok(())
        },
        &mut || {},
    )
    .unwrap();
    (recorded, times)
}

#[test]
fn a_drain_records_the_queue_in_event_order_and_removes_each_job() {
    let dir = tempfile::tempdir().unwrap();
    // Queued out of order: the drain must follow the event time, not the file name.
    queue_at(dir.path(), "2026-12-04T04:00:02Z");
    queue_at(dir.path(), "2026-12-04T04:00:01.500Z");
    queue_at(dir.path(), "2026-12-04T04:00:01Z");

    let (recorded, times) = drain_times(dir.path());

    assert_eq!(recorded, 3);
    assert_eq!(
        times,
        [
            "2026-12-04T04:00:01Z",
            "2026-12-04T04:00:01.500Z",
            "2026-12-04T04:00:02Z"
        ]
    );
    assert!(pending_records(dir.path()).unwrap().is_empty());
}

/// A drain that fails on the record call names the memory server. A drain that cannot read the
/// queue names the installation and the state folder. Neither names the file sink, which this job
/// never reads (#4216).
#[test]
fn a_drain_failure_names_the_stage_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");
    let failure = drain_with(
        dir.path(),
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, _payload| Err(failed("the memory backend is down")),
        &mut || {},
    )
    .unwrap_err();
    assert_eq!(failure.notice, DRAIN_FAILED_NOTICE);
    assert!(failure.notice.contains("check the memory server"));
    assert!(!failure.notice.contains("session_log.file.path"));

    // A regular file where the checkpoint folder belongs makes the queue unreadable.
    let unreadable = tempfile::tempdir().unwrap();
    std::fs::write(unreadable.path().join("checkpoints"), b"not a folder").unwrap();
    let failure = drain_with(
        unreadable.path(),
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap_err();
    assert_eq!(failure.notice, DRAIN_STATE_NOTICE);
    assert!(failure.notice.contains("check the llmenv installation"));
    assert!(!failure.notice.contains("session_log.file.path"));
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
        pending_records(dir.path()).unwrap().len(),
        2,
        "a failed record must keep its job, and the job after it"
    );
}

#[test]
fn an_unreadable_payload_is_dropped_and_later_events_still_record() {
    let dir = tempfile::tempdir().unwrap();
    let broken = checkpoint::begin(
        Some(dir.path()),
        JobKind::SessionLogRecord,
        &json!({"not": "a record payload"}),
        Some("session-1"),
    )
    .unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");

    let (recorded, times) = drain_times(dir.path());

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T04:00:01Z"]);
    assert!(
        !broken.exists(),
        "an unreadable payload must not block the queue"
    );
}

#[test]
fn an_event_queued_during_a_drain_is_recorded_in_the_same_run() {
    let dir = tempfile::tempdir().unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");
    let state = dir.path().to_path_buf();
    let mut times = Vec::new();

    let recorded = drain_with(
        &state,
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, payload| {
            times.push(payload.event.ts);
            if times.len() == 1 {
                queue_at(&state, "2026-12-04T04:00:02Z");
            }
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(recorded, 2);
    assert_eq!(times, ["2026-12-04T04:00:01Z", "2026-12-04T04:00:02Z"]);
}

#[test]
fn a_job_that_fails_three_times_is_dropped_and_the_next_job_records() {
    let dir = tempfile::tempdir().unwrap();
    let poison = queue_at(dir.path(), "2026-12-04T04:00:01Z");
    queue_at(dir.path(), "2026-12-04T04:00:02Z");
    let mut times = Vec::new();
    let mut record = |_checkpoint: &Checkpoint, payload: RecordPayload| {
        if payload.event.ts == "2026-12-04T04:00:01Z" {
            return Err(failed("the project has no memory backend"));
        }
        times.push(payload.event.ts.clone());
        Ok(())
    };

    // The first failure waits for another try; the second uses the last attempt and drops the job.
    assert!(drain_with(dir.path(), MAX_DRAIN_PER_RUN, &mut record, &mut || {}).is_err());
    let recorded = drain_with(dir.path(), MAX_DRAIN_PER_RUN, &mut record, &mut || {}).unwrap();

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T04:00:02Z"]);
    assert!(!poison.exists(), "a job at its attempt cap must be dropped");
}

#[test]
fn a_corrupt_job_file_is_removed_and_the_next_job_records() {
    let dir = tempfile::tempdir().unwrap();
    let corrupt = dir
        .path()
        .join("checkpoints")
        .join("session-log-record-corrupt.json");
    std::fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
    std::fs::write(&corrupt, b"{ not json").unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");

    let (recorded, times) = drain_times(dir.path());

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T04:00:01Z"]);
    assert!(
        !corrupt.exists(),
        "a corrupt job must not stay in the queue"
    );
}

#[test]
fn a_queue_folder_that_cannot_be_read_is_an_error() {
    // A regular file where the checkpoint folder belongs makes `read_dir` fail. An empty list
    // there would read as "the queue is empty", which is wrong.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("checkpoints"), b"not a folder").unwrap();

    let err = pending_records(dir.path()).unwrap_err();

    assert!(
        err.to_string().contains("cannot read the transcript queue"),
        "got: {err}"
    );
}

#[test]
fn one_drain_stops_at_the_cap_and_leaves_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    for second in 1..=3 {
        queue_at(dir.path(), &format!("2026-12-04T04:00:0{second}Z"));
    }

    let recorded = drain_with(
        dir.path(),
        1,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap();

    assert_eq!(recorded, 1);
    assert_eq!(pending_records(dir.path()).unwrap().len(), 2);
}

#[test]
fn a_running_drainer_keeps_a_second_one_out() {
    let dir = tempfile::tempdir().unwrap();
    let _held = try_lock_state_file(dir.path(), DRAIN_LOCK, "test")
        .unwrap()
        .unwrap();

    let started = start_drainer_with(dir.path(), || Ok(()));

    assert!(!started, "a second drainer must not start");
}

#[test]
fn a_free_lock_starts_one_drainer() {
    let dir = tempfile::tempdir().unwrap();
    let started = start_drainer_with(dir.path(), || Ok(()));
    assert!(started);
}

#[test]
fn a_queue_write_starts_one_drainer() {
    let dir = tempfile::tempdir().unwrap();
    let mut starts = 0;

    let queued = enqueue_in(
        Some(dir.path()),
        "session-1",
        &event("2026-12-04T04:00:01Z"),
        |_| {
            starts += 1;
            true
        },
    );

    assert!(queued);
    assert_eq!(starts, 1);
    assert_eq!(pending_records(dir.path()).unwrap().len(), 1);
}

#[test]
fn no_state_folder_means_the_per_event_child_runs() {
    let mut starts = 0;
    let queued = enqueue_in(None, "session-1", &event("2026-12-04T04:00:01Z"), |_| {
        starts += 1;
        true
    });

    assert!(!queued, "with no state folder there is no queue");
    assert_eq!(starts, 0);
}

#[test]
fn an_event_time_that_does_not_parse_sorts_last() {
    let dir = tempfile::tempdir().unwrap();
    let unreadable = checkpoint::begin(
        Some(dir.path()),
        JobKind::SessionLogRecord,
        &json!({
            "session_id": "session-1",
            "event": event("not-a-time"),
            "request_id": "x",
        }),
        Some("session-1"),
    )
    .unwrap();
    queue_at(dir.path(), "2026-12-04T04:00:01Z");

    let jobs = pending_records(dir.path()).unwrap();
    let last = jobs.last().unwrap();

    assert_eq!(last.0, unreadable);
    assert_eq!(jobs.len(), 2);
}

proptest::proptest! {
    /// Every queued job is recorded exactly once.
    #[test]
    fn every_queued_job_is_recorded_exactly_once(count in 0usize..8) {
        let dir = tempfile::tempdir().unwrap();
        for index in 0..count {
            queue_at_with_id(
                dir.path(),
                &format!("2026-12-04T04:{index:02}:00Z"),
                &format!("id-{index}"),
            );
        }
        let mut times = Vec::new();
        let recorded = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, payload| {
                times.push(payload.event.ts);
                Ok(())
            },
            &mut || {},
        )
        .unwrap();
        prop_assert_eq!(recorded, count);
        prop_assert_eq!(times.len(), count);
    }

    /// The queue order follows the parsed event time, including timestamps whose precision
    /// differs.
    #[test]
    fn pending_records_follow_the_parsed_event_time(
        times in proptest::collection::vec((0u8..60, proptest::option::of(0u16..1000)), 0..8),
    ) {
        let dir = tempfile::tempdir().unwrap();
        for (index, (second, millis)) in times.iter().enumerate() {
            let ts = match millis {
                Some(ms) => format!("2026-12-04T04:{second:02}:00.{ms:03}Z"),
                None => format!("2026-12-04T04:{second:02}:00Z"),
            };
            queue_at_with_id(dir.path(), &ts, &format!("id-{index}"));
        }
        let jobs = pending_records(dir.path()).unwrap();
        let actual: Vec<i128> = jobs
            .iter()
            .map(|(_, checkpoint)| event_millis(checkpoint).unwrap())
            .collect();
        let base = i128::from(
            "2026-12-04T04:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond(),
        );
        let mut expected: Vec<i128> = times
            .iter()
            .map(|(second, millis)| {
                base + i128::from(*second) * 60_000 + i128::from(millis.unwrap_or(0))
            })
            .collect();
        expected.sort_unstable();
        prop_assert_eq!(actual, expected);
    }
}

/// #4217: a queued record that failed three times is removed, its work is lost, and the notice
/// names a fix and holds no part of the error.
#[test]
fn a_record_that_failed_three_times_gives_a_lost_work_notice_with_a_fix() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at(dir.path(), "2026-12-04T04:00:09Z");
    for _ in 0..3 {
        let _ = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(failed("cause-4217-backend-text")),
            &mut || {},
        );
    }
    assert!(!job.exists(), "the third failure removes the job");
    let notices = crate::agent_notice::current().unwrap_or_default();
    let found = notices
        .lines()
        .find(|line| line.contains("could not finish"));
    assert!(found.is_some(), "no lost-work notice: {notices}");
    let line = found.unwrap();
    assert!(line.contains("work is lost"), "{line}");
    assert!(line.contains("check the memory server"), "{line}");
    assert!(!line.contains("cause-4217"), "no part of the error: {line}");
}

/// #4231: a record child holds the lock of its checkpoint, so the drain leaves that job to it
/// and does not send the record twice.
#[test]
fn the_drain_leaves_a_job_whose_record_child_holds_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at(dir.path(), "2026-12-04T05:00:00Z");
    let _child = crate::hook_run::job_lock::take(
        &crate::hook_run::job_lock::beside(&job),
        JobKind::SessionLogRecord,
    )
    .unwrap()
    .unwrap();
    let mut calls = 0;

    let recorded = drain_with(
        dir.path(),
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, _payload| {
            calls += 1;
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert_eq!(recorded, 0);
    assert_eq!(
        calls, 0,
        "the drain must not record a job that a child runs"
    );
    assert!(job.exists(), "the child settles the checkpoint");
}

/// A job that the drain records leaves no lock file.
#[test]
fn a_recorded_job_leaves_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at(dir.path(), "2026-12-04T05:00:01Z");
    let recorded = drain_with(
        dir.path(),
        MAX_DRAIN_PER_RUN,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    )
    .unwrap();
    assert_eq!(recorded, 1);
    assert!(!job.exists());
    assert!(!crate::hook_run::job_lock::beside(&job).exists());
}

/// A job that a record child runs is skipped, and the jobs behind it are still recorded.
#[test]
fn a_busy_job_does_not_stop_the_jobs_behind_it() {
    let dir = tempfile::tempdir().unwrap();
    let busy = queue_at(dir.path(), "2026-12-04T06:00:00Z");
    let behind = queue_at(dir.path(), "2026-12-04T06:00:01Z");
    let _child = crate::hook_run::job_lock::take(
        &crate::hook_run::job_lock::beside(&busy),
        JobKind::SessionLogRecord,
    )
    .unwrap()
    .unwrap();

    let (recorded, times) = drain_times(dir.path());

    assert_eq!(recorded, 1);
    assert_eq!(times, ["2026-12-04T06:00:01Z"]);
    assert!(busy.exists() && !behind.exists());
}

/// A job that is dropped after three failures leaves no lock file.
#[test]
fn a_job_dropped_after_three_failures_leaves_no_lock_file() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at(dir.path(), "2026-12-04T06:00:02Z");
    for _ in 0..3 {
        let _ = drain_with(
            dir.path(),
            MAX_DRAIN_PER_RUN,
            &mut |_checkpoint, _payload| Err(failed("cause-4231")),
            &mut || {},
        );
    }
    assert!(!job.exists());
    assert!(!crate::hook_run::job_lock::beside(&job).exists());
}

/// #4226: several job files that cannot be read give one notice with the count.
#[test]
fn several_corrupt_job_files_give_one_notice_with_the_count() {
    let dir = tempfile::tempdir().unwrap();
    let folder = checkpoint::dir_path(dir.path());
    std::fs::create_dir_all(&folder).unwrap();
    for n in 0..3 {
        std::fs::write(
            folder.join(format!("corrupt-4226-{n}.json")),
            "{ not json cause-4226",
        )
        .unwrap();
    }
    pending_records(dir.path()).unwrap();
    let notices = crate::agent_notice::current().unwrap_or_default();
    let ours: Vec<&str> = notices
        .lines()
        .filter(|line| line.contains("corrupt-4226-"))
        .collect();
    assert_eq!(ours.len(), 1, "{notices}");
    assert!(
        ours[0].contains("removed 3 queued session log records"),
        "{}",
        ours[0]
    );
    assert!(ours[0].contains("Fix:"), "{}", ours[0]);
    assert!(
        !ours[0].contains("cause-4226"),
        "no error text: {}",
        ours[0]
    );
}

/// #4233: a drain child that does not start gives a fixed notice, and none of the error.
#[test]
fn a_drain_that_does_not_start_gives_a_notice_with_no_error_text() {
    let dir = tempfile::tempdir().unwrap();

    let started = start_drainer_with(dir.path(), || {
        Err(anyhow::anyhow!("spawn cause-4233 /another/project"))
    });

    assert!(!started);
    let notices = crate::agent_notice::current().unwrap_or_default();
    let ours: Vec<&str> = notices
        .lines()
        .filter(|line| line.contains("the transcript queue drain did not start"))
        .collect();
    assert!(!ours.is_empty(), "{notices}");
    assert!(ours.iter().all(|l| !l.contains("cause-4233")), "{ours:?}");
    assert!(ours.iter().all(|l| l.contains("Fix:")), "{ours:?}");
}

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

    let jobs = pending_records(dir.path()).unwrap();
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

    let jobs = pending_records(dir.path()).unwrap();
    assert_eq!(jobs.len(), 1, "a slow server must not drop the job");
    assert_eq!(jobs[0].1.attempts, 1);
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
        // failure always counts, and the third one drops the job.
        #[test]
        fn a_failure_moves_the_attempts_only_when_the_job_is_at_fault(
            kind in 0u8..3,
            layers in 0usize..4,
            start in 1u32..3,
        ) {
            let dir = tempfile::tempdir().unwrap();
            let path = queue_at(dir.path(), "2026-12-04T04:00:01Z");
            checkpoint::update(&path, |c| c.attempts = start).unwrap();
            let checkpoint = pending_records(dir.path()).unwrap().remove(0).1;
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
                _ if start + 1 >= 3 => prop_assert!(matches!(settled, Ok(Settled::Dropped))),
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

    /// A checkpoint whose working directory is `cwd`, which `record` enters.
    fn job_in(cwd: &Path) -> Checkpoint {
        let mut c = Checkpoint::new(JobKind::SessionLogRecord, json!({}), None);
        c.cwd = Some(cwd.display().to_string());
        c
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
            let mut recorder = super::super::Recorder::new(&state_path).unwrap();
            let job = job_in(&cwd_path);
            let mut errors = Vec::new();
            for n in 0..4 {
                let uri = uri.clone();
                errors.push(
                    recorder
                        .record_with(&job, payload(&format!("r{n}")), move || {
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
            let mut recorder = super::super::Recorder::new(&state_path).unwrap();
            let job = job_in(&cwd_path);
            let mut made = 0;
            for n in 0..2 {
                let uri = uri.clone();
                recorder
                    .record_with(&job, payload(&format!("ok{n}")), || {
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
        let mut recorder = super::super::Recorder::new(state.path()).unwrap();
        let mut gone = Checkpoint::new(JobKind::SessionLogRecord, json!({}), None);
        gone.cwd = Some("/definitely/not/a/folder".to_string());
        let err = recorder.record(&gone, payload("x")).unwrap_err();
        assert_eq!(err.notice, DRAIN_STATE_NOTICE);
    }

    #[test]
    fn a_folder_or_a_client_that_cannot_be_set_up_names_the_local_parts() {
        let state = tempfile::tempdir().unwrap();
        let mut recorder = super::super::Recorder::new(state.path()).unwrap();
        let mut gone = Checkpoint::new(JobKind::SessionLogRecord, json!({}), None);
        gone.cwd = Some("/definitely/not/a/folder".to_string());
        let err = recorder
            .record_with(&gone, payload("x"), || anyhow::bail!("unused"))
            .unwrap_err();
        assert_eq!(err.notice, DRAIN_STATE_NOTICE);

        let cwd = tempfile::tempdir().unwrap();
        let err = recorder
            .record_with(&job_in(cwd.path()), payload("y"), || {
                anyhow::bail!("no backend")
            })
            .unwrap_err();
        assert_eq!(err.notice, DRAIN_STATE_NOTICE);
    }
}
