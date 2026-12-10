//! The subcommand words of a `gh` or `git` call, read past their global options. Also the test
//! for a commit or a pull request that starts a segment.

use super::{program, program_words};

/// The first two subcommand words of a `gh` call. A `-R` or `--repo` value is skipped with its flag.
pub(super) fn gh_subcommands<'a>(tail: &[&'a str]) -> Vec<&'a str> {
    let mut iter = tail.iter();
    let mut subcommands: Vec<&str> = Vec::new();
    while let Some(word) = iter.next() {
        match *word {
            "-R" | "--repo" => {
                iter.next();
            }
            w if w.starts_with('-') => {}
            w => subcommands.push(w),
        }
        if subcommands.len() == 2 {
            break;
        }
    }
    subcommands
}

/// The global options of `git` that take a value in the next word, before the subcommand. `-C`
/// is separate, because it also moves the working folder.
pub(crate) const GIT_GLOBAL_VALUE_OPTIONS: [&str; 8] = [
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
    "--config-env",
    "--attr-source",
    "--super-prefix",
];

/// The first subcommand word of a `git` call. The value of a global option is skipped with its
/// flag, so `git --namespace x commit` still names `commit`.
pub(super) fn git_subcommand<'a>(tail: &[&'a str]) -> Option<&'a str> {
    let mut iter = tail.iter();
    while let Some(word) = iter.next() {
        match *word {
            "-C" => {
                iter.next();
            }
            w if GIT_GLOBAL_VALUE_OPTIONS.contains(&w) => {
                iter.next();
            }
            w if w.starts_with('-') => {}
            w => return Some(w),
        }
    }
    None
}

/// Whether one segment starts a commit or a pull request.
pub(super) fn starts_commit_or_pr(words: &[String]) -> bool {
    let words = program_words(words);
    let Some((first, tail)) = words.split_first() else {
        return false;
    };
    match program(first) {
        "gh" => gh_subcommands(tail) == ["pr", "create"],
        "git" => git_subcommand(tail) == Some("commit"),
        _ => false,
    }
}
