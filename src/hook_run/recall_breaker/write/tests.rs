//! Tests of the write breaker.

use super::*;
use crate::hook_run::recall_breaker::{FAILURE_THRESHOLD, Skipped, State, load};
use std::time::Duration;

/// A timeout from a real request: the server accepts the connection and never answers.
async fn timeout_error() -> anyhow::Error {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(50))
        .build()
        .unwrap();
    let err = client.get(url).send().await.unwrap_err();
    anyhow::Error::new(err).context("POST for icm_memory_store")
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

#[tokio::test]
async fn the_write_breaker_does_not_share_state_with_the_recall_breaker() {
    let dir = tempfile::tempdir().unwrap();
    assert_ne!(
        path_in(dir.path()),
        dir.path().join(crate::hook_run::recall_breaker::STATE_FILE)
    );
}
