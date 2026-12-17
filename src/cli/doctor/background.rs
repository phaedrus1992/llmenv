//! Doctor's `Background work:` section (#2396): the detached jobs that left a checkpoint.
//! Design: docs/design/issue-2396-detached-checkpoints.md

use std::path::Path;

use super::{CheckLevel, print_check};
use crate::hook_run::checkpoint::{self, Checkpoint, Entry, JobKind};

/// One doctor line per checkpoint, or a single pass line when there is none. A checkpoint that is
/// not stale is `info`, because its child may still be running. A stale one is `warn`, and so is
/// a file that cannot be read. A last line gives the count of jobs that used more than one attempt (#4446).
fn checkpoint_lines(entries: &[Entry], now: u64, log: &Path) -> Vec<(CheckLevel, String)> {
    if entries.is_empty() {
        return vec![(
            CheckLevel::Pass,
            "no unfinished background work".to_string(),
        )];
    }
    let mut lines: Vec<(CheckLevel, String)> = entries
        .iter()
        .map(|entry| match entry {
            Entry::Ready(_, cp) => (level_of(cp, now), checkpoint::describe(cp, now, log)),
            Entry::Unreadable(path, reason) => (
                CheckLevel::Warn,
                format!("unreadable checkpoint {}: {reason}", path.display()),
            ),
        })
        .collect();
    let reclaimed = entries
        .iter()
        .filter(|entry| matches!(entry, Entry::Ready(_, cp) if cp.attempts > 1))
        .count();
    if reclaimed > 0 {
        lines.push((
            CheckLevel::Info,
            format!("{reclaimed} background job(s) used more than one attempt"),
        ));
    }
    lines
}

/// The level of one checkpoint. A queued session log record that the transcript drainer owns
/// waits for the memory server while it has attempts left, so it is `info`. The drainer counts its
/// attempts once the job outlasts the outage grace period, and the job then ends (#4446).
fn level_of(cp: &Checkpoint, now: u64) -> CheckLevel {
    let waiting = cp.kind == JobKind::SessionLogRecord
        && !cp.is_exhausted()
        && !cp.outlasted_outage_grace(now);
    if cp.is_stale(now) && !waiting {
        CheckLevel::Warn
    } else {
        CheckLevel::Info
    }
}

pub(super) fn run_doctor_checkpoints(
    use_color: bool,
    state_dir: &Path,
    config: &crate::config::Config,
) {
    let pass = super::super::doctor_pass(use_color);
    let warn = super::super::doctor_warning(use_color);
    let info = super::super::doctor_info(use_color);
    eprintln!();
    eprintln!("Background work:");
    let now = checkpoint::now_secs();
    let log = state_dir.join("detached-hook.log");
    for line in checkpoint_lines(&checkpoint::list(state_dir), now, &log) {
        print_check(line, &pass, &warn, &info);
    }
    crate::cli::task_retention::report(config, state_dir, &warn);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook_run::checkpoint::{Checkpoint, JobKind, MAX_ATTEMPTS};
    use std::path::PathBuf;

    fn ready(kind: JobKind, started_at: u64, attempts: u32) -> Entry {
        let mut cp = Checkpoint::new(kind, serde_json::json!({}), None);
        cp.started_at = started_at;
        cp.attempts = attempts;
        Entry::Ready(PathBuf::from("/s/checkpoints/x.json"), cp)
    }

    #[test]
    fn no_checkpoints_is_a_pass() {
        let lines = checkpoint_lines(&[], 100, Path::new("/s/log"));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].0, CheckLevel::Pass);
        assert!(lines[0].1.contains("no unfinished"));
    }

    // #4446: a queued record waits for the memory server, so it is not a permanent warning. Once
    // it outlasts the grace period, or uses its attempts, it is a warning that names the failure.
    #[test]
    fn a_queued_record_waiting_for_the_server_is_info_until_it_is_aged_or_failed() {
        let now = 10 * 86_400;
        let mut waiting = ready(JobKind::SessionLogRecord, 1000, 1);
        let mut aged = ready(JobKind::SessionLogRecord, 1000, 2);
        // A queued record that fails with its count at the cap ends with one more than the cap.
        let mut failed = ready(JobKind::SessionLogRecord, 1000, MAX_ATTEMPTS + 1);
        for (entry, created) in [
            (&mut waiting, now - 3600),
            (&mut aged, 5),
            (&mut failed, now),
        ] {
            if let Entry::Ready(_, cp) = entry {
                cp.created_at = created;
            }
        }
        let lines = checkpoint_lines(&[waiting, aged, failed], now, Path::new("/s/log"));
        assert_eq!(lines[0].0, CheckLevel::Info, "{}", lines[0].1);
        assert_eq!(lines[1].0, CheckLevel::Warn, "{}", lines[1].1);
        assert_eq!(lines[2].0, CheckLevel::Warn, "{}", lines[2].1);
        assert!(
            lines[2].1.contains("failed: all attempts used"),
            "{}",
            lines[2].1
        );
    }

    #[test]
    fn doctor_states_the_count_of_jobs_that_ran_again() {
        let entries = [
            ready(JobKind::IcmStore, 1000, 2),
            ready(JobKind::IcmStore, 1000, 3),
            ready(JobKind::IcmStore, 1000, 1),
        ];
        let lines = checkpoint_lines(&entries, 100_000, Path::new("/s/log"));
        assert_eq!(lines.last().map(|l| l.0), Some(CheckLevel::Info));
        assert!(
            lines.last().is_some_and(|l| l
                .1
                .starts_with("2 background job(s) used more than one attempt")),
            "{lines:?}"
        );
    }

    #[test]
    fn stale_is_a_warning_fresh_is_info_and_corrupt_is_a_warning() {
        let now = 100_000;
        let entries = [
            ready(JobKind::IcmStore, 1000, 3),
            ready(JobKind::IcmStore, now - 1, 1),
            Entry::Unreadable(PathBuf::from("/s/checkpoints/bad.json"), "parse".into()),
        ];
        let lines = checkpoint_lines(&entries, now, Path::new("/s/log"));
        assert_eq!(lines[0].0, CheckLevel::Warn);
        assert!(lines[0].1.contains("3/3 attempts"), "{}", lines[0].1);
        assert!(lines[0].1.contains("/s/log"), "{}", lines[0].1);
        assert_eq!(lines[1].0, CheckLevel::Info);
        assert_eq!(lines[2].0, CheckLevel::Warn);
        assert!(
            lines[2]
                .1
                .contains("unreadable checkpoint /s/checkpoints/bad.json")
        );
    }
}
