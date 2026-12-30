//! The release tags of a marketplace, `<plugin>--v<version>`.

use std::collections::BTreeMap;

use semver::Version;

/// The releases of `plugin` in the output of `git ls-remote --tags`, with the commit of each.
/// An annotated tag has a second line, `^{}`, with the commit that it names.
pub(super) fn releases(ls_remote: &str, plugin: &str) -> BTreeMap<Version, String> {
    let prefix = format!("refs/tags/{plugin}--v");
    let mut releases = BTreeMap::new();
    for line in ls_remote.lines() {
        let Some((commit, name)) = line.split_once('\t') else {
            continue;
        };
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let (text, peeled) = match rest.strip_suffix("^{}") {
            Some(text) => (text, true),
            None => (rest, false),
        };
        let Ok(version) = Version::parse(text) else {
            continue;
        };
        if peeled {
            releases.insert(version, commit.to_owned());
        } else {
            releases.entry(version).or_insert_with(|| commit.to_owned());
        }
    }
    releases
}

/// The newest release with this major number. A pre-release never matches.
pub(super) fn newest_of_major(
    releases: &BTreeMap<Version, String>,
    major: u64,
) -> Option<&Version> {
    releases
        .keys()
        .rev()
        .find(|v| v.major == major && v.pre.is_empty())
}

/// The newest five versions, for the message about a pin that matches none.
pub(super) fn newest_five(releases: &BTreeMap<Version, String>) -> String {
    if releases.is_empty() {
        return "none".to_owned();
    }
    let names: Vec<String> = releases
        .keys()
        .rev()
        .take(5)
        .map(Version::to_string)
        .collect();
    names.join(", ")
}
