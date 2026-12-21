//! The job accounting of a drain when a job file is unreadable (#4558).

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use super::super::Stopped;
use crate::hook_run::checkpoint::JobKind;
use crate::hook_run::job_lock;

use super::super::corrupt::{CorruptJobs, is_corrupt};
use super::super::pending::is_absent;
use super::super::tests::failed;
use super::super::{Drained, drain_reporting};
use super::leftover::{Files, leftover};
use super::tests::{queue_many, text};
use super::{Report, conclude, run_on_demand_with};

fn mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

fn report_of(
    act: impl FnOnce(&mut Report<'_>) -> anyhow::Result<()>,
) -> (String, anyhow::Result<()>) {
    let mut out = Vec::new();
    let mut report = Report {
        out: &mut out,
        error: None,
    };
    let result = act(&mut report);
    (text(out), result)
}

#[test]
fn a_read_error_is_not_a_corrupt_file_and_a_bad_content_is() {
    let denied = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        .context("reading checkpoint");
    let interrupted = anyhow::Error::from(std::io::Error::from(std::io::ErrorKind::Interrupted));
    let bad_text = anyhow::Error::from(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "it holds more than 5 bytes",
    ))
    .context("reading checkpoint");
    let bad_json = anyhow::Error::from(serde_json::from_str::<u8>("x").unwrap_err())
        .context("parsing checkpoint");

    assert!(!is_corrupt(&denied));
    assert!(!is_corrupt(&interrupted));
    assert!(is_corrupt(&bad_text));
    assert!(is_corrupt(&bad_json));
}

#[test]
fn a_stat_error_is_not_a_confirmed_absence() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("closed");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("job.json"), "{}").unwrap();
    mode(&folder, 0o000);

    let absent = is_absent(&folder.join("job.json"));
    mode(&folder, 0o700);

    assert!(!absent);
    assert!(is_absent(&folder.join("none.json")));
}

#[test]
fn a_job_file_that_cannot_be_read_during_the_run_stays_queued() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    let mut calls = 0;

    let result = run_on_demand_with(
        dir.path(),
        &mut Vec::new(),
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                mode(&jobs[1], 0o000);
            }
            Ok(())
        },
        &mut || {},
    );
    let kept = jobs[1].exists();
    mode(&jobs[1], 0o600);

    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("cannot read the queued job"), "{error}");
    assert!(kept, "the job file stays in the queue");
}

#[test]
fn a_job_file_that_cannot_be_read_at_the_listing_does_not_block_the_jobs_behind_it() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    mode(&jobs[0], 0o000);
    let mut out = Vec::new();

    let result = run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    );
    let kept = jobs[0].exists();
    mode(&jobs[0], 0o600);

    let out = text(out);
    assert!(out.contains("Records written: 1."), "{out}");
    assert!(
        out.contains("Job files that cannot be read now and stay queued: 1."),
        "{out}"
    );
    assert!(kept, "the job file stays in the queue");
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("1 job file cannot be read"), "{error}");
}

#[test]
fn an_unreadable_job_file_that_the_run_removes_gives_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    let name = jobs[1].file_name().unwrap().to_str().unwrap().to_string();
    let mut calls = 0;

    run_on_demand_with(
        dir.path(),
        &mut Vec::new(),
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                // The listing read this file as a job, so the step meets the damage.
                std::fs::write(&jobs[1], "{ not json cause-4558").unwrap();
            }
            Ok(())
        },
        &mut || {},
    )
    .unwrap_err();

    let notices = crate::agent_notice::current().unwrap_or_default();
    let ours: Vec<&str> = notices
        .lines()
        .filter(|line| line.contains(&name))
        .collect();
    assert_eq!(ours.len(), 1, "{notices}");
    assert!(ours[0].contains("Fix:"), "{}", ours[0]);
    assert!(
        !ours[0].contains("cause-4558"),
        "no error text: {}",
        ours[0]
    );
}

#[test]
fn an_unreadable_file_that_cannot_be_removed_is_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                // A folder in place of the job file cannot be read and cannot be removed.
                std::fs::remove_file(&jobs[1]).unwrap();
                std::fs::create_dir(&jobs[1]).unwrap();
            }
            Ok(())
        },
        &mut || {},
    )
    .unwrap_err();

    let out = text(out);
    assert!(
        out.contains("Job files that cannot be removed: 1."),
        "{out}"
    );
}

