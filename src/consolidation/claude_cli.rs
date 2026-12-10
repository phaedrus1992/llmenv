//! The isolated `claude -p` child that consolidation runs (#2355).

use super::CHILD_GUARD_ENV;

/// What `claude -p` prints. Production reads plain text. The dry-run asks for JSON, so the
/// result carries the model, the stop reason and the token usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CliOutput {
    Text,
    Json,
}

/// The isolated `claude -p` call. The child inherits `CLAUDE_CONFIG_DIR`, so
/// without these flags it runs every llmenv hook and MCP server, and its own
/// `SessionEnd` hook starts consolidation again (#2355).
///
/// The user's settings still load, because they can hold the auth (`env`,
/// `apiKeyHelper`, a Bedrock or Vertex provider). `--bare` and
/// `--setting-sources ""` both drop that auth, and `--bare` also drops the
/// OAuth login this backend exists for. `disableAllHooks` stops the hooks,
/// and the default output style keeps the reply in the bullet format that
/// [`super::bullets::parse_bullets`] reads.
pub(super) fn claude_command(
    program: &std::path::Path,
    output: CliOutput,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args([
        "-p",
        "--settings",
        r#"{"disableAllHooks":true,"outputStyle":"default"}"#,
        // No --mcp-config is given, so no MCP server starts.
        "--strict-mcp-config",
        "--tools",
        "",
        "--disable-slash-commands",
        "--no-session-persistence",
    ])
    .env(CHILD_GUARD_ENV, "1")
    // The prompt calls no tools, so waiting for MCP servers to connect only adds start-up time.
    // Claude Code 2.1.274 and later read this; older versions ignore it.
    .env("CLAUDE_CODE_MCP_STARTUP_WAIT_MS", "0");
    if output == CliOutput::Json {
        cmd.args(["--output-format", "json"]);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(output: CliOutput) -> Vec<String> {
        claude_command(std::path::Path::new("claude"), output)
            .as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn json_output_adds_only_the_output_format_flag() {
        let text = args(CliOutput::Text);
        let json = args(CliOutput::Json);
        assert!(!text.iter().any(|a| a == "--output-format"), "{text:?}");
        assert_eq!(json[..text.len()], text[..]);
        assert_eq!(json[text.len()..], ["--output-format", "json"]);
    }
}
