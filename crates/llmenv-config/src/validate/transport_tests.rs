//! A key that the transport of an MCP server drops is an error, not a silent loss (#4228).

use super::{Config, ValidateError};
use crate::{McpServer, McpTransport};

fn remote(transport: McpTransport) -> McpServer {
    McpServer {
        name: "a".to_string(),
        when: vec!["t".to_string()],
        transport,
        url: Some("https://example.test/mcp".to_string()),
        ..Default::default()
    }
}

fn config(mcp: McpServer) -> Config {
    Config {
        mcp: vec![mcp],
        ..Config::default()
    }
}

fn ignored_key(error: Result<(), ValidateError>) -> (&'static str, String) {
    match error {
        Err(ValidateError::McpKeyIgnoredByTransport { key, transport, .. }) => (key, transport),
        other => panic!("expected McpKeyIgnoredByTransport, got {other:?}"),
    }
}

#[test]
fn a_remote_mcp_with_a_stdio_key_is_rejected_and_names_the_key() {
    for transport in [McpTransport::Http, McpTransport::Sse] {
        let name = format!("{transport:?}").to_lowercase();
        let with_command = McpServer {
            command: Some("echo".to_string()),
            ..remote(transport)
        };
        let with_args = McpServer {
            args: vec!["--x".to_string()],
            ..remote(transport)
        };
        let with_env = McpServer {
            env: [("KEY".to_string(), "v".to_string())].into(),
            ..remote(transport)
        };
        assert_eq!(
            ignored_key(config(with_command).validate()),
            ("command", name.clone())
        );
        assert_eq!(
            ignored_key(config(with_args).validate()),
            ("args", name.clone())
        );
        assert_eq!(ignored_key(config(with_env).validate()), ("env", name));
    }
}

#[test]
fn a_stdio_mcp_with_a_url_is_rejected() {
    let mcp = McpServer {
        transport: McpTransport::Stdio,
        command: Some("echo".to_string()),
        url: Some("https://example.test/mcp".to_string()),
        ..remote(McpTransport::Stdio)
    };
    assert_eq!(
        ignored_key(config(mcp).validate()),
        ("url", "stdio".to_string())
    );
}

#[test]
fn the_error_names_the_server_the_key_and_the_fix() {
    let mcp = McpServer {
        command: Some("echo".to_string()),
        ..remote(McpTransport::Http)
    };
    let text = config(mcp).validate().unwrap_err().to_string();
    assert!(text.contains("mcp a"), "{text}");
    assert!(text.contains("`command`"), "{text}");
    assert!(text.contains("Remove `command`"), "{text}");
}

#[test]
fn a_remote_mcp_with_headers_and_a_stdio_mcp_with_env_are_accepted() {
    let remote_ok = McpServer {
        headers: [("X".to_string(), "v".to_string())].into(),
        ..remote(McpTransport::Http)
    };
    assert!(config(remote_ok).validate().is_ok());
    let stdio_ok = McpServer {
        transport: McpTransport::Stdio,
        command: Some("echo".to_string()),
        url: None,
        env: [("KEY".to_string(), "v".to_string())].into(),
        ..remote(McpTransport::Stdio)
    };
    assert!(config(stdio_ok).validate().is_ok());
}
