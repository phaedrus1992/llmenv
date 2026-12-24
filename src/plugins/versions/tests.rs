use proptest::prelude::*;
use semver::Version;

use super::{MarketplacePluginEntry, Seen, crosses_major, plugin_root, plugin_version};
use super::{record_sync, take_notice};

fn seen(version: Option<&str>) -> Vec<Seen> {
    vec![Seen {
        key: "m:p".to_owned(),
        label: "p@m".to_owned(),
        version: version.map(|v| Version::parse(v).unwrap()),
    }]
}

#[test]
fn a_new_major_version_warns_and_names_both_versions() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(record_sync(dir.path(), &seen(Some("5.9.2"))).unwrap(), None);
    let warning = record_sync(dir.path(), &seen(Some("6.0.0")))
        .unwrap()
        .unwrap();
    assert!(warning.contains("1 plugin crossed"), "{warning}");
    assert!(warning.contains("p@m  5.9.2 -> 6.0.0"), "{warning}");
}

#[test]
fn the_notice_shows_one_time() {
    let dir = tempfile::tempdir().unwrap();
    record_sync(dir.path(), &seen(Some("5.0.0"))).unwrap();
    let warning = record_sync(dir.path(), &seen(Some("4.0.0"))).unwrap();
    assert_eq!(take_notice(dir.path()).unwrap(), warning);
    assert_eq!(take_notice(dir.path()).unwrap(), None);
}

#[test]
fn a_missing_version_is_stored_and_gives_no_warning() {
    let dir = tempfile::tempdir().unwrap();
    record_sync(dir.path(), &seen(Some("1.0.0"))).unwrap();
    assert_eq!(record_sync(dir.path(), &seen(None)).unwrap(), None);
    assert_eq!(record_sync(dir.path(), &seen(Some("2.0.0"))).unwrap(), None);
}

#[test]
fn a_record_that_cannot_be_parsed_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("plugin-versions.json"), "{").unwrap();
    let err = record_sync(dir.path(), &seen(None)).unwrap_err();
    assert!(format!("{err:#}").contains("remove the file"), "{err:#}");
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
