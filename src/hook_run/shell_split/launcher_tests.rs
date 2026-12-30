//! Property tests for the launcher readers and the noise pass (#4353).

use super::noise::strip_noise;
use super::*;
use proptest::prelude::*;

/// Each segment of `command` as its words joined by a space.
fn segments_of(command: &str) -> Vec<String> {
    shell_segments(command)
        .unwrap()
        .into_iter()
        .map(|words| words.join(" "))
        .collect()
}

/// A script of one to three plain words. No word starts with a dash.
fn script() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9/._]{0,8}( [a-z][a-z0-9/._]{0,8}){0,2}"
}

proptest! {
    #[test]
    fn a_launcher_reader_never_panics(words in prop::collection::vec("\\PC{0,8}", 0..8)) {
        let _ = launched_command(&words);
        let _ = launchers::launcher_writes(&words);
        let _ = launchers::piped_script(None, &words);
    }

    /// `su` and `runuser` give the `-c` script in each form that `getopt` reads.
    #[test]
    fn a_su_script_is_read_in_every_form(
        program in prop_oneof![Just("su"), Just("runuser")],
        script in script(),
    ) {
        let forms = [
            format!("{program} -c '{script}' bob"),
            format!("{program} bob -c '{script}'"),
            format!("{program} -lc '{script}' bob"),
            format!("{program} -c'{script}' bob"),
            format!("{program} --command='{script}' bob"),
            format!("{program} --command '{script}' bob"),
            format!("{program} --session-command '{script}' bob"),
            format!("{program} -s /bin/sh -c '{script}' bob"),
        ];
        for form in forms {
            prop_assert!(segments_of(&form).contains(&script), "{form}");
        }
    }

    /// The value of another option is not a script.
    #[test]
    fn the_value_of_another_su_option_is_not_a_script(shell in "/[a-z]{1,8}/[a-z]{1,8}") {
        let command = format!("su -s {shell} bob");
        prop_assert_eq!(segments_of(&command).len(), 1);
    }

    #[test]
    fn a_flock_script_is_read_before_and_after_the_lock_file(
        script in script(),
        lock in "[a-z]{1,8}",
        wait in 1_u8..100,
    ) {
        let forms = [
            format!("flock {lock} -c '{script}'"),
            format!("flock -c '{script}' {lock}"),
            format!("flock -w {wait} {lock} -c '{script}'"),
            format!("flock -x --timeout {wait} {lock} --command '{script}'"),
        ];
        for form in forms {
            prop_assert!(segments_of(&form).contains(&script), "{form}");
        }
    }

    /// `flock FILE COMMAND` runs the command without a shell, so no script is read from it.
    #[test]
    fn a_flock_command_gives_no_script(lock in "[a-z]{1,8}", name in "[a-z]{1,8}") {
        prop_assert!(launched_command(&[
            "flock".into(), lock, name
        ]).is_none());
    }

    #[test]
    fn a_watch_command_is_read_after_its_value_options(
        script in script(),
        interval in 1_u8..100,
    ) {
        let forms = [
            format!("watch {script}"),
            format!("watch -n {interval} {script}"),
            format!("watch -n {interval} -q {interval} {script}"),
            format!("watch --interval={interval} {script}"),
            format!("watch -d -- {script}"),
        ];
        for form in forms {
            prop_assert!(segments_of(&form).contains(&script), "{form}");
        }
    }

    #[test]
    fn an_ssh_command_is_read_after_the_host(
        script in script(),
        port in 1_u16..65535,
        host in "[a-z]{1,8}",
    ) {
        let forms = [
            format!("ssh {host} {script}"),
            format!("ssh -p {port} {host} {script}"),
            format!("ssh -p{port} -i key -o BatchMode=yes {host} {script}"),
            format!("ssh -vvv {host} {script}"),
        ];
        for form in forms {
            prop_assert!(segments_of(&form).contains(&script), "{form}");
        }
        prop_assert_eq!(segments_of(&format!("ssh -p {port} {host}")).len(), 1);
    }

    #[test]
    fn an_ssh_local_command_option_is_read(
        script in script(),
        option in prop_oneof![
            Just("ProxyCommand"),
            Just("LocalCommand"),
            Just("KnownHostsCommand"),
            Just("proxycommand"),
        ],
    ) {
        let command = format!("ssh -o '{option}={script}' host");
        prop_assert!(segments_of(&command).contains(&script), "{command}");
    }

    #[test]
    fn a_trap_script_is_the_first_operand_after_the_options(
        script in script(),
        signal in "[A-Z]{3,6}",
    ) {
        let forms = [
            format!("trap '{script}' {signal}"),
            format!("trap -- '{script}' {signal}"),
        ];
        for form in forms {
            prop_assert!(segments_of(&form).contains(&script), "{form}");
        }
        prop_assert_eq!(segments_of(&format!("trap - {signal}")).len(), 1);
    }

    /// The `script` command of BSD and macOS runs its words after the log file.
    #[test]
    fn a_script_log_file_is_written_and_its_command_is_read(
        log in "/[a-z]{1,8}/[a-z]{1,8}",
        // The prefix keeps the name from being a wrapper such as `env`, which is skipped.
        name in "zz[a-z]{1,6}",
    ) {
        let words: Vec<String> = ["script", "-q", log.as_str(), name.as_str()]
            .iter()
            .map(|word| (*word).to_owned())
            .collect();
        prop_assert_eq!(launchers::launcher_writes(&words), vec![log.clone()]);
        // The wrapper skip leaves the command word as the program of the segment.
        prop_assert_eq!(program_words(&words).first().copied(), Some(name.as_str()));
    }

    /// The text that `echo` prints is a script for the shell after it.
    #[test]
    fn echoed_text_is_a_script_for_a_piped_shell(
        script in script(),
        shell in prop::sample::select(SHELLS.to_vec()),
    ) {
        let command = format!("echo '{script}' | {shell}");
        prop_assert!(segments_of(&command).contains(&script), "{command}");
        let none = format!("echo '{script}' | {shell} -c cat");
        prop_assert!(!segments_of(&none).contains(&script), "{none}");
    }

    /// The body of a heredoc for a data program goes, and the line after it stays.
    #[test]
    fn a_data_heredoc_body_is_removed(
        body in prop::collection::vec("[a-df-z '\"$#]{0,12}", 0..4),
        quoted in any::<bool>(),
    ) {
        let delimiter = if quoted { "'E'" } else { "E" };
        let text = format!("cat <<{delimiter}\n{}\nE\nls", body.join("\n"));
        let stripped = strip_noise(&text).unwrap();
        prop_assert!(stripped.starts_with(&format!("cat <<{delimiter}\n")), "{stripped:?}");
        prop_assert!(stripped.ends_with("ls"), "{stripped:?}");
        prop_assert!(!stripped.contains('#'), "{stripped:?}");
    }

    /// The body of a heredoc that a shell reads stays whole.
    #[test]
    fn a_shell_heredoc_body_stays(body in prop::collection::vec("[a-df-z ]{1,12}", 1..4)) {
        let text = format!("sh <<'E'\n{}\nE\nls", body.join("\n"));
        prop_assert_eq!(strip_noise(&text).unwrap(), text);
    }

    /// A comment that the pass removes is gone for good, and what is left has no more to remove.
    #[test]
    fn the_pass_is_idempotent(text in "[a-z #'\"\n$(){}`;|&<>-]{0,40}") {
        if let Ok(once) = strip_noise(&text) {
            prop_assert_eq!(strip_noise(&once).unwrap(), once);
        }
    }
}
