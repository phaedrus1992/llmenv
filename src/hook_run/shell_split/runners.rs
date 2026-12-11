//! What a program does with its arguments: run them as shell code, or read them as text.

use super::{program, program_words, subcommands::git_subcommand};

/// The shells whose `-c` argument is a script.
pub(crate) const SHELLS: [&str; 8] = ["sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "fish"];

/// Whether the program of a segment only searches for its arguments. Any other program may run an
/// argument as shell code, as `trap` and `su -c` do (#4331).
pub(crate) fn is_text_search(words: &[String]) -> bool {
    let words = program_words(words);
    let Some((first, tail)) = words.split_first() else {
        return false;
    };
    match program(first) {
        "rg" | "grep" | "egrep" | "fgrep" => true,
        "git" => git_subcommand(tail) == Some("grep"),
        _ => false,
    }
}

/// The script that a shell runs with `-c`: the first operand after the options. The flag may sit in
/// a cluster, as in `bash -lc`. An option that takes a value, such as `-o pipefail`, skips its
/// value. A long option such as `--noclobber` is not a cluster, and a script file has no `-c`.
pub(super) fn shell_script<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut rest = args.iter();
    let mut runs_string = false;
    while let Some(arg) = rest.next() {
        if *arg == "--" {
            return rest.next().copied().filter(|_| runs_string);
        }
        let Some(flags) = arg.strip_prefix(['-', '+']) else {
            return runs_string.then_some(*arg);
        };
        let short = !flags.starts_with('-');
        runs_string |= arg.starts_with('-') && short && flags.contains('c');
        let takes_value =
            matches!(*arg, "--rcfile" | "--init-file") || (short && flags.ends_with(['o', 'O']));
        if takes_value {
            rest.next();
        }
    }
    None
}