#[test]
fn a_failed_count_after_a_drain_reports_the_unremovable_files_of_the_first_read() {
    let (out, result) = report_of(|report| {
        conclude(
            report,
            Ok(Drained::default()),
            Err(anyhow::anyhow!("no folder")),
            Files {
                stuck: 1,
                ..Files::default()
            },
        )
    });

    assert!(
        out.contains("Job files that cannot be removed: 1."),
        "{out}"
    );
    assert!(result.is_err());
}

#[test]
fn a_failed_count_after_a_failed_drain_is_part_of_the_returned_error() {
    let stopped = Stopped {
        done: Drained::default(),
        failure: failed("the server refused the write"),
    };
    let (_out, result) = report_of(|report| {
        conclude(
            report,
            Err(stopped),
            Err(anyhow::anyhow!("no folder")),
            Files::default(),
        )
    });

    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("the server refused the write"), "{error}");
    assert!(error.contains("no folder"), "{error}");
}

fn message(error: Option<anyhow::Error>) -> String {
    format!("{:#}", error.unwrap())
}

#[test]
fn a_drain_with_nothing_left_has_no_error() {
    assert!(leftover(&Drained::default(), Files::default(), 0).is_none());
}

#[test]
fn records_removed_with_no_write_are_not_work_left() {
    let done = Drained {
        recorded: 3,
        removed: 2,
        ..Drained::default()
    };
    assert!(leftover(&done, Files::default(), 0).is_none());
}

#[test]
fn records_that_stay_queued_are_an_error() {
    let done = Drained {
        held: 2,
        ..Drained::default()
    };
    let text = message(leftover(&done, Files::default(), 2));
    assert!(text.contains("2 records stay queued"), "{text}");
    assert!(text.contains("Fix:"), "{text}");
}

#[test]
fn lost_records_are_an_error() {
    let text = message(leftover(
        &Drained::default(),
        Files {
            lost: 3,
            ..Files::default()
        },
        0,
    ));
    assert!(text.contains("3 records are lost"), "{text}");
}

#[test]
fn job_files_that_cannot_be_removed_are_an_error() {
    let done = Drained {
        stuck: 1,
        unremovable: 1,
        ..Drained::default()
    };
    // One stuck job file after a record, one after a removal, and one that cannot be read.
    let text = message(leftover(
        &done,
        Files {
            stuck: 1,
            ..Files::default()
        },
        2,
    ));
    assert!(text.contains("3 job files cannot be removed"), "{text}");
    assert!(!text.contains("stay queued"), "{text}");
}

#[test]
fn a_drain_that_removes_an_unreadable_file_exits_with_an_error_and_reports_it() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let folder = crate::hook_run::checkpoint::dir_path(dir.path());
    std::fs::write(folder.join("session-log-record-broken.json"), "not json").unwrap();
    let mut out = Vec::new();

    let result = run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| Ok(()),
        &mut || {},
    );

    let out = text(out);
    assert!(out.contains("Records written: 1."), "{out}");
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("1 record is lost"), "{error}");
}

#[test]
fn a_job_file_that_another_process_removed_is_not_counted_as_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let mut corrupt = CorruptJobs::new();

    corrupt.settle(
        &dir.path().join("gone.json"),
        "the listing could not read it",
    );

    assert_eq!(
        (
            corrupt.files_removed,
            corrupt.files_stuck,
            corrupt.files_kept
        ),
        (0, 0, 0)
    );
}

#[test]
fn a_checkpoint_of_another_job_kind_stays_in_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let folder = crate::hook_run::checkpoint::dir_path(dir.path());
    // A newer llmenv wrote a job kind that this version does not know.
    let foreign = folder.join("future-kind-1.json");
    std::fs::write(&foreign, r#"{"kind":"future-kind","attempts":0}"#).unwrap();

    let out = super::tests::drain_all_ok(dir.path());

    assert!(foreign.exists(), "the file of another version stays");
    assert!(out.contains("Queue empty. Records written: 1."), "{out}");
    assert!(!out.contains("lost"), "{out}");
}

