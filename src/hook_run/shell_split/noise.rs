//! The text of a command that no shell runs: a `#` comment, and the body of a heredoc that feeds a
//! data program (#4353).
//!
//! The scans of the splitter read a lone quote in such text as the start of a quoted word. That
//! quote then hides the commands after it. This pass removes the text first, so the quote state of
//! the later scans stays true.

use std::iter::Peekable;
use std::str::Chars;

use super::scan::take_until_close;
use super::words::split_words;
use super::{MAX_SUBSTITUTION_DEPTH, NestingTooDeep, program, program_words};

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

/// `command` without its comments, and without the body of a heredoc that a data program reads.
/// The body of an unquoted heredoc keeps its `$(...)` and backtick parts, because the shell runs
/// them. A heredoc inside a substitution, and a heredoc that another program may run, stay as
/// they are.
///
/// # Errors
/// Returns [`NestingTooDeep`] when the substitutions nest past the depth bound.
pub(super) fn strip_noise(command: &str) -> Result<String, NestingTooDeep> {
    let mut scan = Scan {
        chars: command.chars().collect(),
        at: 0,
        out: String::with_capacity(command.len()),
        current: Frame::default(),
        outer: Vec::new(),
        pending: Vec::new(),
        line_start: 0,
    };
    while scan.at < scan.chars.len() {
        scan.step()?;
    }
    Ok(scan.out)
}

/// What a frame of the scan holds.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The command itself.
    #[default]
    Top,
    /// The text of `$(...)`, `<(...)`, or `>(...)`. `$((...))` is arithmetic.
    Paren { arithmetic: bool },
    /// The text of a backtick pair.
    Backtick,
}

/// The quote state of the command, or of one substitution inside it.
#[derive(Default)]
struct Frame {
    kind: Kind,
    single: bool,
    double: bool,
    /// The `(` that are open and not closed in this frame.
    parens: usize,
}

/// A heredoc whose body starts at the next line.
struct Heredoc {
    delimiter: String,
    /// `<<-` also strips the tabs before the delimiter line.
    strip_tabs: bool,
    /// A quoted delimiter turns off the expansion of the body.
    quoted: bool,
}

struct Scan {
    chars: Vec<char>,
    at: usize,
    out: String,
    current: Frame,
    /// The frames around `current`, outermost first.
    outer: Vec<Frame>,
    pending: Vec<Heredoc>,
    /// Where the line that is being read starts in `out`.
    line_start: usize,
}

impl Scan {
    fn next_char(&self) -> Option<char> {
        self.chars.get(self.at + 1).copied()
    }

    fn take(&mut self, count: usize) {
        let end = (self.at + count).min(self.chars.len());
        self.out.extend(&self.chars[self.at..end]);
        self.at = end;
    }

    fn at_top(&self) -> bool {
        self.outer.is_empty()
    }

