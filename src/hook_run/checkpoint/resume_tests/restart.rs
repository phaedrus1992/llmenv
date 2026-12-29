//! The restart of one stale checkpoint.

use super::super::restart::{RestartFailures, restart};
use super::super::tests::cp;
use super::super::*;

/// #4640: the new try keeps a change that the job made after the pass listed it.
#[test]
fn restart_keeps_a_change_made_after_the_listing() {
    let dir = tempfile::tempdir().unwrap();
    let mut listed = cp(JobKind::IcmStore, 1);
    listed.started_at = 1000;
    listed.attempts = 2;
    let path = write(dir.path(), &listed).unwrap().unwrap();
    // A slow child gives its attempt back after the listing.
    update(&path, |job| {
        job.phase = "summarized".to_string();
        job.attempts = 1;
    })
    .unwrap();
    let mut failed = RestartFailures::new();

    let mut spawned = 0;

    let started = restart(
        &path,
        &listed,
        5000,
        &mut |job, _| {
            spawned = job.attempts;
            Ok(())
        },
        &mut failed,
    );

    assert!(started);
    let stored = load(&path).unwrap();
    assert_eq!(
        (stored.phase.as_str(), stored.attempts, stored.started_at),
        ("summarized", 2, 5000)
    );
    assert_eq!(spawned, 2);
}