#[test]
fn a_checkpoint_of_this_kind_with_a_bad_field_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    queue_many(dir.path(), 1);
    let folder = crate::hook_run::checkpoint::dir_path(dir.path());
    let broken = folder.join("session-log-record-broken.json");
    std::fs::write(
        &broken,
        r#"{"kind":"session-log-record","attempts":"many"}"#,
    )
    .unwrap();

    let out = super::tests::drain_unfinished(dir.path());

    assert!(!broken.exists());
    assert!(
        out.contains("Job files removed because they cannot be read: 1."),
        "{out}"
    );
}

#[test]
fn a_job_file_that_becomes_another_job_kind_during_the_run_stays() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 2);
    let mut calls = 0;
    let mut out = Vec::new();

    run_on_demand_with(
        dir.path(),
        &mut out,
        &mut |_checkpoint, _payload| {
            calls += 1;
            if calls == 1 {
                std::fs::write(&jobs[1], r#"{"kind":"future-kind"}"#).unwrap();
            }
            Ok(())
        },
        &mut || {},
    )
    .unwrap();

    assert!(jobs[1].exists());
    let out = text(out);
    assert!(!out.contains("lost"), "{out}");
}

/// Three queued records, a queue folder that refuses removals, and a record call that always works.
/// Returns the pauses between records, and what the drain did, for a drain that stops at `max`.
fn drain_with_stuck_files(max: usize) -> (usize, Drained) {
    let dir = tempfile::tempdir().unwrap();
    let jobs = queue_many(dir.path(), 3);
    // The lock files exist before the folder is read-only, so only the removal of a job file fails.
    for job in &jobs {
        let lock = job_lock::take_unfinished(job, JobKind::SessionLogRecord).unwrap();
        drop(lock);
    }
    let folder = crate::hook_run::checkpoint::dir_path(dir.path());
    let mut pauses = 0;

    let done = drain_reporting(
        dir.path(),
        max,
        &mut |_checkpoint, _payload| {
            mode(&folder, 0o500);
            Ok(())
        },
        &mut || pauses += 1,
        &mut |_written| {},
    )
    .map_err(|stopped| stopped.failure.error)
    .unwrap();
    mode(&folder, 0o700);
    (pauses, done)
}

#[test]
fn a_record_whose_job_file_stays_is_still_paced() {
    let (pauses, done) = drain_with_stuck_files(usize::MAX);

    assert_eq!(done.stuck, 3);
    assert_eq!(pauses, 3, "the server gets a pause after each write");
}

#[test]
fn a_record_whose_job_file_stays_counts_toward_the_cap() {
    let (pauses, done) = drain_with_stuck_files(2);

    assert_eq!(done.stuck, 2, "the cap bounds the writes");
    assert_eq!(pauses, 1, "no pause follows the write that reaches the cap");
}

#[test]
fn the_load_errors_of_real_files_are_classified_by_their_cause() {
    let dir = tempfile::tempdir().unwrap();
    let load_error = |path: &Path| crate::hook_run::checkpoint::load(path).unwrap_err();

    let bad_json = dir.path().join("bad-json.json");
    std::fs::write(&bad_json, "not json").unwrap();
    let not_text = dir.path().join("not-text.json");
    std::fs::write(&not_text, [0xff, 0xfe, 0xfd]).unwrap();
    let folder = dir.path().join("folder.json");
    std::fs::create_dir(&folder).unwrap();
    let too_large = dir.path().join("too-large.json");
    // A sparse file reads as zeros, and its size is above the limit of a checkpoint.
    std::fs::File::create(&too_large)
        .unwrap()
        .set_len(64 * 1024 * 1024)
        .unwrap();
    for bad in [&bad_json, &not_text, &folder, &too_large] {
        let error = load_error(bad);
        assert!(is_corrupt(&error), "{}: {error:#}", bad.display());
    }

    let denied = dir.path().join("denied.json");
    std::fs::write(&denied, "{}").unwrap();
    mode(&denied, 0o000);
    let error = load_error(&denied);
    mode(&denied, 0o600);
    // A user that ignores permissions (root) reads the file, so the case cannot arise.
    if format!("{error:#}").contains("parsing checkpoint") {
        return;
    }
    assert!(!is_corrupt(&error), "{error:#}");
}
