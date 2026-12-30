use std::cell::Cell;
use std::path::Path;

use semver::Version;

use super::git::PinGit;
use super::{PinSync, read_record, tags};
use crate::config::Pin;

const C1: &str = "1111111111111111111111111111111111111111";
const C2: &str = "2222222222222222222222222222222222222222";
const C3: &str = "3333333333333333333333333333333333333333";
const URL: &str = "https://example.com/m.git";

fn line(commit: &str, tag: &str) -> String {
    format!("{commit}\trefs/tags/{tag}\n")
}

#[test]
fn the_newest_release_of_a_major_skips_pre_releases_and_similar_names() {
    let listed = [
        line(C1, "tool--v5.9.2"),
        line(C2, "tool--v5.10.0"),
        line(C3, "tool--v6.0.0-rc.1"),
        line(C3, "tool-extra--v5.99.0"),
        line(C3, "tool--vnext"),
    ]
    .concat();
    let releases = tags::releases(&listed, "tool");
    assert_eq!(
        tags::newest_of_major(&releases, 5),
        Some(&Version::new(5, 10, 0))
    );
    assert_eq!(tags::newest_of_major(&releases, 6), None);
    assert_eq!(tags::newest_five(&releases), "6.0.0-rc.1, 5.10.0, 5.9.2");
}

#[test]
fn an_annotated_tag_gives_the_peeled_commit_in_either_order() {
    for listed in [
        line(C1, "tool--v1.0.0") + &line(C2, "tool--v1.0.0^{}"),
        line(C2, "tool--v1.0.0^{}") + &line(C1, "tool--v1.0.0"),
    ] {
        let releases = tags::releases(&listed, "tool");
        assert_eq!(releases.get(&Version::new(1, 0, 0)), Some(&C2.to_owned()));
    }
}

/// A remote with one release per commit, and a plugin folder that the fetch writes.
struct FakeGit {
    listed: String,
    listings: Cell<usize>,
    source: &'static str,
    fail: bool,
}

impl FakeGit {
    fn new(listed: String) -> Self {
        Self {
            listed,
            listings: Cell::new(0),
            source: "./plugins/tool",
            fail: false,
        }
    }
}

impl PinGit for FakeGit {
    fn tags(&self, _url: &str) -> anyhow::Result<String> {
        self.listings.set(self.listings.get() + 1);
        if self.fail {
            anyhow::bail!("no network");
        }
        Ok(self.listed.clone())
    }

    fn fetch(&self, _url: &str, commit: &str, dest: &Path) -> anyhow::Result<()> {
        // `create_dir_all` fails on macOS for a path that ends in `./`.
        let plugin = dest.join(self.source.trim_start_matches("./"));
        std::fs::create_dir_all(&plugin)?;
        std::fs::create_dir_all(dest.join(".claude-plugin"))?;
        let manifest = format!(
            r#"{{"name":"m","plugins":[{{"name":"tool","source":"{}"}}]}}"#,
            self.source
        );
        std::fs::write(dest.join(".claude-plugin/marketplace.json"), manifest)?;
        let version = if commit == C1 { "5.9.2" } else { "5.10.0" };
        std::fs::write(
            plugin.join("plugin.json"),
            format!(r#"{{"version":"{version}"}}"#),
        )?;
        Ok(())
    }
}

#[test]
fn a_major_pin_writes_a_record_and_lists_the_tags_one_time() {
    let cache = tempfile::tempdir().unwrap();
    let git = FakeGit::new(line(C1, "tool--v5.9.2") + &line(C2, "tool--v5.10.0"));
    let mut sync = PinSync::with_git(cache.path(), &git);
    let pin = Pin::Major(5);
    let record = sync.sync("m", URL, "tool", &pin).unwrap();
    assert_eq!(record.commit, C2);
    assert_eq!(record.tag.as_deref(), Some("tool--v5.10.0"));
    assert_eq!(record.version.as_deref(), Some("5.10.0"));
    assert_eq!(record.plugin_dir, "plugins/tool");
    sync.sync("m", URL, "tool", &Pin::Exact(Version::new(5, 9, 2)))
        .unwrap();
    assert_eq!(git.listings.get(), 1);
    let read = read_record(cache.path(), "m", "tool", &pin)
        .unwrap()
        .unwrap();
    assert_eq!(read, record);
    assert!(
        read.plugin_root(cache.path(), "m")
            .unwrap()
            .ends_with("plugins/tool")
    );
}

#[test]
fn a_failed_lookup_keeps_the_old_record() {
    let cache = tempfile::tempdir().unwrap();
    let pin = Pin::Major(5);
    let good = FakeGit::new(line(C1, "tool--v5.9.2"));
    let record = PinSync::with_git(cache.path(), &good)
        .sync("m", URL, "tool", &pin)
        .unwrap();
    let mut bad = FakeGit::new(String::new());
    bad.fail = true;
    let mut sync = PinSync::with_git(cache.path(), &bad);
    assert!(sync.sync("m", URL, "tool", &pin).is_err());
    let kept = read_record(cache.path(), "m", "tool", &pin).unwrap();
    assert_eq!(kept, Some(record));
}

#[test]
fn a_pin_that_no_tag_matches_names_the_versions_that_exist() {
    let cache = tempfile::tempdir().unwrap();
    let git = FakeGit::new(line(C1, "tool--v5.9.2"));
    let err = PinSync::with_git(cache.path(), &git)
        .sync("m", URL, "tool", &Pin::Major(7))
        .unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("The newest versions are: 5.9.2. Fix:"),
        "{text}"
    );
}

