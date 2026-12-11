//! Tmp guard tests for a write that hides behind a launcher, a comment, a heredoc, or a quote
//! inside a substitution (#4353).

use super::tests::bash;

/// A program that runs a script word as shell code gives its script to the guard, quoted or not.
#[test]
fn a_launcher_script_is_read_as_a_command() {
    let denied = [
        "trap '> /tmp/x' EXIT",
        "trap '>/tmp/x' EXIT",
        "trap -- '> /tmp/x' EXIT",
        "trap 'echo hi > /tmp/x' INT TERM",
        "trap \"touch /tmp/x\" EXIT",
        "su -c '> /tmp/x' root",
        "su root -c 'touch /tmp/x'",
        "su -lc 'touch /tmp/x' root",
        "su --command='touch /tmp/x' root",
        "su --command 'touch /tmp/x' root",
        "runuser -u bob -- touch /tmp/x",
        "runuser -c '> /tmp/x' bob",
        "runuser -l bob -c 'echo hi > /tmp/x'",
        "script -c '> /tmp/x' /dev/null",
        "script -qc 'touch /tmp/x' /dev/null",
        "script --command 'touch /tmp/x' /dev/null",
        "flock /tmp/lock -c 'touch /tmp/x'",
        "flock lock -c '> /tmp/x'",
        "flock --command 'touch /tmp/x' lock",
        "flock -x lock touch /tmp/x",
        "watch '> /tmp/x'",
        "watch -n 5 'echo hi > /tmp/x'",
        "watch -n5 touch /tmp/x",
        "watch -x touch /tmp/x",
        "ssh host '> /tmp/x'",
        "ssh -p 22 host 'touch /tmp/x'",
        "ssh -i key -o BatchMode=yes user@host echo hi '>' /tmp/x",
        "ssh host touch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command}");
    }
}

/// A launcher whose script writes nowhere under a temp root stays allowed.
#[test]
fn a_launcher_script_that_writes_elsewhere_is_allowed() {
    let allowed = [
        "trap 'rm -f \"$TMPDIR/x\"' EXIT",
        "trap - EXIT",
        "trap -l",
        "trap -p",
        "su -c 'ls /tmp' root",
        "su - root",
        "flock lock -c 'ls /tmp'",
        "watch -n 5 ls /tmp",
        "ssh host ls /tmp",
        "ssh -p 22 host",
    ];
    for command in allowed {
        assert_eq!(bash(command), None, "denied: {command}");
    }
}

/// A quote inside `$(...)` is closed by the substitution, so it does not change the quote state of
/// the text after it.
#[test]
fn a_quote_inside_a_substitution_does_not_hide_a_later_redirect() {
    let denied = [
        "echo \"$(echo '\"')\" \"a \">/tmp/x",
        "echo \"$(echo '\"')\" 'a '>/tmp/x",
        "echo \"`echo '\"'`\" \"a \">/tmp/x",
        "echo \"$(echo \"$(echo '\"')\")\" \"a \">/tmp/x",
        "echo \"$(echo \\\")\" \"a \">/tmp/x",
        "echo \"$(echo ')')\" \"a \">/tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command}");
    }
}

/// A `#` comment ends at the newline, so a quote in it does not change how the next line is read.
#[test]
fn a_comment_does_not_change_the_next_line() {
    let denied = [
        "true # don't\necho hi>/tmp/x",
        "true # a \" mark\necho hi>/tmp/x",
        "true # don't\ntouch /tmp/x",
        "echo a # don't\n> /tmp/x",
        "echo a;# don't\ntouch /tmp/x",
        "echo $(true # don't\n) hi>/tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// A `#` that is not at the start of a word is not a comment.
#[test]
fn a_hash_inside_a_word_is_not_a_comment() {
    let denied = [
        "echo a#b; touch /tmp/x",
        "echo $# ; touch /tmp/x",
        "echo ${#PATH}; touch /tmp/x",
        "echo '# x'; touch /tmp/x",
        "echo \"# x\"; touch /tmp/x",
        "echo \\# x; touch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// A comment hides nothing that the shell runs, so text after it on the same line is not a write.
#[test]
fn text_inside_a_comment_is_not_a_write() {
    let allowed = [
        "ls # touch /tmp/x",
        "ls # echo hi > /tmp/x",
        "ls # don't touch /tmp/x\nls",
    ];
    for command in allowed {
        assert_eq!(bash(command), None, "denied: {command:?}");
    }
}

/// The body of a heredoc that feeds a data program is text. A quote in it does not change how
/// the lines after the heredoc are read.
#[test]
fn a_heredoc_body_does_not_change_the_lines_after_it() {
    let denied = [
        "cat <<EOF\ndon't\nEOF\necho hi>/tmp/x",
        "cat <<'EOF'\ndon't\nEOF\ntouch /tmp/x",
        "cat <<\"EOF\"\ndon't\nEOF\ntouch /tmp/x",
        "cat <<\\EOF\ndon't\nEOF\ntouch /tmp/x",
        "cat <<-EOF\n\tdon't\n\tEOF\ntouch /tmp/x",
        "git commit -F - <<EOF\ndon't\nEOF\ntouch /tmp/x",
        "cat <<A <<B\ndon't\nA\nit's\nB\ntouch /tmp/x",
        "cat <<EOF\n# don't\nEOF\ntouch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// A data heredoc holds no command, so a write path in its text is not a write.
#[test]
fn text_inside_a_data_heredoc_is_not_a_write() {
    let allowed = [
        "cat <<'EOF'\ntouch /tmp/x\nEOF",
        "cat <<EOF\necho hi > /tmp/x\nEOF",
        "git commit -F - <<EOF\ndon't write > /tmp/x\nEOF",
    ];
    for command in allowed {
        assert_eq!(bash(command), None, "denied: {command:?}");
    }
}

/// An unquoted heredoc expands `$(...)`, so a substitution in its body runs.
#[test]
fn a_substitution_in_an_unquoted_heredoc_body_runs() {
    let denied = [
        "cat <<EOF\n$(touch /tmp/x)\nEOF",
        "cat <<EOF\nhi `touch /tmp/x` there\nEOF",
        "cat <<EOF\nit's $(echo hi >/tmp/x)\nEOF",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
    assert_eq!(bash("cat <<'EOF'\n$(touch /tmp/x)\nEOF"), None);
}

/// A heredoc that a shell reads is a script, so its body is read as commands.
#[test]
fn a_heredoc_body_that_a_shell_runs_is_read_as_commands() {
    let denied = [
        "bash <<EOF\ntouch /tmp/x\nEOF",
        "sh <<'EOF'\necho hi > /tmp/x\nEOF",
        "cat <<EOF | sh\ntouch /tmp/x\nEOF",
        "cat <<'EOF' | bash -s\n> /tmp/x\nEOF",
        "sudo bash <<EOF\ntouch /tmp/x\nEOF",
        "ssh host <<EOF\ntouch /tmp/x\nEOF",
        "eval \"$(cat <<'EOF'\ntouch /tmp/x\nEOF\n)\"",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// `<<` in arithmetic is a shift and not a heredoc.
#[test]
fn a_shift_is_not_a_heredoc() {
    assert!(bash("echo $((1<<2)); touch /tmp/x").is_some());
    assert!(bash("x=$((1 << 2))\ntouch /tmp/x").is_some());
    assert!(bash("cat <<< 'a'; touch /tmp/x").is_some());
}
