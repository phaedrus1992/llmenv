use proptest::prelude::*;
use semver::Version;

use super::{MarketplacePluginEntry, Seen, crosses_major, plugin_root, plugin_version};
use super::{amend_notice, record_sync, take_notice, warning_text};

fn seen_as(key: &str, version: Option<&str>) -> Vec<Seen> {
    vec![Seen {
        key: key.to_owned(),
        label: "p@m".to_owned(),
        commit: Some("abc".to_owned()),
        version: version.map(|v| Version::parse(v).unwrap()),
    }]
}

fn seen(version: Option<&str>) -> Vec<Seen> {
    seen_as("m:p", version)
}

#[test]
fn a_new_major_version_crosses_and_names_both_versions() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(record_sync(dir.path(), &seen(Some("5.9.2"))).unwrap(), []);
    let crossed = record_sync(dir.path(), &seen(Some("6.0.0"))).unwrap();
    assert_eq!(crossed[0].old_commit.as_deref(), Some("abc"));
    let text = warning_text(&crossed, &[Some("5".to_owned())]);
    assert!(text.contains("1 plugin crossed"), "{text}");
    assert!(text.contains("p@m  5.9.2 -> 6.0.0"), "{text}");
    assert!(
        text.contains(r#"set "m:p@5" and run `llmenv plugin-sync`"#),
        "{text}"
    );
    assert!(!warning_text(&crossed, &[None]).contains("stay on"));
}