#[test]
fn a_commit_pin_needs_no_tags_and_takes_a_plugin_at_the_root() {
    let cache = tempfile::tempdir().unwrap();
    let mut git = FakeGit::new(String::new());
    git.source = "./";
    let record = PinSync::with_git(cache.path(), &git)
        .sync("m", URL, "tool", &Pin::Commit(C1.to_owned()))
        .unwrap();
    assert_eq!((record.plugin_dir.as_str(), record.tag), ("", None));
    assert_eq!(git.listings.get(), 0);
}

#[test]
fn a_missing_clone_gives_no_plugin_folder() {
    let cache = tempfile::tempdir().unwrap();
    let git = FakeGit::new(String::new());
    let record = PinSync::with_git(cache.path(), &git)
        .sync("m", URL, "tool", &Pin::Commit(C1.to_owned()))
        .unwrap();
    std::fs::remove_dir_all(cache.path().join("plugin-pins/m").join(C1)).unwrap();
    assert_eq!(record.plugin_root(cache.path(), "m"), None);
}

#[test]
fn a_source_outside_the_marketplace_is_refused() {
    let cache = tempfile::tempdir().unwrap();
    for source in ["./../up", "./a/../../up"] {
        let mut git = FakeGit::new(String::new());
        git.source = source;
        let err = PinSync::with_git(cache.path(), &git)
            .sync("m", URL, "tool", &Pin::Commit(C1.to_owned()))
            .unwrap_err();
        assert!(
            err.to_string().contains("inside the repo"),
            "{source}: {err:#}"
        );
        std::fs::remove_dir_all(cache.path().join("plugin-pins")).ok();
    }
}

#[test]
fn a_record_that_names_a_folder_outside_its_clone_gives_none() {
    let cache = tempfile::tempdir().unwrap();
    let git = FakeGit::new(String::new());
    let mut record = PinSync::with_git(cache.path(), &git)
        .sync("m", URL, "tool", &Pin::Commit(C1.to_owned()))
        .unwrap();
    record.plugin_dir = "..".to_owned();
    assert_eq!(record.plugin_root(cache.path(), "m"), None);
}

