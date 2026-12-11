//! Which heredocs hold text that no shell runs, and which parts of such a body the shell still
//! expands (#4353).

use std::iter::Peekable;
use std::str::Chars;

use super::scan::{take_backtick_raw, take_until_close};
use super::words::split_words;
use super::{program, program_words};

/// The programs that read a heredoc as data. A heredoc on a line that holds any other program may
/// be a script, so its body stays in the command.
const DATA_PROGRAMS: [&str; 26] = [
    ":",
    "true",
    "cat",
    "tee",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "wc",
    "sort",
    "uniq",
    "head",
    "tail",
    "cut",
    "tr",
    "jq",
    "git",
    "gh",
    "llmenv",
    "read",
    "mapfile",
    "readarray",
    "column",
    "base64",
    "diff",
    "comm",
];

/// Whether every command on `line` is a data program, so that a heredoc on the line is text. A
/// process substitution on the line can hand the heredoc to a shell, and a `git` alias can run it,
/// so either one makes the line not data.
pub(super) fn is_data_line(line: &str) -> bool {
    if line.contains(">(") || line.contains("<(") {
        return false;
    }
    let segments = split_words(line);
    !segments.is_empty()
        && segments.iter().all(|segment| {
            let is_data_program = program_words(&segment.words)
                .first()
                .is_some_and(|first| DATA_PROGRAMS.contains(&program(first)));
            is_data_program && !segment.words.iter().any(|word| word.contains("alias."))
        })
}

/// The `$(...)` and backtick parts of the unquoted heredoc body `body`, as one `:` command. The
/// shell runs each of them when it reads the body. Empty when the body holds none.
pub(super) fn expansions(body: &str) -> String {
    let mut found = String::new();
    let mut chars: Peekable<Chars<'_>> = body.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '$' if chars.peek() == Some(&'(') => {
                chars.next();
                found.push_str(&format!(" $({})", take_until_close(&mut chars)));
            }
            '`' => found.push_str(&format!(" `{}`", take_backtick_raw(&mut chars))),
            _ => {}
        }
    }
    if found.is_empty() {
        found
    } else {
        format!(":{found}\n")
    }
}
