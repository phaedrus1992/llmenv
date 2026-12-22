//! A job is sent from the checkpoint that the run reads under the job lock.

use std::collections::{HashSet, VecDeque};

use super::super::corrupt::CorruptJobs;
use super::super::tests::queue_at_with_id;
use super::{Drained, Run};
use crate::hook_run::checkpoint::{self, JobKind};
use crate::hook_run::job_lock;

#[test]
fn the_record_gets_the_attempts_that_a_record_child_wrote_before_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let job = queue_at_with_id(dir.path(), "2026-12-04T04:00:01Z", "id-1");
    let held = job_lock::take_unfinished(&job, JobKind::SessionLogRecord)
        .unwrap()
        .unwrap();
    // A record child of the same job failed after the listing, and counted an attempt.
    checkpoint::update(&job, |j| j.attempts = 2).unwrap();
    let mut sent = None;
    let mut record = |checkpoint: &checkpoint::Checkpoint, _payload| {
        sent = Some(checkpoint.attempts);
        Ok(())
    };
    let mut run = Run {
        state_dir: dir.path(),
        record: &mut record,
        queue: VecDeque::new(),
        seen: HashSet::new(),
        dropped: checkpoint::DroppedJobs::new(),
        corrupt: CorruptJobs::new(),
        done: Drained::default(),
    };

    assert!(run.send(&job, held).is_ok());

    assert_eq!(sent, Some(2));
}
