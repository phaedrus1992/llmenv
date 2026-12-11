//! Tests for the removal of comments and heredoc bodies, and for the launchers (#4353). The
//! commit gate, the cd guard, and the slippage check all read commands through `shell_segments`,
//! so the tests read it directly.

use super::noise::strip_noise;
use super::*;
use proptest::prelude::*;

fn boundary(command: &str) -> Option<&'static str> {
    step_boundary(command).unwrap()
}

fn words_of(command: &str) -> Vec<String> {
    shell_segments(command)
        .unwrap()
        .into_iter()
        .map(|words| words.join(" "))
        .collect()
}

#[test]
fn a_comment_is_removed_up_to_the_newline() {
    assert_eq!(strip_noise("ls # a\nls").unwrap(), "ls \nls");
    assert_eq!(strip_noise("# only").unwrap(), "");
    assert_eq!(strip_noise("ls;# a\nls").unwrap(), "ls;\nls");
}

#[test]
fn a_hash_that_does_not_start_a_word_stays() {
    for text in [
        "echo a#b",
        "echo $#",
        "echo ${#x}",
        "echo '# x'",
        "echo \"# x\"",
        "echo \\# x",
        "echo $'# x'",
        "echo \"$(echo '#')\"",
        "echo $((1#2))",
    ] {
        assert_eq!(strip_noise(text).unwrap(), text, "changed: {text}");
    }
}

#[test]
fn a_comment_inside_a_substitution_ends_at_its_newline() {
    assert_eq!(
        strip_noise("echo $(true # it's\n ls)").unwrap(),
        "echo $(true \n ls)"
    );
    assert_eq!(
        strip_noise("echo `true # a\n ls`").unwrap(),
        "echo `true \n ls`"
    );
}

#[test]
fn a_quote_inside_an_ansi_c_string_does_not_end_it() {
    let text = "echo $'it\\'s # not a comment'";
    assert_eq!(strip_noise(text).unwrap(), text);
}

#[test]
fn the_body_of_a_data_heredoc_is_removed() {
    assert_eq!(
        strip_noise("cat <<'E'\nit's\nE\nls").unwrap(),
        "cat <<'E'\nls"
    );
    assert_eq!(
        strip_noise("cat <<-E\n\tit's\n\tE\nls").unwrap(),
        "cat <<-E\nls"
    );
    assert_eq!(strip_noise("cat <<E\nit's\nE\nls").unwrap(), "cat <<E\nls");
}

#[test]
fn an_unquoted_heredoc_body_keeps_its_substitutions() {
    assert_eq!(
        strip_noise("cat <<E\na $(ls) b `pwd`\nE").unwrap(),
        "cat <<E\n: $(ls) `pwd`\n"
    );
    assert_eq!(strip_noise("cat <<E\n\\$(ls)\nE").unwrap(), "cat <<E\n");
}

#[test]
fn a_heredoc_that_may_run_keeps_its_body() {
    for text in [
        "sh <<E\nls\nE",
        "cat <<E | sh\nls\nE",
        "cat <<E; sh\nls\nE",
        "<<E\nls\nE",
        "python3 <<E\nls\nE",
    ] {
        assert_eq!(strip_noise(text).unwrap(), text, "changed: {text:?}");
    }
}

#[test]
fn a_heredoc_that_is_not_a_heredoc_is_left_alone() {
    for text in [
        "cat <<< 'a'\nls",
        "echo $((1<<2))\nls",
        "(( x = 1 << 2 ))\nls",
        "echo \"<<E\"\nls",
        "cat <<\nls",
        "echo $(cat <<E\nit's\nE\n)",
    ] {
        assert_eq!(strip_noise(text).unwrap(), text, "changed: {text:?}");
    }
}

#[test]
fn a_missing_delimiter_line_ends_the_body_at_the_end_of_the_text() {
    assert_eq!(strip_noise("cat <<E\nit's\nls").unwrap(), "cat <<E\n");
}

#[test]
fn a_comment_inside_backticks_ends_at_the_closing_backtick() {
    assert_eq!(strip_noise("x=`ls # a`; ls").unwrap(), "x=`ls `; ls");
    assert_eq!(
        strip_noise("x=`ls # a\nls`; ls").unwrap(),
        "x=`ls \nls`; ls"
    );
}

#[test]
fn a_quote_inside_backticks_hides_a_hash() {
    for text in ["x=`echo \"a #b\"`; ls", "x=`echo 'a #b'`; ls"] {
        assert_eq!(strip_noise(text).unwrap(), text, "changed: {text}");
    }
}

#[test]
fn a_hash_inside_a_parameter_expansion_stays() {
    for text in ["echo ${x:- #a}", "echo ${x#a #b}", "echo \"${x:- #a}\" # c"] {
        let stripped = strip_noise(text).unwrap();
        assert!(
            stripped.starts_with(&text[..text.len().min(14)]),
            "{text} -> {stripped}"
        );
    }
    assert_eq!(
        strip_noise("echo ${x:- #a}; ls # c").unwrap(),
        "echo ${x:- #a}; ls "
    );
}

