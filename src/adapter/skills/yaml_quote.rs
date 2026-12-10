//! Quoting of YAML scalars for generated frontmatter, split from `skills.rs` for the module
//! budget.

/// `name`/`description` are freeform one-line text per the SKILL.md spec, never
/// nested mappings — so a plain scalar value containing `: ` (e.g. `description:
/// Do X. Triggers on: Y, Z.`) is valid *intent* even though it isn't valid plain
/// YAML (an unquoted `: ` mid-scalar reads as a nested mapping key). Auto-quote
/// those two fields' values before reparsing so real-world descriptions aren't
/// rejected for using a colon (#568).
///
/// C0 control characters other than `\n`/`\r`/`\t` are not valid unescaped
/// inside a YAML double-quoted scalar, so they're hex-escaped (`\uXXXX`)
/// rather than passed through literally. Unicode noncharacters (see
/// [`is_yaml_noncharacter`]) get the same treatment.
pub(crate) fn quote_yaml_scalar(value: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || is_yaml_noncharacter(c) => {
                let cp = c as u32;
                // YAML's `\u` escape is fixed at 4 hex digits; code points
                // above the BMP (only reachable via noncharacters here, since
                // `is_control()` never exceeds U+009F) need the 8-digit `\U`
                // form instead, or the extra digits leak out as literal text.
                if cp > 0xFFFF {
                    let _ = write!(out, "\\U{cp:08x}");
                } else {
                    let _ = write!(out, "\\u{cp:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Unicode noncharacters (`U+FDD0..=U+FDEF` and `U+xFFFE`/`U+xFFFF` for every
/// plane `0..=0x10`, per the Unicode standard). Not `char::is_control()`, but
/// `serde_yaml`'s parser rejects at least U+FFFE as a bare control character
/// (#873), so `quote_yaml_scalar` hex-escapes them too.
pub(super) fn is_yaml_noncharacter(c: char) -> bool {
    let cp = c as u32;
    matches!(cp, 0xFDD0..=0xFDEF) || (cp & 0xFFFE) == 0xFFFE
}

pub(super) fn requote_name_and_description(frontmatter: &str) -> String {
    frontmatter
        .lines()
        .map(|line| {
            for key in ["name", "description"] {
                let Some(value) = line.strip_prefix(key).and_then(|r| r.strip_prefix(':')) else {
                    continue;
                };
                let value = value.trim_start();
                if value.is_empty() || matches!(value.as_bytes()[0], b'"' | b'\'' | b'|' | b'>') {
                    return line.to_string();
                }
                return format!("{key}: {}", quote_yaml_scalar(value));
            }
            line.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
