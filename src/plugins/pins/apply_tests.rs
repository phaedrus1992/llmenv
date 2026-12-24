use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::apply_pins;
use crate::config::Pin;
use crate::plugins::resolve::{ResolvedMarketplace, ResolvedPlugin};

const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn manifest(dir: &Path, plugins: Value) {
    let text = json!({"name": "m", "plugins": plugins}).to_string();
    write(&dir.join(".claude-plugin/marketplace.json"), &text);
}

/// A live clone with `other` only, and a pinned clone of `tool` at `commit` with its record.
fn fixture(cache: &Path, commit: &str) -> PathBuf {
    let live = cache.join("marketplaces/m");
    manifest(&live, json!([{"name": "other", "source": "./other"}]));
    write(&live.join(".claude-plugin/extra.json"), "{}");
    write(&live.join("other/plugin.json"), "{}");
    write(&live.join(".git/HEAD"), "x");
    let clone = cache.join("plugin-pins/m").join(commit);
    manifest(
        &clone,
        json!([{"name": "tool", "source": "./p/tool", "strict": false}]),
    );
    write(&clone.join("p/tool/plugin.json"), r#"{"version":"5.0.0"}"#);
    let record = json!({"format": 1, "commit": commit, "tag": null, "version": "5.0.0",
        "plugin_dir": "p/tool", "looked_up_at": 0});
    write(
        &cache.join("plugin-pins/m/tool@5.json"),
        &record.to_string(),
    );
    live
}

fn inputs(live: &Path) -> (Vec<ResolvedMarketplace>, Vec<ResolvedPlugin>) {
    let marketplace = ResolvedMarketplace {
        name: "m".to_owned(),
        source: "https://example.com/m.git".to_owned(),
        install_location: Some(live.to_string_lossy().into_owned()),
        head: Some("aaaa".to_owned()),
        live_location: None,
    };
    let plugin = |name: &str, pin| ResolvedPlugin {
        marketplace: "m".to_owned(),
        plugin: name.to_owned(),
        pin,
        ..Default::default()
    };
    (
        vec![marketplace],
        vec![plugin("tool", Some(Pin::Major(5))), plugin("other", None)],
    )
}

#[test]
fn a_pinned_plugin_comes_from_the_assembled_folder() {
    let cache = tempfile::tempdir().unwrap();
    let live = fixture(cache.path(), C1);
    let (mut marketplaces, mut plugins) = inputs(&live);

    assert_eq!(
        apply_pins(cache.path(), &mut marketplaces, &mut plugins),
        []
    );

    let folder = PathBuf::from(marketplaces[0].install_location.clone().unwrap());
    assert!(folder.starts_with(cache.path().join("marketplaces-assembled")));
    assert_eq!(marketplaces[0].live_location.as_deref(), live.to_str());
    assert_eq!(plugins[0].git_commit_sha.as_deref(), Some(C1));
    assert!(
        plugins[0]
            .install_path
            .as_deref()
            .unwrap()
            .ends_with("p/tool")
    );
    assert!(folder.join(".llmenv-pins/tool/plugin.json").is_file());
    assert!(folder.join("other/plugin.json").is_file());
    assert!(folder.join(".claude-plugin/extra.json").is_file());
    assert!(!folder.join(".git").exists());
    let text = std::fs::read_to_string(folder.join(".claude-plugin/marketplace.json")).unwrap();
    let built: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(built["plugins"][0]["name"], "other");
    assert_eq!(built["plugins"][1]["source"], "./.llmenv-pins/tool");
    assert_eq!(built["plugins"][1]["strict"], false);
}

#[test]
fn a_plugin_with_no_synced_copy_is_dropped_and_the_live_copy_stays_out() {
    let cache = tempfile::tempdir().unwrap();
    let live = fixture(cache.path(), C1);
    std::fs::remove_dir_all(cache.path().join("plugin-pins/m").join(C1)).unwrap();
    let (mut marketplaces, mut plugins) = inputs(&live);

    let dropped = apply_pins(cache.path(), &mut marketplaces, &mut plugins);

    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].2.contains("not synced"), "{}", dropped[0].2);
    assert_eq!(
        plugins
            .iter()
            .map(|p| p.plugin.as_str())
            .collect::<Vec<_>>(),
        ["other"]
    );
    assert_eq!(marketplaces[0].install_location.as_deref(), live.to_str());
}

#[test]
fn two_pinned_commits_give_two_folders() {
    let cache = tempfile::tempdir().unwrap();
    let folder = |commit| {
        let live = fixture(cache.path(), commit);
        let (mut marketplaces, mut plugins) = inputs(&live);
        apply_pins(cache.path(), &mut marketplaces, &mut plugins);
        marketplaces[0].install_location.clone().unwrap()
    };
    assert_ne!(folder(C1), folder(C2));
}

#[test]
fn a_plugin_root_in_the_live_manifest_drops_the_pinned_plugin() {
    let cache = tempfile::tempdir().unwrap();
    let live = fixture(cache.path(), C1);
    let text = json!({"name": "m", "metadata": {"pluginRoot": "./p"}, "plugins": []}).to_string();
    write(&live.join(".claude-plugin/marketplace.json"), &text);
    let (mut marketplaces, mut plugins) = inputs(&live);

    let dropped = apply_pins(cache.path(), &mut marketplaces, &mut plugins);

    assert!(dropped[0].2.contains("see the log"), "{}", dropped[0].2);
    assert_eq!(plugins.len(), 1);
}

#[test]
fn a_pinned_plugin_of_a_marketplace_that_did_not_sync_is_dropped() {
    let cache = tempfile::tempdir().unwrap();
    let live = fixture(cache.path(), C1);
    let (_, mut plugins) = inputs(&live);

    let dropped = apply_pins(cache.path(), &mut [], &mut plugins);

    assert_eq!(dropped.len(), 1);
    assert!(
        dropped[0].2.contains("marketplace is not synced"),
        "{}",
        dropped[0].2
    );
    assert_eq!(plugins.len(), 1);
}

#[test]
fn the_pinned_copy_stays_when_the_live_marketplace_moves_the_plugin() {
    let cache = tempfile::tempdir().unwrap();
    let live = fixture(cache.path(), C1);
    manifest(&live, json!([{"name": "tool", "source": "./moved"}]));
    write(&live.join("moved/plugin.json"), r#"{"version":"9.0.0"}"#);
    let (mut marketplaces, mut plugins) = inputs(&live);

    assert_eq!(
        apply_pins(cache.path(), &mut marketplaces, &mut plugins),
        []
    );

    let folder = PathBuf::from(marketplaces[0].install_location.clone().unwrap());
    let text = std::fs::read_to_string(folder.join(".llmenv-pins/tool/plugin.json")).unwrap();
    assert!(text.contains("5.0.0"), "{text}");
}
