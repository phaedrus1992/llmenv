//! The substitution forms of a command: `$(...)`, backticks, `<(...)`, and `>(...)`. This module
//! reads one, and it builds the `;`-terminated part that holds it in the split.

use std::iter::Peekable;
use std::str::Chars;

use super::scan::take_until_close;
use super::{NestingTooDeep, split_at_depth};

/// A substitution that [`read_substitution`] read, already split at the next depth.
pub(super) enum Substitution {
    /// Runs before the command that holds it, so it moves to the start of that segment.
    Hoisted(String),
    /// Process substitution, `<(...)` and `>(...)`. Bash runs it alongside its command, not before
    /// it, so it stays in place (#2544).
    InPlace(String),
}

/// Read the substitution that starts at `c`, from `chars`. `quotes` holds the single-quote and
/// double-quote state. Single quotes keep every substitution literal, and double quotes keep
/// `<(...)` and `>(...)` literal. `None` means `c` starts no live substitution.
pub(super) fn read_substitution(
    c: char,
    chars: &mut Peekable<Chars<'_>>,
    quotes: (bool, bool),
    depth: usize,
) -> Result<Option<Substitution>, NestingTooDeep> {
    let (single, double) = quotes;
    match c {
        '$' if !single && chars.peek() == Some(&'(') => {
            chars.next();
            let inner = split_at_depth(&take_until_close(chars), depth + 1)?;
            Ok(Some(Substitution::Hoisted(inner)))
        }
        '`' if !single => {
            let inner: String = chars.by_ref().take_while(|&c| c != '`').collect();
            Ok(Some(Substitution::Hoisted(split_at_depth(
                &inner,
                depth + 1,
            )?)))
        }
        '<' | '>' if !single && !double && chars.peek() == Some(&'(') => {
            chars.next();
            let inner = split_at_depth(&take_until_close(chars), depth + 1)?;
            Ok(Some(Substitution::InPlace(inner)))
        }
        _ => Ok(None),
    }
}

/// One substitution as a `;`-terminated part. The `;` on each side is a segment boundary for
/// the splitter. The part sits outside any quote, because it goes at a segment start.
pub(super) fn part(inner: &str) -> String {
    format!(";{inner};")
}
