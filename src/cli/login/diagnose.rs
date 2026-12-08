//! The error for a `claude auth login` that left no account behind (#3997).
//!
//! The message says which file was read, whether it existed, and which top-level keys it held.
//! It also says what `claude auth status` reports for the same config folder. It never prints a
//! value from the file, because the file holds credentials and a project list.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// How long `claude auth status` may take. It reads local state and prints one JSON object.
const STATUS_TIMEOUT: Duration = Duration::from_secs(10);

/// The error text for a login that completed with no `oauthAccount` in `config_dir`.
pub(super) fn no_account_message(claude: &Path, config_dir: &Path) -> String {
    format!(
        "`claude auth login` completed but no oauthAccount found in the result. {}. {}. \
         Try running `claude auth login` directly.",
        describe_claude_json(config_dir),
        status_summary(claude, config_dir),
    )
}

/// What `<config_dir>/.claude.json` holds, without any value.
fn describe_claude_json(config_dir: &Path) -> String {
    let path = config_dir.join(crate::auth::CLAUDE_JSON_FILE);
    let bytes = match crate::paths::bounded::large_bytes_io(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return format!("{} does not exist", path.display());
        }
        Err(e) => return format!("{} cannot be read: {e}", path.display()),
    };
    match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(serde_json::Value::Object(map)) => {
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            let account = match map.get(crate::auth::OAUTH_ACCOUNT_KEY) {
                Some(serde_json::Value::Object(a)) => {
                    let mut names: Vec<&str> = a.keys().map(String::as_str).collect();
                    names.sort_unstable();
                    format!(
                        "has an oauthAccount with no accountUuid or id; its keys are [{}]",
                        names.join(", ")
                    )
                }
                _ => "has no oauthAccount".to_owned(),
            };
            format!(
                "{} exists and {account}; its top-level keys are [{}]",
                path.display(),
                keys.join(", ")
            )
        }
        Ok(_) => format!("{} is not a JSON object", path.display()),
        Err(e) => format!("{} is not valid JSON: {e}", path.display()),
    }
}

/// What `claude auth status` says about `config_dir`: whether it is logged in, and which config
/// folder it reads. A failure to run it is text in the message, not a second error.
fn status_summary(claude: &Path, config_dir: &Path) -> String {
    let mut cmd = Command::new(claude);
    cmd.args(["auth", "status", "--json"])
        .env("CLAUDE_CONFIG_DIR", config_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = match crate::process::run_traced("claude-code:auth-status", cmd, STATUS_TIMEOUT) {
        Ok(out) => out,
        Err(e) => return format!("`claude auth status` did not run: {e}"),
    };
    match serde_json::from_slice::<serde_json::Value>(&out.stdout) {
        Ok(status) => format!(
            "`claude auth status` reports loggedIn={} and configDirectory={}",
            // Only a bool is printed, so a value of another type never reaches the message.
            status
                .get("loggedIn")
                .and_then(serde_json::Value::as_bool)
                .map_or("unknown".into(), |logged_in| logged_in.to_string()),
            status
                .get("configDirectory")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("unknown"),
        ),
        Err(e) => format!(
            "`claude auth status` exited with {} and printed no JSON ({e})",
            out.status
        ),
    }
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_named_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        let text = describe_claude_json(dir.path());
        assert!(text.contains("does not exist"), "{text}");
        assert!(text.contains(".claude.json"), "{text}");
    }

    #[test]
    fn a_file_without_an_account_lists_its_keys_and_no_values() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".claude.json"),
            r#"{"numStartups": 3, "projects": {"/secret/path": {}}, "userID": "abc-secret"}"#,
        )
        .unwrap();
        let text = describe_claude_json(dir.path());
        assert!(text.contains("has no oauthAccount"), "{text}");
        assert!(text.contains("[numStartups, projects, userID]"), "{text}");
        assert!(!text.contains("secret"), "no value may appear: {text}");
    }

    /// #3997: an oauthAccount block that holds no id is named as such, with its keys and no values.
    #[test]
    fn an_account_without_an_id_lists_its_keys_and_no_values() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".claude.json"),
            r#"{"oauthAccount": {"emailAddress": "secret@example.com", "displayName": "x"}}"#,
        )
        .unwrap();
        let text = describe_claude_json(dir.path());
        assert!(
            text.contains("has an oauthAccount with no accountUuid or id"),
            "{text}"
        );
        assert!(text.contains("[displayName, emailAddress]"), "{text}");
        assert!(!text.contains("secret"), "no value may appear: {text}");
    }

    #[test]
    fn a_file_whose_top_level_is_not_an_object_says_so() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".claude.json"), "[1, 2]").unwrap();
        let text = describe_claude_json(dir.path());
        assert!(text.contains("is not a JSON object"), "{text}");
    }

    proptest::proptest! {
        /// The description lists the sorted top-level keys and never a value.
        #[test]
        fn the_description_lists_the_keys_and_no_value(
            entries in proptest::collection::btree_map("[a-z]{1,8}", "[A-Z0-9]{8,16}", 0..6),
        ) {
            let dir = tempfile::tempdir().unwrap();
            let json = serde_json::to_string(&entries).unwrap();
            std::fs::write(dir.path().join(".claude.json"), json).unwrap();
            let text = describe_claude_json(dir.path());
            let keys: Vec<&str> = entries.keys().map(String::as_str).collect();
            proptest::prop_assert!(text.contains(&format!("[{}]", keys.join(", "))), "{}", text);
            for value in entries.values() {
                proptest::prop_assert!(!text.contains(value.as_str()), "{}", text);
            }
        }
    }

    #[test]
    fn a_file_that_is_not_json_says_so() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(".claude.json"), "not json").unwrap();
        let text = describe_claude_json(dir.path());
        assert!(text.contains("is not valid JSON"), "{text}");
    }

    #[test]
    fn a_status_that_cannot_run_is_text_in_the_message() {
        let dir = tempfile::tempdir().unwrap();
        let text = status_summary(Path::new("/nonexistent/claude"), dir.path());
        assert!(text.contains("did not run"), "{text}");
    }

    #[test]
    fn the_message_keeps_the_fix_and_joins_both_parts() {
        let dir = tempfile::tempdir().unwrap();
        let text = no_account_message(Path::new("/nonexistent/claude"), dir.path());
        assert!(
            text.contains("no oauthAccount found in the result"),
            "{text}"
        );
        assert!(text.contains("does not exist"), "{text}");
        assert!(
            text.contains("Try running `claude auth login` directly"),
            "{text}"
        );
    }
}
