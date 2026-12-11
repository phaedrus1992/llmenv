//! ANSI-C quoting (`$'...'`), which the shell decodes before a command sees the text.

/// `command` with every ANSI-C quoted word (`$'...'`) decoded in place, so a path or a script
/// written that way reads as the shell reads it.
pub(super) fn decode_ansi_c_words(command: &str) -> String {
    let mut out = String::with_capacity(command.len());
    let mut rest = command;
    while let Some(start) = rest.find("$'") {
        let (before, word) = rest.split_at(start);
        out.push_str(before);
        let decoded = closing_quote(&word[2..]).and_then(|end| {
            let (quoted, after) = word.split_at(end + 3);
            decode_ansi_c(quoted).map(|decoded| (decoded, after))
        });
        match decoded {
            Some((decoded, after)) => {
                push_word(&mut out, &decoded);
                rest = after;
            }
            None => {
                out.push('$');
                rest = &word[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The byte index of the quote that ends an ANSI-C string. A `\'` is part of the string.
fn closing_quote(body: &str) -> Option<usize> {
    let mut escaped = false;
    for (index, c) in body.char_indices() {
        if !escaped && c == '\'' {
            return Some(index);
        }
        escaped = !escaped && c == '\\';
    }
    None
}

/// Add `decoded` to `out` as one shell word. Text with a space, a control character, or a quote is
/// single-quoted, so the splitter keeps it as one word.
fn push_word(out: &mut String, decoded: &str) {
    let needs_quotes =
        |c: char| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"' | '\\');
    if decoded.chars().any(needs_quotes) {
        out.push('\'');
        out.push_str(&decoded.replace('\'', "'\\''"));
        out.push('\'');
    } else {
        out.push_str(decoded);
    }
}

/// `word` with ANSI-C quoting (`$'...'`) decoded, or `None` when it is not such a word. Bash
/// decodes the escapes before the command sees the argument, so `$'/tmp/x'` writes `/tmp/x`.
pub(super) fn decode_ansi_c(word: &str) -> Option<String> {
    let body = word.strip_prefix("$'")?.strip_suffix('\'')?;
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('a') => out.push('\u{7}'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('v') => out.push('\u{b}'),
            Some('\\') => out.push('\\'),
            Some('\'') => out.push('\''),
            Some('"') => out.push('"'),
            Some('x') => {
                let mut hex = String::new();
                for _ in 0..2 {
                    match chars.clone().next() {
                        Some(d) if d.is_ascii_hexdigit() => {
                            hex.push(d);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                if hex.is_empty() {
                    out.push_str("\\x");
                } else {
                    out.push(char::from(u8::from_str_radix(&hex, 16).ok()?));
                }
            }
            Some(d) if d.is_digit(8) => {
                let mut digits = String::from(d);
                for _ in 0..2 {
                    match chars.clone().next() {
                        Some(n) if n.is_digit(8) => {
                            digits.push(n);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                // Bash keeps the low eight bits of an octal value, so `\777` is the byte 0xFF.
                let value = u32::from_str_radix(&digits, 8).ok()?;
                out.push(char::from(u8::try_from(value & 0xFF).ok()?));
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::decode_ansi_c;

    #[test]
    fn ansi_c_quoting_is_decoded() {
        assert_eq!(decode_ansi_c("$'/tmp/x'").as_deref(), Some("/tmp/x"));
        assert_eq!(decode_ansi_c("$'/tmp/a\\tb'").as_deref(), Some("/tmp/a\tb"));
        assert_eq!(decode_ansi_c("$'/tmp/\\x41'").as_deref(), Some("/tmp/A"));
        assert_eq!(decode_ansi_c("/tmp/x"), None);
    }

    #[test]
    fn an_octal_value_keeps_its_low_eight_bits() {
        assert_eq!(decode_ansi_c("$'\\101'").as_deref(), Some("A"));
        assert_eq!(decode_ansi_c("$'\\777'").as_deref(), Some("\u{ff}"));
        assert_eq!(decode_ansi_c("$'\\400'").as_deref(), Some("\0"));
    }
}