    /// Whether the `#` at the cursor starts a word, so that it starts a comment.
    fn at_word_start(&self) -> bool {
        self.at
            .checked_sub(1)
            .and_then(|before| self.chars.get(before))
            .is_none_or(|c| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '('))
    }

    fn step(&mut self) -> Result<(), NestingTooDeep> {
        let c = self.chars[self.at];
        if self.current.single {
            self.current.single = c != '\'';
            self.take(1);
            return Ok(());
        }
        let double = self.current.double;
        let backtick = self.current.kind == Kind::Backtick;
        match (c, self.next_char()) {
            ('\\', _) => self.take(2),
            ('\'', _) if !double && !backtick => {
                self.current.single = true;
                self.take(1);
            }
            ('"', _) if !backtick => {
                self.current.double = !double;
                self.take(1);
            }
            ('$', Some('\'')) if !double => self.ansi_c_string(),
            ('$', Some('(')) => self.enter(
                Kind::Paren {
                    arithmetic: self.arithmetic(),
                },
                2,
            )?,
            ('<' | '>', Some('(')) if !double => {
                self.enter(Kind::Paren { arithmetic: false }, 2)?
            }
            ('`', _) if backtick => self.leave(),
            ('`', _) => self.enter(Kind::Backtick, 1)?,
            ('(', _) if !double => {
                self.current.parens += 1;
                self.take(1);
            }
            (')', _) if !double => self.close_paren(),
            ('#', _) if !double && self.at_word_start() && !self.in_arithmetic() => self.comment(),
            ('\n', _) if !double => self.newline(),
            // A here string is one operator. Without this, its last two `<` read as a heredoc.
            ('<', Some('<')) if !double && self.chars.get(self.at + 2) == Some(&'<') => {
                self.take(3);
            }
            ('<', Some('<')) if !double && self.starts_heredoc() => self.heredoc(),
            _ => self.take(1),
        }
        Ok(())
    }

    fn in_arithmetic(&self) -> bool {
        self.current.kind == Kind::Paren { arithmetic: true }
    }

    /// Whether the `$(` at the cursor opens `$((`.
    fn arithmetic(&self) -> bool {
        self.chars.get(self.at + 2) == Some(&'(')
    }

    /// Copy `$'...'`, where a backslash escapes the next character, so `\'` does not end it.
    fn ansi_c_string(&mut self) {
        self.take(2);
        while let Some(&c) = self.chars.get(self.at) {
            self.take(if c == '\\' { 2 } else { 1 });
            if c == '\'' {
                break;
            }
        }
    }

    fn enter(&mut self, kind: Kind, width: usize) -> Result<(), NestingTooDeep> {
        self.take(width);
        let frame = Frame {
            kind,
            ..Frame::default()
        };
        self.outer.push(std::mem::replace(&mut self.current, frame));
        if self.outer.len() > MAX_SUBSTITUTION_DEPTH {
            return Err(NestingTooDeep);
        }
        Ok(())
    }

    /// Leave a substitution, and copy the character that closes it.
    fn leave(&mut self) {
        self.take(1);
        if let Some(frame) = self.outer.pop() {
            self.current = frame;
        }
    }

    fn close_paren(&mut self) {
        if self.current.parens > 0 {
            self.current.parens -= 1;
            self.take(1);
        } else if matches!(self.current.kind, Kind::Paren { .. }) {
            self.leave();
        } else {
            self.take(1);
        }
    }

    /// Drop the comment up to the newline. The newline stays.
    fn comment(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| *c != '\n') {
            self.at += 1;
        }
    }

    fn newline(&mut self) {
        let keep = self.pending.is_empty() || !is_data_line(&self.out[self.line_start..]);
        self.take(1);
        if self.at_top() {
            let docs = std::mem::take(&mut self.pending);
            // The body of a heredoc that may run stays in the input, and the scan reads it as
            // commands.
            if !keep {
                for doc in &docs {
                    self.skip_body(doc);
                }
            }
            self.line_start = self.out.len();
        }
    }

    /// Whether the `<<` at the cursor starts a heredoc, and not a shift inside arithmetic or a
    /// substitution.
    fn starts_heredoc(&self) -> bool {
        self.at_top() && self.current.parens == 0
    }

    /// Read the delimiter of the heredoc at the cursor, and queue its body for the next line.
    fn heredoc(&mut self) {
        let mut end = self.at + 2;
        let strip_tabs = self.chars.get(end) == Some(&'-');
        if strip_tabs {
            end += 1;
        }
        while matches!(self.chars.get(end), Some(' ' | '\t')) {
            end += 1;
        }
        let (delimiter, quoted, end) = self.delimiter(end);
        if delimiter.is_empty() {
            self.take(2);
            return;
        }
        self.take(end - self.at);
        self.pending.push(Heredoc {
            delimiter,
            strip_tabs,
            quoted,
        });
    }

    /// The delimiter word that starts at `start`, with its quotes removed, whether it had quotes,
    /// and where it ends.
    fn delimiter(&self, start: usize) -> (String, bool, usize) {
        let (mut word, mut quoted, mut end) = (String::new(), false, start);
        while let Some(&c) = self.chars.get(end) {
            if c.is_whitespace() || ";|&()<>".contains(c) {
                break;
            }
            end += 1;
            match c {
                '\'' | '"' => {
                    quoted = true;
                    while let Some(&inner) = self.chars.get(end) {
                        end += 1;
                        if inner == c {
                            break;
                        }
                        word.push(inner);
                    }
                }
                '\\' => {
                    quoted = true;
                    word.extend(self.chars.get(end));
                    end += 1;
                }
                _ => word.push(c),
            }
        }
        (word, quoted, end.min(self.chars.len()))
    }

    /// Read the body of `doc`, up to its delimiter line. An unquoted body leaves the parts that the
    /// shell expands.
    fn skip_body(&mut self, doc: &Heredoc) {
        let mut body = String::new();
        while self.at < self.chars.len() {
            let end = (self.at..self.chars.len())
                .find(|&i| self.chars[i] == '\n')
                .unwrap_or(self.chars.len());
            let line: String = self.chars[self.at..end].iter().collect();
            self.at = (end + 1).min(self.chars.len());
            let compared = if doc.strip_tabs {
                line.trim_start_matches('\t')
            } else {
                &line
            };
            if compared == doc.delimiter {
                break;
            }
            body.push_str(&line);
            body.push('\n');
        }
        if !doc.quoted {
            self.out.push_str(&expansions(&body));
        }
    }
}

/// Whether every command on `line` is a data program, so that a heredoc on the line is text.
fn is_data_line(line: &str) -> bool {
    let segments = split_words(line);
    !segments.is_empty()
        && segments.iter().all(|segment| {
            program_words(&segment.words)
                .first()
                .is_some_and(|first| DATA_PROGRAMS.contains(&program(first)))
        })
}

/// The `$(...)` and backtick parts of the unquoted heredoc body `body`, as one `:` command. The
/// shell runs each of them when it reads the body. Empty when the body holds none.
fn expansions(body: &str) -> String {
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
            '`' => {
                let inner: String = chars.by_ref().take_while(|&c| c != '`').collect();
                found.push_str(&format!(" `{inner}`"));
            }
            _ => {}
        }
    }
    if found.is_empty() {
        found
    } else {
        format!(":{found}\n")
    }
}
