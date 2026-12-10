//! The advisory lines of `validate` and `doctor` for config keys that llmenv does not read.

/// Print one advisory line for each config key that llmenv does not read: a top-level key (#2669),
/// a key inside a section, such as `mcp[0].timeoutt`, and a key that a server of the other
/// transport drops (#4228).
///
/// This is advisory: serde ignored the key, so the rest of the file still loads. A failure to
/// run a check is a warning too, so it never stops `validate` or `doctor`.
pub(super) fn warn_unknown_config_keys(
    config_path: &std::path::Path,
    config: &crate::config::Config,
    warn: &dyn std::fmt::Display,
) {
    for message in dropped_mcp_key_messages(config) {
        eprintln!("{warn} {message}");
    }
    match crate::config::unknown_top_level_keys(config_path) {
        Ok(keys) => {
            for key in keys {
                let msg = crate::config::unknown_key_message(&crate::util::display_safe(&key));
                eprintln!("{warn} {msg}");
            }
        }
        Err(e) => eprintln!("{warn} cannot check for unknown top-level keys: {e:#}"),
    }
    match crate::config::unknown_nested_keys(config_path) {
        Ok(paths) => {
            for path in paths {
                let msg =
                    crate::config::unknown_nested_key_message(&crate::util::display_safe(&path));
                eprintln!("{warn} {msg}. Fix: correct the spelling, or remove the key");
            }
        }
        Err(e) => eprintln!("{warn} cannot check for unknown nested keys: {e:#}"),
    }
}

/// One message for each MCP server that sets a key its transport drops. A remote server reads
/// `url` and `headers` only, and a stdio server reads `command`, `args`, and `env` only, so the
/// other keys never reach the engine config (#4228).
fn dropped_mcp_key_messages(config: &crate::config::Config) -> Vec<String> {
    use crate::config::McpTransport;
    let mut out = Vec::new();
    for server in &config.mcp {
        let (kind, dropped): (&str, Vec<&str>) = match server.transport {
            McpTransport::Stdio => (
                "stdio",
                [
                    ("url", server.url.is_some()),
                    ("headers", !server.headers.is_empty()),
                ]
                .into_iter()
                .filter_map(|(key, set)| set.then_some(key))
                .collect(),
            ),
            McpTransport::Http | McpTransport::Sse => (
                "remote",
                [
                    ("command", server.command.is_some()),
                    ("args", !server.args.is_empty()),
                    ("env", !server.env.is_empty()),
                ]
                .into_iter()
                .filter_map(|(key, set)| set.then_some(key))
                .collect(),
            ),
        };
        if !dropped.is_empty() {
            out.push(format!(
                "mcp server `{}` is a {kind} server, so {} is ignored. Fix: remove the key, or change `type` to the transport that reads it",
                crate::util::display_safe(&server.name),
                dropped.join(", ")
            ));
        }
    }
    out
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::dropped_mcp_key_messages;

    fn config(yaml: &str) -> crate::config::Config {
        serde_yaml::from_str(yaml).expect("config")
    }

    #[test]
    fn a_remote_server_with_command_args_and_env_is_named() {
        let c = config(
            "mcp:\n  - name: r\n    when: [a]\n    type: http\n    url: https://example.com/mcp\n    command: foo\n    args: [x]\n    env: {A: b}\n",
        );
        let out = dropped_mcp_key_messages(&c);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].contains("`r`") && out[0].contains("command, args, env"),
            "{out:?}"
        );
    }

    #[test]
    fn a_stdio_server_with_a_url_is_named() {
        let c = config(
            "mcp:\n  - name: s\n    when: [a]\n    command: foo\n    url: https://example.com\n",
        );
        let out = dropped_mcp_key_messages(&c);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].contains("stdio") && out[0].contains("url"),
            "{out:?}"
        );
    }

    #[test]
    fn a_server_that_sets_only_its_own_keys_gets_no_message() {
        let c = config(
            "mcp:\n  - name: s\n    when: [a]\n    command: foo\n    args: [x]\n  - name: r\n    when: [a]\n    type: sse\n    url: https://example.com\n    headers: {A: b}\n",
        );
        assert!(dropped_mcp_key_messages(&c).is_empty());
    }
}
