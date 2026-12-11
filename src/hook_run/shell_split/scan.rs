//! The scans that find the end of a `$(...)` substitution and of a backtick pair.

use std::iter::Peekable;
use std::str::Chars;

/// Take the text of a backtick pair that is already open, up to the next backtick that is not
/// escaped, with each escape kept as it is written. A quote does not end the pair, because the
/// shell ends it at the first backtick.
pub(in crate::hook_run) fn take_backtick_raw(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut raw = String::new();
    while let Some(c) = chars.next() {
        match c {
            '`' => break,
            '\\' => {
                raw.push(c);
                raw.extend(chars.next());
            }
            _ => raw.push(c),
        }
    }
    raw
}

/// [`take_backtick_raw`] with the escapes that the shell removes before it runs the text: `\`` is
/// a backtick, and `\\` and `\$` are the character after the backslash. The result is the command
/// that the pair holds.
pub(in crate::hook_run) fn take_backtick(chars: &mut Peekable<Chars<'_>>) -> String {
    let raw = take_backtick_raw(chars);
    let mut command = String::with_capacity(raw.len());
    let mut rest = raw.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\\' if matches!(rest.peek(), Some('`' | '\\' | '$')) => command.extend(rest.next()),
            _ => command.push(c),
        }
    }
    command
}

/// Take the text up to the `)` that closes a `$(` already read, counting nested parentheses.
/// Quotes and escapes group as they do in the outer splitter, so a `)` inside quotes is text.
pub(in crate::hook_run) fn take_until_close(chars: &mut Peekable<Chars<'_>>) -> String {
    let mut depth = 0_usize;
    let (mut single, mut double) = (false, false);
    let mut inner = String::new();
    while let Some(c) = chars.next() {
        if single {
            single = c != '\'';
        } else {
            match c {
                '\\' => {
                    inner.push(c);
                    if let Some(next) = chars.next() {
                        inner.push(next);
                    }
                    continue;
                }
                '\'' if !double => single = true,
                '"' => double = !double,
                ')' if !double && depth == 0 => break,
                ')' if !double => depth = depth.saturating_sub(1),
                '(' if !double => depth = depth.saturating_add(1),
                _ => {}
            }
        }
        inner.push(c);
    }
    inner
}
