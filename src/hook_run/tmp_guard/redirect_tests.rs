//! Redirect tests for the tmp guard: a `>` joined to its target, a quoted or relative `>`, and the
//! descriptor copies such as `2>&1` and `>&2` (#4305).

use super::tests::{RULE, bash, bash_in_session};

#[test]
fn a_redirect_joined_to_the_word_before_it_is_denied() {
    let denied = [
        "echo hi>/tmp/x",
        "echo hi>>/tmp/x",
        "ls>/tmp/x",
        "cmd 2>/tmp/err",
        "cmd>|/tmp/x",
        "exec 3<>/tmp/x",
        "exec {fd}>/tmp/x",
        "echo \"a b\">/tmp/x",
        "echo a>b>/tmp/x",
        "(cd repo;ls>/tmp/x)",
    ];
    for command in denied {
        let reason = bash(command).unwrap_or_else(|| panic!("allowed: {command}"));
        assert!(reason.contains(RULE), "{command}: {reason}");
    }
}

#[test]
fn a_quoted_or_relative_redirect_sign_is_not_a_redirect_to_tmp() {
    let allowed = [
        "echo \"a>/tmp/x\"",
        "echo 'a>/tmp/x'",
        "echo a\\>/tmp/x",
        "echo hi>out.txt",
        "echo hi>\"$TMPDIR/x\"",
        "cmd 2>&1",
        "cmd >&2",
        "[ 3 -gt 2 ] && echo ok",
    ];
    for command in allowed {
        assert_eq!(bash_in_session(command), None, "denied: {command}");
    }
}

/// `cd /tmp/work` sets the directory that a relative target resolves against. A descriptor copy
/// such as `2>&1` writes no file, so it is allowed there (#4305).
#[test]
fn a_descriptor_copy_under_a_tmp_directory_is_allowed() {
    let allowed = [
        "cd /tmp/work && make 2>&1",
        "cd /tmp/work && make >&2",
        "cd /tmp/work && make 2>&-",
        "cd /tmp/work && make >&-",
    ];
    for command in allowed {
        assert_eq!(
            bash(command),
            None,
            "denied: {command}: {:?}",
            bash(command)
        );
    }
}

/// A `>&` that names a file is still a write, so it stays denied under `/tmp` (#4305).
#[test]
fn a_redirect_to_a_file_after_the_ampersand_is_still_denied() {
    let denied = [
        "cd /tmp/work && make >&out.log",
        "cd /tmp/work && make &>out.log",
        "cd /tmp/work && make >&/tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command}");
    }
}
