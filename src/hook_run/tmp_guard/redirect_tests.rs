//! Redirect tests for the tmp guard: a `>` joined to its target, a quoted or relative `>`, and the
//! descriptor copies such as `2>&1` and `>&2` (#4305).

use proptest::prelude::*;

use super::redirects::redirect_target;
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
        let reason = bash(command);
        assert_eq!(reason, None, "denied: {command}");
    }
}

/// An escaped or quoted `>` is text, not a redirect. The `&` after it ends the command, so the
/// next command still runs and the guard must read it (#4305).
#[test]
fn a_literal_gt_before_an_ampersand_does_not_hide_the_next_command() {
    let denied = [
        "echo \\>& touch /tmp/x",
        "echo \\>&touch /tmp/x",
        "echo \">\"&tee /tmp/x",
        "echo '>'& tee /tmp/x",
        "echo a\\>&cp f /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command}");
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

/// A quoted or escaped `>` that starts a word is an argument, such as a search pattern (#4331).
#[test]
fn a_quoted_redirect_sign_as_an_argument_is_allowed() {
    let allowed = [
        "cd /tmp/work && rg '>&' src",
        "cd /tmp/work && rg \">&\" src",
        "cd /tmp/work && rg \\>\\& src",
        "cd /tmp/work && git grep '>' src",
        "cd /tmp/work && git grep -e '2>' -- src",
        "cd /tmp/work && rg '>>' src",
        "cd /tmp/work && rg 2'>' src",
        "rg '>/tmp/x' src",
        "echo '>' /tmp/x",
        "cd /tmp/work && sh -c \"rg '>&' src\"",
        "cd /tmp/work && find . -exec rg '>' src \\;",
    ];
    for command in allowed {
        assert_eq!(bash(command), None, "denied: {command}");
    }
}

/// The operator decides, so a quoted target after an unquoted operator is still a write, and so is
/// an operator that reaches a second shell (#4331).
#[test]
fn an_unquoted_redirect_with_a_quoted_part_is_still_denied() {
    let denied = [
        "cd /tmp/work && cmd >& src",
        "cd /tmp/work && cmd >&'src'",
        "cmd >'/tmp/x'",
        "cmd > \"/tmp/x\"",
        "cmd 2\"\">/tmp/x",
        "''>/tmp/x",
        "eval echo '>' /tmp/x",
        "eval '>/tmp/x'",
        "sh -c '>/tmp/x'",
        "bash -c \"> /tmp/x\"",
        "env -S '>/tmp/x'",
        "dash -c '>/tmp/x'",
        "ksh -c '>/tmp/x'",
        "sh -c 'echo hi>/tmp/x'",
        "eval 'echo hi>/tmp/x'",
        "bash -c \"sh -c 'ls>/tmp/x'\"",
        "rg '>' src > /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command}");
    }
}

proptest! {
    #[test]
    fn a_quoted_pattern_that_starts_with_a_redirect_sign_is_allowed(
        pattern in ">[>&|a-z/ ]{0,10}",
    ) {
        let command = format!("cd /tmp/work && rg '{pattern}' src");
        prop_assert_eq!(bash(&command), None);
    }

    #[test]
    fn a_redirect_gives_its_target_joined_or_in_the_next_word(
        fd in "[0-9]{0,2}",
        op in prop_oneof![Just(">"), Just(">>"), Just(">|"), Just(">&")],
        target in "[a-z/][a-z/._]{0,10}",
    ) {
        let joined = [format!("{fd}{op}{target}")];
        prop_assert_eq!(redirect_target(&joined, 0, None), Some(target.as_str()));
        let split = [format!("{fd}{op}"), target.clone()];
        prop_assert_eq!(redirect_target(&split, 0, None), Some(target.as_str()));
        let next_segment = [format!("{fd}{op}")];
        prop_assert_eq!(
            redirect_target(&next_segment, 0, Some(target.as_str())),
            Some(target.as_str())
        );
    }

    /// `>&N` and `>&-` copy or close a descriptor and write no file, so they give no target
    /// (#4305).
    #[test]
    fn a_descriptor_copy_gives_no_target(
        fd in "[0-9]{0,2}",
        target in prop_oneof!["[0-9]{1,3}", Just("-".to_string())],
    ) {
        let word = [format!("{fd}>&{target}")];
        prop_assert_eq!(redirect_target(&word, 0, Some("/tmp/x")), None);
    }

    /// `>&` followed by text that is neither a number nor `-` names a file, so it is a write.
    #[test]
    fn a_redirect_to_a_name_after_the_ampersand_is_a_target(
        target in "[a-z/][a-z/._]{0,10}",
    ) {
        let word = [format!(">&{target}")];
        prop_assert_eq!(redirect_target(&word, 0, None), Some(target.as_str()));
    }

    #[test]
    fn a_word_that_does_not_start_with_a_redirect_gives_no_target(
        word in "[a-zA-Z_./-][ -~]{0,20}",
    ) {
        let words = [word];
        prop_assert_eq!(redirect_target(&words, 0, Some("/tmp/x")), None);
    }

    #[test]
    fn the_redirect_parser_never_panics(word in "\\PC{0,24}", next in "\\PC{0,8}") {
        let words = [word];
        let _ = redirect_target(&words, 0, Some(next.as_str()));
    }
}