#[test]
fn the_suggested_pin_replaces_the_present_pin_of_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    record_sync(dir.path(), &seen_as("m:p@6", Some("6.0.0"))).unwrap();
    let crossed = record_sync(dir.path(), &seen_as("m:p@6", Some("7.0.0"))).unwrap();
    let text = warning_text(&crossed, &[Some("6".to_owned())]);
    assert!(text.contains(r#""m:p@6""#), "{text}");
}

#[test]
fn the_sync_keeps_every_warning_and_a_session_gets_them_one_time() {
    let dir = tempfile::tempdir().unwrap();
    record_sync(dir.path(), &seen(Some("1.0.0"))).unwrap();
    let first = record_sync(dir.path(), &seen(Some("2.0.0"))).unwrap();
    record_sync(dir.path(), &seen(Some("3.0.0"))).unwrap();
    let short = warning_text(&first, &[]);
    amend_notice(
        dir.path(),
        &short,
        &warning_text(&first, &[Some("1".to_owned())]),
    )
    .unwrap();
    let notice = take_notice(dir.path()).unwrap().unwrap();
    assert!(notice.contains("1.0.0 -> 2.0.0"), "{notice}");
    assert!(notice.contains(r#""m:p@1""#), "{notice}");
    assert!(notice.contains("2.0.0 -> 3.0.0"), "{notice}");
    assert_eq!(take_notice(dir.path()).unwrap(), None);
}

#[test]
fn a_missing_version_is_stored_and_gives_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    record_sync(dir.path(), &seen(Some("1.0.0"))).unwrap();
    assert_eq!(record_sync(dir.path(), &seen(None)).unwrap(), []);
    assert_eq!(record_sync(dir.path(), &seen(Some("2.0.0"))).unwrap(), []);
}

#[test]
fn a_plugin_that_did_not_sync_keeps_its_version_and_two_pins_do_not_mix() {
    let dir = tempfile::tempdir().unwrap();
    record_sync(dir.path(), &seen_as("m:p@5", Some("5.0.0"))).unwrap();
    assert_eq!(record_sync(dir.path(), &[]).unwrap(), []);
    assert_eq!(
        record_sync(dir.path(), &seen_as("m:p@6", Some("6.0.0"))).unwrap(),
        []
    );
    assert_eq!(
        record_sync(dir.path(), &seen_as("m:p@5", Some("5.1.0"))).unwrap(),
        []
    );
    let crossed = record_sync(dir.path(), &seen_as("m:p@5", Some("9.0.0"))).unwrap();
    assert_eq!(crossed.len(), 1);
}

#[test]
fn a_record_that_cannot_be_parsed_starts_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plugin-versions.json");
    std::fs::write(&path, "{").unwrap();
    let err = take_notice(dir.path()).unwrap_err();
    assert!(format!("{err:#}").contains("cannot parse"), "{err:#}");
    assert_eq!(record_sync(dir.path(), &seen(Some("1.0.0"))).unwrap(), []);
    assert_eq!(take_notice(dir.path()).unwrap(), None);
}

#[test]
fn the_version_comes_from_the_manifest() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(plugin_version(dir.path()), None);
    std::fs::write(dir.path().join("plugin.json"), r#"{"version":"1.2.3"}"#).unwrap();
    assert_eq!(plugin_version(dir.path()), Some(Version::new(1, 2, 3)));
    std::fs::write(dir.path().join("plugin.json"), r#"{"version":"1.2"}"#).unwrap();
    assert_eq!(plugin_version(dir.path()), None);
}

#[test]
fn a_source_that_leaves_the_marketplace_has_no_folder() {
    let dir = tempfile::tempdir().unwrap();
    let market = dir.path().join("market");
    std::fs::create_dir_all(market.join("plugins/p")).unwrap();
    let entry = |source: &str| MarketplacePluginEntry {
        name: "p".to_owned(),
        source: source.to_owned(),
        subdir: None,
    };
    let root = |source| plugin_root(dir.path(), "m", &market, &entry(source));
    assert!(root("./plugins/p").is_some());
    assert!(root("./").is_some());
    assert_eq!(root("../"), None);
    assert_eq!(root("npm:pkg"), None);
}

proptest! {
    #[test]
    fn only_a_breaking_step_crosses(a in 0u64..4, b in 0u64..4, c in 0u64..4, d in 0u64..4) {
        let (old, new) = (Version::new(a, b, 0), Version::new(c, d, 1));
        let expected = a != c || (a == 0 && b != d);
        prop_assert_eq!(crosses_major(&old, &new), expected);
        prop_assert_eq!(crosses_major(&new, &old), expected);
    }
}

#[test]
fn each_case_of_the_design_crosses_or_not() {
    for (old, new, crosses) in [
        ("1.2.0", "2.0.0", true),
        ("2.0.0", "1.9.9", true),
        ("0.1.0", "0.2.0", true),
        ("0.1.0", "0.1.5", false),
        ("1.0.0", "1.1.0", false),
    ] {
        let version = |v| Version::parse(v).unwrap();
        assert_eq!(
            crosses_major(&version(old), &version(new)),
            crosses,
            "{old} {new}"
        );
    }
}

#[test]
fn a_record_that_is_not_text_starts_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("plugin-versions.json"), [0xff, 0xfe]).unwrap();
    assert_eq!(record_sync(dir.path(), &seen(Some("1.0.0"))).unwrap(), []);
    assert_eq!(take_notice(dir.path()).unwrap(), None);
}

#[test]
fn a_manifest_of_some_kilobytes_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = format!(r#"{{"version":"1.2.3"}}{}"#, " ".repeat(8 * 1024));
    std::fs::write(dir.path().join("plugin.json"), manifest).unwrap();
    assert_eq!(plugin_version(dir.path()), Some(Version::new(1, 2, 3)));
}

/// #4690: a sync waits while another process holds the record.
#[test]
fn a_sync_waits_for_the_record_lock() {
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().to_path_buf();
    let held = super::lock(&state).unwrap();
    let other = state.clone();
    let sync = std::thread::spawn(move || super::record_sync(&other, &[]).map(|_| ()));
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(
        !state.join("plugin-versions.json").exists(),
        "saved with the lock held"
    );
    drop(held);
    sync.join().unwrap().unwrap();
    assert!(state.join("plugin-versions.json").exists());
}
