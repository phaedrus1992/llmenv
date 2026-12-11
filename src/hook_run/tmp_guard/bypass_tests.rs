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

/// A `#` inside backticks does not end the backtick pair, so the command after the pair is still
/// read. Quotes inside the pair hide a `#` from the comment rule.
#[test]
fn a_hash_inside_backticks_does_not_hide_the_rest() {
    let denied = [
        "echo `true #` > /tmp/x",
        "echo `echo ' # '` > /tmp/x",
        "x=`echo \"a #b\"`; touch /tmp/x",
        "x=`echo 'a #b'`; touch /tmp/x",
        "x=`echo a # note\n`; touch /tmp/x",
        "echo `echo \\`true #\\``; touch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// A data program that feeds a process substitution can hand its heredoc to a shell.
#[test]
fn a_heredoc_that_feeds_a_process_substitution_is_read() {
    let denied = [
        "cat <<EOF > >(sh)\ntouch /tmp/pwn\nEOF",
        "cat <<EOF | tee >(bash)\ntouch /tmp/pwn\nEOF",
        "cat <<'EOF' | tee >(bash)\ntouch /tmp/pwn\nEOF",
        "tee >(sh) <<EOF\ntouch /tmp/pwn\nEOF",
        "git -c alias.x='!sh' x <<EOF\ntouch /tmp/pwn\nEOF",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// BSD and macOS `script FILE COMMAND` runs its command with no `-c`, and it writes FILE.
#[test]
fn script_without_a_dash_c_runs_its_command_and_writes_its_log() {
    let denied = [
        "script -q /dev/null touch /tmp/x",
        "script -q /tmp/log",
        "script -q /tmp/log ls",
        "script -a -t 0 /tmp/log ls",
        "script -O /tmp/out -c ls /dev/null",
        "script -I /tmp/in /dev/null",
        "script --log-out=/tmp/out /dev/null",
        "script --log-timing /tmp/t /dev/null",
        "script -T /tmp/t -c ls /dev/null",
        "sudo script -q /dev/null touch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
    for command in [
        "script -q /dev/null ls /tmp",
        "script -c ls /dev/null",
        "script",
    ] {
        assert_eq!(bash(command), None, "denied: {command:?}");
    }
}

/// `su` and `runuser` also run `--session-command`, and `ssh` runs the local command of more options
/// than `ProxyCommand`. `watch` takes more value options than `-n`.
#[test]
fn more_launcher_forms_are_read() {
    let denied = [
        "su --session-command 'touch /tmp/x' root",
        "su --session-command='touch /tmp/x' root",
        "su --ses='touch /tmp/x' root",
        "runuser --session-command 'touch /tmp/x' bob",
        "ssh -o 'KnownHostsCommand=touch /tmp/x' host",
        "ssh -oKnownHostsCommand='touch /tmp/x' host",
        "watch -q 3 touch /tmp/x",
        "watch -n 5 -q 3 touch /tmp/x",
        "watch --equexit 3 touch /tmp/x",
        "watch --interval=5 touch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// A shell that reads its commands from standard input runs the text that `echo` or `printf` before
/// it prints, and the text of a here string.
#[test]
fn text_piped_to_a_shell_is_read_as_commands() {
    let denied = [
        "echo 'touch /tmp/pwn' | sh",
        "echo touch /tmp/pwn | bash",
        "echo -n 'touch /tmp/pwn' | sh -s",
        "printf '%s\\n' 'touch /tmp/pwn' | bash",
        "printf 'touch /tmp/a\\ntouch /tmp/b' | sh",
        "echo 'echo hi > /tmp/pwn' | sudo sh",
        "sh <<< 'touch /tmp/pwn'",
        "bash <<<\"touch /tmp/pwn\"",
        "echo hi; echo 'touch /tmp/pwn' | zsh",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
    for command in [
        "echo 'ls /tmp' | sh",
        "echo hi | sh -c 'cat'",
        "echo 'touch /tmp/x' | cat",
        "echo hi | sh script.sh",
    ] {
        assert_eq!(bash(command), None, "denied: {command:?}");
    }
}

/// A process substitution after a redirect or a pipe is a command. `space_redirects` must not put a
/// space between the `>` and the `(`.
#[test]
fn a_process_substitution_that_runs_a_write_is_read() {
    let denied = [
        "echo hi > >(tee /tmp/x)",
        "echo hi >>(tee /tmp/x)",
        "tee >(cat > /tmp/x) < /dev/null",
        "cat <(touch /tmp/x)",
        "echo hi | tee >(touch /tmp/x)",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
    assert_eq!(bash("echo hi > >(cat)"), None);
}

/// Nested backticks use escaped inner backticks. The inner pair is a command too.
#[test]
fn a_nested_backtick_pair_is_read() {
    let denied = [
        "echo `echo \\`touch /tmp/x\\``",
        "x=\"`echo \\`touch /tmp/x\\``\"",
        "echo `echo \\`true\\`; touch /tmp/x`",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// An ANSI-C string that the decoder cannot read still ends at its first unescaped quote.
#[test]
fn an_undecodable_ansi_c_string_keeps_the_quote_state() {
    let denied = [
        "echo $'\\777' 'a '>/tmp/x",
        "echo $'it\\'s \\777' 'a '>/tmp/x",
        "echo $'\\777\\'' \"a \">/tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}

/// A `#` inside `${...}` is part of the expansion, so a substitution after it still runs.
#[test]
fn a_hash_inside_a_parameter_expansion_is_not_a_comment() {
    let denied = [
        "echo ${x:- #$(touch /tmp/x)}",
        "echo ${x:- # } $(touch /tmp/x)",
        "echo ${x#a #b}; touch /tmp/x",
    ];
    for command in denied {
        assert!(bash(command).is_some(), "allowed: {command:?}");
    }
}
