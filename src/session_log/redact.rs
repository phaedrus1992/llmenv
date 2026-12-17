//! Best-effort redaction of known secret forms before the session log write (#4296).
//!
//! The session log holds tool input, tool output, prompts, and assistant messages. Both sinks
//! (the file and the ICM transcript) store what the log event holds, so the text is redacted
//! once, before the event exists. The patterns cover common forms only. A secret in another
//! form stays in the log.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// The text that replaces a secret.
const MASK: &str = "[REDACTED]";

/// The words that make a name a secret name: `API_TOKEN`, `db_password`, `AWS_ACCESS_KEY_ID`.
const SECRET_WORDS: &str =
    "TOKEN|SECRET|PASSWORD|PASSWD|API_?KEY|ACCESS_?KEY|PRIVATE_?KEY|CREDENTIAL";

/// Each pattern with its replacement. The `NAME=value` pattern ends a value at whitespace, a quote,
/// a backslash (JSON escapes a quote in a command), `&`, or `;`, so it does not eat the text after.
fn patterns() -> Vec<(String, String)> {
    let key_value =
        format!(r#"(?i)\b([A-Za-z0-9_]*(?:{SECRET_WORDS})[A-Za-z0-9_]*)=(\\?["']?)[^\s"'\\&;]+"#);
    vec![
        // Authorization header or flag: `Bearer <token>`.
        (
            r"(?i)\b(bearer)\s+[A-Za-z0-9._~+/=-]{8,}".into(),
            "$1 [REDACTED]".into(),
        ),
        // A password in the userinfo of a URL: `scheme://user:password@host`.
        (
            r#"([A-Za-z][A-Za-z0-9+.-]*://[^\s/:@"'\\]+):[^\s/@"'\\]+@"#.into(),
            "$1:[REDACTED]@".into(),
        ),
        // GitHub tokens: `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, and the fine-grained form.
        (r"\bgh[pousr]_[A-Za-z0-9]{20,}".into(), MASK.into()),
        (r"\bgithub_pat_[A-Za-z0-9_]{20,}".into(), MASK.into()),
        // Anthropic and OpenAI style keys, AWS access key ids, and Slack tokens.
        (r"\bsk-(?:ant-)?[A-Za-z0-9_-]{20,}".into(), MASK.into()),
        (r"\bAKIA[0-9A-Z]{16}\b".into(), MASK.into()),
        (r"\bxox[abprs]-[A-Za-z0-9-]{10,}".into(), MASK.into()),
        // A PEM private key block, with its header and footer.
        (
            r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----".into(),
            MASK.into(),
        ),
        // `NAME=value` where NAME holds a secret word. The optional quote prefix keeps
        // `NAME="value"` and the JSON-escaped `NAME=\"value\"` redacted.
        (key_value, "$1=$2[REDACTED]".into()),
    ]
}

/// Compile a constant pattern. A pattern that does not compile is a coding error, and a
/// redactor that skips it would leak that secret form with no signal, so the build fails fast.
#[expect(
    clippy::expect_used,
    reason = "the patterns are constants, and a test compiles every one"
)]
fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a redaction pattern compiles")
}

static COMPILED: LazyLock<Vec<(Regex, String)>> = LazyLock::new(|| {
    patterns()
        .into_iter()
        .map(|(pattern, replacement)| (compile(&pattern), replacement))
        .collect()
});

/// Matches the name of a field whose value is a secret.
static SECRET_NAME: LazyLock<Regex> = LazyLock::new(|| compile(&format!("(?i)(?:{SECRET_WORDS})")));

/// Returns `text` with each known secret form replaced by a mask. Text with no secret form is
/// returned without a copy.
pub(crate) fn redact(text: &str) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(text);
    for (re, replacement) in COMPILED.iter() {
        let next = match re.replace_all(&out, replacement.as_str()) {
            Cow::Owned(changed) => Some(changed),
            Cow::Borrowed(_) => None,
        };
        if let Some(changed) = next {
            out = Cow::Owned(changed);
        }
    }
    out
}

