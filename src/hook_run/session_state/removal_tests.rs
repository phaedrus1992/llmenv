use super::removal_error_to_log;
use std::io::{Error, ErrorKind};

#[test]
fn a_removal_that_succeeds_or_finds_nothing_logs_nothing() {
    assert!(removal_error_to_log(Ok(())).is_none());
    assert!(removal_error_to_log(Err(Error::from(ErrorKind::NotFound))).is_none());
}

#[test]
fn any_other_removal_error_is_returned_to_log() {
    let logged = removal_error_to_log(Err(Error::from(ErrorKind::PermissionDenied)));
    assert_eq!(logged.map(|e| e.kind()), Some(ErrorKind::PermissionDenied));
}