#[test]
fn a_live_manifest_with_a_plugin_root_takes_no_pin() {
    let live = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(live.path().join(".claude-plugin")).unwrap();
    let path = live.path().join(".claude-plugin/marketplace.json");
    std::fs::write(&path, r#"{"name":"m","plugins":[]}"#).unwrap();
    assert!(PinSync::check_live(live.path()).is_ok());
    std::fs::write(&path, r#"{"name":"m","metadata":{"pluginRoot":"./p"}}"#).unwrap();
    assert!(PinSync::check_live(live.path()).is_err());
}

#[test]
fn the_suggested_pin_holds_the_old_version_and_only_where_a_pin_is_accepted() {
    let cache = tempfile::tempdir().unwrap();
    let live = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(live.path().join(".claude-plugin")).unwrap();
    let manifest = live.path().join(".claude-plugin/marketplace.json");
    let entries = r#"{"name":"m","plugins":[{"name":"tool","source":"./t"},
        {"name":"far","source":"https://example.com/far.git"}]}"#;
    std::fs::write(&manifest, entries).unwrap();
    let git = FakeGit::new(line(C1, "tool--v5.9.2") + &line(C2, "tool--v0.3.0"));
    let mut sync = PinSync::with_git(cache.path(), &git);
    let mut pin = |name: &str, source: &str, plugin: &str, old: &str| {
        let market = (name, source, live.path());
        sync.pin_for(market, plugin, &Version::parse(old).unwrap(), Some(C3))
    };
    assert_eq!(pin("m", URL, "tool", "5.1.0").as_deref(), Some("5"));
    assert_eq!(pin("m", URL, "tool", "0.3.0").as_deref(), Some("0.3.0"));
    assert_eq!(pin("m", URL, "tool", "4.0.0").as_deref(), Some(C3));
    assert_eq!(pin("m", "/srv/m", "tool", "5.1.0"), None);
    assert_eq!(pin("claude-plugins-official", URL, "tool", "5.1.0"), None);
    assert_eq!(pin("m", URL, "far", "5.1.0"), None);
    std::fs::write(&manifest, r#"{"name":"m","metadata":{"pluginRoot":"./p"}}"#).unwrap();
    assert_eq!(pin("m", URL, "tool", "5.1.0"), None);
}

proptest::proptest! {
    #[test]
    fn any_remote_output_gives_only_releases_of_the_plugin(text in "(?s).{0,200}") {
        for (version, commit) in tags::releases(&text, "tool") {
            proptest::prop_assert!(!commit.contains('\t'));
            let tag = format!("refs/tags/tool--v{version}");
            proptest::prop_assert!(text.contains(&tag), "{}", tag);
        }
    }

    #[test]
    fn every_listed_release_is_read(major in 0u64..50, minor in 0u64..50, patch in 0u64..50) {
        let version = Version::new(major, minor, patch);
        let releases = tags::releases(&line(C1, &format!("tool--v{version}")), "tool");
        proptest::prop_assert_eq!(releases.get(&version).map(String::as_str), Some(C1));
    }
}

proptest::proptest! {
    #[test]
    fn the_newest_of_a_major_is_the_highest_full_release(
        versions in proptest::collection::vec((0u64..3, 0u64..20, proptest::bool::ANY), 0..12),
        major in 0u64..3,
    ) {
        let listed: String = versions
            .iter()
            .map(|(major, minor, pre)| {
                let suffix = if *pre { "-rc.1" } else { "" };
                line(C1, &format!("tool--v{major}.{minor}.0{suffix}"))
            })
            .collect();
        let expected = versions
            .iter()
            .filter(|(m, _, pre)| *m == major && !pre)
            .map(|(m, minor, _)| Version::new(*m, *minor, 0))
            .max();
        let releases = tags::releases(&listed, "tool");
        proptest::prop_assert_eq!(tags::newest_of_major(&releases, major).cloned(), expected);
    }
}

#[test]
fn a_name_that_is_not_safe_as_a_folder_has_no_record() {
    let cache = tempfile::tempdir().unwrap();
    let pin = Pin::Major(5);
    for (marketplace, plugin) in [("..", "tool"), ("m", "../tool")] {
        let git = FakeGit::new(line(C1, "tool--v5.0.0"));
        let mut sync = PinSync::with_git(cache.path(), &git);
        let commit = Pin::Commit(C1.to_owned());
        assert!(sync.sync(marketplace, URL, plugin, &commit).is_err());
        assert_eq!(
            read_record(cache.path(), marketplace, plugin, &pin).unwrap(),
            None
        );
    }
    for (marketplace, plugin) in [("..", "tool"), ("m", "../tool")] {
        assert!(super::record_path(cache.path(), marketplace, plugin, &pin).is_none());
    }
    assert!(super::clone_path(cache.path(), "..", C1).is_none());
    assert!(super::clone_path(cache.path(), "m", "main").is_none());
}

/// The size limit of a record is far above the size of a real one.
#[test]
fn a_record_of_some_kilobytes_is_read() {
    let cache = tempfile::tempdir().unwrap();
    let git = FakeGit::new(String::new());
    let pin = Pin::Commit(C1.to_owned());
    PinSync::with_git(cache.path(), &git)
        .sync("m", URL, "tool", &pin)
        .unwrap();
    let path = super::record_path(cache.path(), "m", "tool", &pin).unwrap();
    let padded = std::fs::read_to_string(&path).unwrap() + &" ".repeat(8 * 1024);
    std::fs::write(&path, padded).unwrap();
    assert!(
        read_record(cache.path(), "m", "tool", &pin)
            .unwrap()
            .is_some()
    );
}