/// Returns `value` with every string redacted, and with the string value of a field that has a
/// secret name (`"password": "..."`) masked. It works on decoded strings, so a newline or a tab
/// before a token is a real character and not the two characters `\n` or `\t` of JSON text.
pub(crate) fn redact_value(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(redact(text).into_owned()),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, field)| {
                    let masked = field.is_string() && SECRET_NAME.is_match(name);
                    let field = if masked {
                        Value::String(MASK.to_string())
                    } else {
                        redact_value(field)
                    };
                    (name.clone(), field)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    #[test]
    fn every_pattern_compiles() {
        assert_eq!(COMPILED.len(), patterns().len());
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
        let text = format!("echo {classic} {fine}");
        let out = redact(&text);
        assert!(!out.contains(&classic) && !out.contains(&fine), "{out}");
    }

    #[test]
    fn redacts_vendor_keys_and_a_private_key_block() {
        let anthropic = format!("sk-ant-{}", "a1B2".repeat(6));
        let aws = "AKIAABCDEFGHIJKLMNOP";
        let slack = "xoxb-1234567890-abcdefghij";
        let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEow\nabc\n-----END RSA PRIVATE KEY-----";
        let text = format!("{anthropic} {aws} {slack}\n{pem}\nafter");
        let out = redact(&text);
        for secret in [&anthropic, aws, slack, "MIIEow"] {
            assert!(!out.contains(secret), "a secret form survived redaction");
        }
        assert!(out.ends_with("after"), "{out}");
    }

    #[test]
    fn redacts_a_key_value_secret() {
        let out = redact("export API_TOKEN=s3cr3tvalue && run");
        assert_eq!(out, "export API_TOKEN=[REDACTED] && run");
        let out = redact("ANTHROPIC_API_KEY=abc DB_PASSWD=x AWS_ACCESS_KEY_ID=y");
        assert_eq!(
            out,
            "ANTHROPIC_API_KEY=[REDACTED] DB_PASSWD=[REDACTED] AWS_ACCESS_KEY_ID=[REDACTED]"
        );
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
        let text = "PATH=/usr/bin LOG_LEVEL=debug MONKEY=1";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn keeps_plain_text() {
        let text = "Fix the bug in token_count(); the secret sauce is salt.";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn a_token_after_a_real_newline_or_tab_is_redacted() {
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let value = json!({"stdout": format!("line one\n{token}\n\tBearer abc123DEF456ghi")});
        let text = redact_value(&value).to_string();
        assert!(!text.contains(&token), "{text}");
        assert!(!text.contains("abc123DEF456ghi"), "{text}");
    }

    #[test]
    fn a_field_with_a_secret_name_is_masked_whatever_its_value_looks_like() {
        let value = json!({"env": {"password": "plain words", "API_KEY": "k", "PATH": "/bin"}});
        let out = redact_value(&value);
        assert_eq!(out["env"]["password"], MASK);
        assert_eq!(out["env"]["API_KEY"], MASK);
        assert_eq!(out["env"]["PATH"], "/bin");
    }

    proptest! {
        // A second pass finds nothing new in the output of the first.
        #[test]
        fn redaction_is_idempotent(text in "\\PC{0,200}") {
            let once = redact(&text).into_owned();
            prop_assert_eq!(redact(&once).into_owned(), once);
        }

        // Text with none of the known forms is returned unchanged.
        #[test]
        fn text_without_a_secret_form_is_unchanged(text in "[a-zA-Z .,]{0,120}") {
            prop_assert_eq!(redact(&text), text.as_str());
        }

        // A token body does not survive in any surrounding text.
        #[test]
        fn a_github_token_never_survives(
            before in "[a-z \\n\\t]{0,20}",
            body in "[A-Za-z0-9]{20,40}",
            after in "[a-z \\n\\t]{0,20}",
        ) {
            let text = format!("{before} ghp_{body} {after}");
            prop_assert!(!redact(&text).contains(&body));
        }

        #[test]
        fn a_secret_value_never_survives(
            name in "[A-Z]{0,6}(TOKEN|SECRET|PASSWORD)[A-Z]{0,6}",
            value in "[A-Za-z0-9]{8,30}",
        ) {
            let text = format!("export {name}={value} && run");
            prop_assert!(!redact(&text).contains(&value));
        }
    }
}