#[test]
fn a_heredoc_line_with_a_process_substitution_or_an_alias_keeps_its_body() {
    for text in [
        "cat <<E > >(sh)\nls\nE",
        "cat <<E | tee >(sh)\nls\nE",
        "tee <(sh) <<E\nls\nE",
        "git -c alias.x='!sh' x <<E\nls\nE",
    ] {
        assert_eq!(strip_noise(text).unwrap(), text, "changed: {text:?}");
    }
}

#[test]
fn a_backtick_pair_ends_at_an_unescaped_backtick() {
    use super::scan::take_backtick;
    let take = |text: &str| take_backtick(&mut text.chars().peekable());
    assert_eq!(take("ls` rest"), "ls");
    assert_eq!(take("echo \\`ls\\`` rest"), "echo `ls`");
    assert_eq!(take("echo \\\\ \\$x` rest"), "echo \\ $x");
    assert_eq!(take("echo '`' rest"), "echo '");
    assert_eq!(take("no closer"), "no closer");
}

#[test]
fn nesting_past_the_bound_fails_closed() {
    let within = format!("{}ls{}", "$(".repeat(32), ")".repeat(32));
    assert!(strip_noise(&within).is_ok());
    let past = format!("{}ls{}", "$(".repeat(33), ")".repeat(33));
    assert!(strip_noise(&past).is_err());
    assert!(shell_segments(&past).is_err());
}

#[test]
fn every_hook_reads_the_line_after_a_comment() {
    assert!(runs_commit_or_pr("true # don't\ngit commit -m x"));
    assert!(runs_commit_or_pr("echo 'a' # it's\ngit commit -m x"));
    assert_eq!(boundary("true # don't\ngit push"), Some("git push"));
    assert!(ends_with_substitution("ls && $(cd /x) # it's").unwrap());
}

#[test]
fn every_hook_reads_the_line_after_a_heredoc() {
    assert!(runs_commit_or_pr("cat <<EOF\ndon't\nEOF\ngit commit -m x"));
    assert!(runs_commit_or_pr(
        "cat <<'EOF'\ndon't\nEOF\ngit commit -m x"
    ));
    assert_eq!(
        boundary("cat <<EOF\ndon't\nEOF\ngit push"),
        Some("git push")
    );
}

#[test]
fn text_in_a_comment_or_a_data_heredoc_is_not_a_command() {
    assert!(!runs_commit_or_pr("ls # git commit"));
    assert!(!runs_commit_or_pr("cat <<'EOF'\ngit commit -m x\nEOF"));
    assert_eq!(boundary("cat <<'EOF'\ngit push\nEOF"), None);
}

#[test]
fn a_launcher_gives_its_script_as_segments() {
    let cases = [
        ("trap 'git commit -m x' EXIT", "git commit -m x"),
        ("su -c 'git push' root", "git push"),
        ("su root -c 'git push'", "git push"),
        ("su -lc 'git push' root", "git push"),
        ("su --command=\"git push\" root", "git push"),
        ("su -s /bin/sh root -c 'git push'", "git push"),
        ("runuser -l bob -c 'git push'", "git push"),
        ("script -qc 'git push' /dev/null", "git push"),
        ("flock lock -c 'git push'", "git push"),
        ("flock -w 5 lock -c 'git push'", "git push"),
        ("watch -n 5 git push", "git push"),
        ("ssh -p 22 host git push", "git push"),
        ("sudo su -c 'git push'", "git push"),
    ];
    for (command, inner) in cases {
        assert!(words_of(command).contains(&inner.to_owned()), "{command}");
    }
}

#[test]
fn a_launcher_with_no_script_gives_no_segments() {
    for command in [
        "trap - EXIT",
        "trap -l",
        "su - root",
        "su -s /bin/sh root",
        "flock lock ls",
        "flock -n 9",
        "watch",
        "ssh host",
        "ssh -p 22 host",
        "ssh -o StrictHostKeyChecking=no host",
    ] {
        assert_eq!(words_of(command).len(), 1, "{command}");
    }
}

#[test]
fn an_ssh_option_that_runs_a_local_command_gives_that_command() {
    for command in [
        "ssh -o 'ProxyCommand=git push' host",
        "ssh -oProxyCommand='git push' host",
        "ssh -o 'localcommand git push' host",
    ] {
        assert!(
            words_of(command).contains(&"git push".to_owned()),
            "{command}"
        );
    }
}

proptest! {
    /// A command with no `#`, `<<`, or quote of its own is not changed.
    #[test]
    fn a_plain_command_is_unchanged(text in "[a-z0-9 ;|&/._=-]{0,40}") {
        prop_assert_eq!(strip_noise(&text).unwrap(), text);
    }

    /// Without a heredoc the pass only removes text.
    #[test]
    fn the_pass_without_a_heredoc_never_grows_the_text(text in "[a-z #'\"\n$()`\\\\-]{0,40}") {
        if let Ok(out) = strip_noise(&text) {
            prop_assert!(out.len() <= text.len());
        }
    }

    #[test]
    fn the_pass_never_panics(text in "\\PC{0,60}") {
        let _ = strip_noise(&text);
    }
}
