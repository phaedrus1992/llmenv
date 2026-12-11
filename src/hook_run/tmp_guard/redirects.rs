//! Redirect parsing for the tmp guard: where a `>` write goes, and which `>&` forms copy a
//! descriptor instead of writing a file (#4305).

use super::UNCHECKABLE;
use super::ansi_c::decode_ansi_c_words;
use crate::hook_run::shell_split::{take_backtick_raw, take_until_close};

/// The text of a command, or of a script that it hands to another shell, as the splitter must read
/// it. An ANSI-C quoted word is decoded first, because the splitter drops its quotes.
pub(super) fn prepare(command: &str) -> String {
    space_redirects(&decode_ansi_c_words(command))
}

/// Whether the quote state that the splitter reads can be trusted. A comment, a heredoc, or an
/// ANSI-C string can hold a lone quote that the splitter reads as the start of a quoted word, so a
/// later redirect then looks quoted (#4331).
pub(super) fn quotes_are_reliable(command: &str) -> bool {
    !["#", "<<", "$'"].iter().any(|mark| command.contains(mark))
}

/// `command` with a space on each side of every unquoted `>`, so `echo hi>/tmp/x` reads
/// as `echo hi > /tmp/x`. The splitter keeps `hi>/tmp/x` as one word, and a redirect is then not
/// seen. A `>` inside quotes stays as it is.
pub(super) fn space_redirects(command: &str) -> String {
    let mut out = String::with_capacity(command.len() + 8);
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => {
                quote = None;
                out.push(c);
            }
            (Some('\''), c) => out.push(c),
            (_, '\\') => {
                out.push(c);
                out.extend(chars.next());
            }
            // A substitution has its own quote state. Its text is spaced on its own, so a quote
            // inside it does not end the quote around it.
            (_, '$') if chars.peek() == Some(&'(') => {
                chars.next();
                out.push_str("$(");
                out.push_str(&space_redirects(&take_until_close(&mut chars)));
                out.push(')');
            }
            (_, '`') => {
                out.push('`');
                out.push_str(&space_redirects(&take_backtick_raw(&mut chars)));
                out.push('`');
            }
            (Some(_), c) => out.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                out.push(c);
            }
            // A process substitution, `>(...)`, stays whole. A space after the `>` would end it.
            (None, '>') if chars.peek() == Some(&'(') => out.push(c),
            // `>&` stays one word. A space after `>` would leave `&` as a segment break, so the
            // descriptor number would read as a file name (#4305).
            (None, '>') if chars.peek() == Some(&'&') => out.push_str(" >"),
            (None, '>') => out.push_str(" > "),
            (None, c) => out.push(c),
        }
    }
    out
}

/// The targets of every redirect in `words`. A word that `quoted` marks starts with literal text,
/// so it is an argument and not a redirect (#4331). `next` is the first word of the next segment.
pub(super) fn redirect_targets(
    words: &[String],
    quoted: &[bool],
    next: Option<&str>,
) -> Vec<String> {
    (0..words.len())
        .filter(|i| quoted.get(*i) != Some(&true))
        .filter_map(|i| redirect_target(words, i, next))
        .map(str::to_owned)
        .collect()
}

/// The target of the redirect that starts at `words[i]`: `>x`, `2>x`, `>>x`, `&>x` (the `&` has
/// split the segment already), `>|x`, or a `>` word with the target in the next word.
pub(super) fn redirect_target<'a>(
    words: &'a [String],
    i: usize,
    next: Option<&'a str>,
) -> Option<&'a str> {
    let word = words
        .get(i)?
        .trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = word.strip_prefix('>')?;
    // `>&2` and `2>&-` copy a descriptor and write no file (#4305).
    if rest.strip_prefix('&').is_some_and(is_fd_number) {
        return None;
    }
    let rest = rest.strip_prefix(['>', '|', '&']).unwrap_or(rest);
    if rest.is_empty() {
        let target = words.get(i + 1).map(String::as_str).or(next);
        // The spaced form `2 > &1` keeps the descriptor in the next word (#4305).
        if target
            .and_then(|t| t.strip_prefix('&'))
            .is_some_and(is_fd_number)
        {
            return None;
        }
        // A `>` with no target word writes to a target that the splitter hoisted out, such as a
        // command substitution, or the command is not valid. Either way it cannot be checked.
        return Some(target.unwrap_or(UNCHECKABLE));
    }
    Some(rest)
}

/// A descriptor number, or `-` for a closed descriptor, as in `>&2` and `>&-`.
fn is_fd_number(text: &str) -> bool {
    text == "-" || (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
}
