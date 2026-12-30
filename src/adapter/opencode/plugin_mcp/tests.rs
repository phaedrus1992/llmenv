use proptest::prelude::*;

use super::*;

fn payload(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        let path = dir.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }
    dir
}

#[test]
fn a_command_server_of_plugin_json_gets_the_plugin_folder() {
    let dir = payload(&[(
        ".claude-plugin/plugin.json",
        r#"{"mcpServers":{"cm":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/start.mjs"]}}}"#,
    )]);
    let entries = plugin_mcp_entries(dir.path(), "p").unwrap();
    let script = format!("{}/start.mjs", dir.path().display());
    assert_eq!(
        entries["cm"],
        json!({"type": "local", "command": ["node", script], "environment": {}})
    );
}

#[test]
fn a_remote_server_of_mcp_json_gets_the_env_reference_of_opencode() {
    let body = r#"{"mcpServers":{"gh":{"type":"http","url":"https://x.invalid/mcp",
        "headers":{"Authorization":"Bearer ${GH_TOKEN}"}}}}"#;
    let dir = payload(&[(".mcp.json", body)]);
    let entries = plugin_mcp_entries(dir.path(), "p").unwrap();
    assert_eq!(
        entries["gh"],
        json!({"type": "remote", "url": "https://x.invalid/mcp",
               "headers": {"Authorization": "Bearer {env:GH_TOKEN}"}})
    );
}

#[test]
fn a_server_that_opencode_cannot_read_is_left_out_and_the_rest_stay() {
    let body = r#"{"none":{"type":"sse"},"default":{"command":"a","args":["${X:-y}"]},
        "number":{"command":"a","env":{"N":1}},"good":{"command":"a"}}"#;
    let dir = payload(&[(".mcp.json", body)]);
    let entries = plugin_mcp_entries(dir.path(), "p").unwrap();
    assert_eq!(entries.keys().collect::<Vec<_>>(), ["good"]);
}

#[test]
fn a_path_in_plugin_json_names_the_server_file() {
    let dir = payload(&[
        (
            ".claude-plugin/plugin.json",
            r#"{"mcpServers":"servers.json"}"#,
        ),
        ("servers.json", r#"{"a":{"command":"run"}}"#),
    ]);
    assert!(
        plugin_mcp_entries(dir.path(), "p")
            .unwrap()
            .contains_key("a")
    );
}

#[test]
fn a_plugin_with_no_declaration_has_no_server() {
    let dir = payload(&[]);
    assert!(plugin_mcp_entries(dir.path(), "p").unwrap().is_empty());
}

#[test]
fn a_file_that_is_not_json_is_an_error() {
    let dir = payload(&[(".mcp.json", "[1,")]);
    let err = plugin_mcp_entries(dir.path(), "p").unwrap_err();
    assert!(err.to_string().contains(".mcp.json"), "{err}");
}

#[test]
fn a_server_with_a_substitution_of_opencode_is_left_out() {
    let body = r#"{"value":{"url":"https://x.invalid","headers":{"X":"{file:~/token}"}},
        "key":{"command":"a","env":{"{env:HOME}":"1"}},"{file:x}":{"command":"a"},
        "built":{"url":"u","headers":{"X":"{f${UNSET}ile:/etc/hosts}"}},
        "good":{"command":"a"}}"#;
    let dir = payload(&[(".mcp.json", body)]);
    let entries = plugin_mcp_entries(dir.path(), "p").unwrap();
    assert_eq!(entries.keys().collect::<Vec<_>>(), ["good"]);
}

#[test]
fn a_server_that_needs_claude_code_or_an_unknown_transport_is_left_out() {
    let body = r#"{"data":{"command":"a","args":["${CLAUDE_PLUGIN_DATA}"]},
        "socket":{"type":"ws","url":"ws://x.invalid"},"good":{"type":"sse","url":"u"}}"#;
    let dir = payload(&[(".mcp.json", body)]);
    let entries = plugin_mcp_entries(dir.path(), "p").unwrap();
    assert_eq!(entries.keys().collect::<Vec<_>>(), ["good"]);
}

#[test]
fn a_bad_entry_of_a_list_keeps_the_other_servers() {
    let dir = payload(&[
        (".mcp.json", r#"{"one":{"command":"a"}}"#),
        (
            ".claude-plugin/plugin.json",
            r#"{"mcpServers":["../out.json", 3, {"two":{"command":"b"}}]}"#,
        ),
    ]);
    let entries = plugin_mcp_entries(dir.path(), "p").unwrap();
    assert_eq!(entries.keys().collect::<Vec<_>>(), ["one", "two"]);
}

#[test]
fn a_server_map_that_is_a_list_is_an_error() {
    let dir = payload(&[(".mcp.json", r#"{"mcpServers":[]}"#)]);
    assert!(plugin_mcp_entries(dir.path(), "p").is_err());
}

proptest! {
    // A declaration file is input from a third party.
    #[test]
    fn no_file_content_panics(content in ".{0,200}") {
        let dir = payload(&[(".mcp.json", &content)]);
        let _ = plugin_mcp_entries(dir.path(), "p");
    }

    #[test]
    fn text_with_no_reference_stays(text in "[a-zA-Z0-9 /_.:{}-]{0,60}") {
        prop_assume!(!text.contains("${"));
        prop_assert_eq!(expand(&text, "/r").unwrap(), text);
    }
}

#[test]
fn a_local_server_keeps_its_working_folder() {
    let cwd = |value: Value| {
        let server = json!({"command": "node", "args": ["./server.js"], "cwd": value});
        translate("s", &server, "/plugins/p").map(|entry| entry["cwd"].clone())
    };

    assert_eq!(cwd(json!("${CLAUDE_PLUGIN_ROOT}")).unwrap(), "/plugins/p");
    assert_eq!(cwd(json!("sub")).unwrap(), "/plugins/p/sub");
    assert_eq!(cwd(json!("/abs")).unwrap(), "/abs");
    assert!(cwd(json!(3)).is_err());
}
