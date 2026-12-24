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
    assert!(err.to_string().contains("5.9.2"), "{err}");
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
