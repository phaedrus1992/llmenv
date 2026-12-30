use super::*;

#[test]
fn a_plugin_server_is_written_when_the_manifest_has_no_server() {
    let server = serde_json::json!({"type": "local", "command": ["from-plugin"]});
    let plugin_mcp = BTreeMap::from([("only".to_string(), server.clone())]);
    let config = mcp_config(&MergedManifest::default(), &plugin_mcp).unwrap();
    assert_eq!(config, Some(serde_json::json!({ "only": server })));
}
