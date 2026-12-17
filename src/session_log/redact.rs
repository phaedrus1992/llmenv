//! Best-effort redaction of known secret forms before the session log write (#4296).
//!
//! The session log holds tool input, tool output, prompts, and assistant messages. Both sinks
//! (the file and the ICM transcript) store what the log event holds, so the text is redacted
//! once, before the event exists. The patterns cover common forms only. A secret in another
//! form stays in the log.

use std::sync::LazyLock;

use regex::Regex;

/// The text that replaces a secret.
const MASK: &str = "[REDACTED]";

/// Each pattern with its replacement. A value stops at whitespace, a quote, a backslash (JSON
/// escapes a quote in a command), `&`, or `;`, so a redacted value does not eat the text after it.
const PATTERNS: [(&str, &str); 5] = [
    // Authorization header or flag: `Bearer <token>`.
    (r"(?i)\b(bearer)\s+[A-Za-z0-9._~+/=-]{8,}", "$1 [REDACTED]"),
    // A password in the userinfo of a URL: `scheme://user:password@host`.
    (
        r#"([A-Za-z][A-Za-z0-9+.-]*://[^\s/:@"'\\]+):[^\s/@"'\\]+@"#,
        "$1:[REDACTED]@",
    ),
    // GitHub tokens: `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`.
    (r"\bgh[pousr]_[A-Za-z0-9]{20,}", MASK),
    // GitHub fine-grained personal access token.
    (r"\bgithub_pat_[A-Za-z0-9_]{20,}", MASK),
    // `KEY=value` where KEY holds TOKEN, SECRET, or PASSWORD. The optional quote prefix keeps
    // `KEY="value"` and the JSON-escaped `KEY=\"value\"` redacted.
    (
        r#"(?i)\b([A-Za-z0-9_]*(?:TOKEN|SECRET|PASSWORD)[A-Za-z0-9_]*)=(\\?["']?)[^\s"'\\&;]+"#,
        "$1=$2[REDACTED]",
    ),
];

static COMPILED: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    PATTERNS
        .iter()
        .filter_map(|(pattern, replacement)| {
            // A pattern that fails to compile is a coding error; `every_pattern_compiles` fails then.
            Regex::new(pattern).ok().map(|re| (re, *replacement))
        })
        .collect()
});

/// Returns `text` with each known secret form replaced by a mask.
pub(crate) fn redact(text: &str) -> String {
    let mut out = text.to_string();
    for (re, replacement) in COMPILED.iter() {
        out = re.replace_all(&out, *replacement).into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(COMPILED.len(), PATTERNS.len());
    }

    #[test]
    fn redacts_a_bearer_token() {
        let out = redact(r#"{"command":"curl -H 'Authorization: Bearer abc123DEF456ghi' x"}"#);
        assert!(!out.contains("abc123DEF456ghi"), "{out}");
        assert!(out.contains("Bearer [REDACTED]"), "{out}");
    }

    #[test]
    fn redacts_the_password_of_a_url() {
        let out = redact(r#"{"command":"git clone https://bob:hunter2pass@example.com/r.git"}"#);
        assert!(!out.contains("hunter2pass"), "{out}");
        assert!(
            out.contains("https://bob:[REDACTED]@example.com/r.git"),
            "{out}"
        );
    }

    #[test]
    fn keeps_a_url_without_a_password() {
        let text = "see https://example.com:8080/path and https://bob@example.com/x";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn redacts_github_tokens() {
        let classic = format!("ghp_{}", "a1B2".repeat(9));
        let fine = format!("github_pat_{}", "Z9y8".repeat(6));
        let out = redact(&format!("echo {classic} {fine}"));
        assert!(!out.contains(&classic) && !out.contains(&fine), "{out}");
    }

    #[test]
    fn redacts_a_key_value_secret() {
        let out = redact("export API_TOKEN=s3cr3tvalue && run");
        assert_eq!(out, "export API_TOKEN=[REDACTED] && run");
    }

    #[test]
    fn redacts_a_quoted_and_a_json_escaped_secret() {
        assert_eq!(
            redact("DB_PASSWORD='pw1' run"),
            "DB_PASSWORD='[REDACTED]' run"
        );
        let escaped = redact(r#"{"command":"MY_SECRET=\"abcdef\" run"}"#);
        assert!(!escaped.contains("abcdef"), "{escaped}");
        assert!(escaped.contains("run"), "{escaped}");
    }

    #[test]
    fn keeps_a_key_value_with_an_unrelated_key() {
        let text = "PATH=/usr/bin LOG_LEVEL=debug";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn keeps_plain_text() {
        let text = "Fix the bug in token_count(); the secret sauce is salt.";
        assert_eq!(redact(text), text);
    }
}
