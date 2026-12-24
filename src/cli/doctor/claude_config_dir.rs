//! The Claude Code version check for `CLAUDE_CONFIG_DIR` (#4188).
//!
//! Before 2.1.334, `/memory` and `/statusline` ignore `CLAUDE_CONFIG_DIR`. A user edit then lands
//! in `~/.claude`, which llmenv does not own, and the managed settings ignore it.

use std::path::{Path, PathBuf};

use super::CheckLevel;

/// The first Claude Code release that honours `CLAUDE_CONFIG_DIR` in `/memory` and `/statusline`
/// (its changelog entries for 2.1.334).
const CONFIG_DIR_HONOURED_SINCE: (u64, u64, u64) = (2, 1, 334);

/// The doctor line for the version check. `config_dir_set` says whether the variable is set, and
/// `version` is the detected Claude Code version. `None` means the check is silent. A version
/// that cannot be read, or cannot be compared, gives an info line and never a warning.
pub(super) fn config_dir_version_check(
    config_dir_set: bool,
    version: Option<&str>,
) -> Option<(CheckLevel, String)> {
    if !config_dir_set {
        return None;
    }
    let Some(version) = version else {
        return Some((
            CheckLevel::Info,
            "CLAUDE_CONFIG_DIR is set, but the Claude Code version cannot be read, so the \
             /memory and /statusline fix cannot be checked. Fix: run `claude --version` in this \
             shell, and put claude on PATH if it fails"
                .to_string(),
        ));
    };
    match crate::util::semver::is_release_at_least(version, CONFIG_DIR_HONOURED_SINCE) {
        Some(true) => None,
        Some(false) => Some((
            CheckLevel::Warn,
            format!(
                "Claude Code {version} ignores CLAUDE_CONFIG_DIR in /memory and /statusline, \
                 so edits land in ~/.claude. Fix: update Claude Code to 2.1.334 or newer"
            ),
        )),
        None => Some((
            CheckLevel::Info,
            format!(
                "Claude Code version {version} is not a version number, so it cannot be compared"
            ),
        )),
    }
}

/// Prints each Claude Code check that is not silent.
pub(super) fn print_checks(pass: &str, warn: &str, info: &str) {
    let version = crate::adapter::claude_code::version::detected();
    let config_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    let checks = [
        config_dir_version_check(config_dir.is_some(), version.as_deref()),
        std::env::var_os("HOME").and_then(|home| {
            home_instructions_check(Path::new(&home), config_dir.as_deref(), version.as_deref())
        }),
    ];
    for check in checks.into_iter().flatten() {
        super::print_check(check, pass, warn, info);
    }
}

/// The first release that reads no instructions from `~/.claude` while `CLAUDE_CONFIG_DIR` is
/// set (its changelog entry for 2.1.347).
const HOME_INSTRUCTIONS_DROPPED_SINCE: (u64, u64, u64) = (2, 1, 347);

/// The doctor warning for instructions in `~/.claude` that a llmenv session does not read.
/// llmenv sets `CLAUDE_CONFIG_DIR` for each launch, so the shell of doctor need not have it.
pub(super) fn home_instructions_check(
    home: &Path,
    config_dir: Option<&Path>,
    version: Option<&str>,
) -> Option<(CheckLevel, String)> {
    let version = version?;
    if crate::util::semver::is_release_at_least(version, HOME_INSTRUCTIONS_DROPPED_SINCE)
        != Some(true)
    {
        return None;
    }
    let claude = home.join(".claude");
    // A shell that names ~/.claude itself says nothing about the folder of a llmenv session.
    let config_dir = config_dir.filter(|dir| !same_path(dir, &claude));
    let (file, rules) = (claude.join("CLAUDE.md"), claude.join("rules"));
    let file_lost = holds_text(&file) && !config_dir.is_some_and(|dir| reads_file(dir, &file));
    let rules_lost = holds_rules(&rules, MAX_RULES_DEPTH)
        && !config_dir.is_some_and(|dir| same_path(&dir.join("rules"), &rules));
    let found: Vec<String> = [(file_lost, file), (rules_lost, rules)]
        .into_iter()
        .filter_map(|(holds, path)| holds.then(|| path.display().to_string()))
        .collect();
    if found.is_empty() {
        return None;
    }
    Some((
        CheckLevel::Warn,
        format!(
            "Claude Code {version} does not load {} by itself in a llmenv session, because llmenv \
             sets CLAUDE_CONFIG_DIR. Claude Code keeps them when the CLAUDE.md of that folder has \
             the line `@~/.claude/CLAUDE.md`, and its `rules` folder is a link to ~/.claude/rules. \
             llmenv renders that folder again, so the fix that lasts is to move the text into a \
             llmenv bundle",
            found.join(" and ")
        ),
    ))
}

/// True when the CLAUDE.md of `config_dir` is the home file, or imports it.
fn reads_file(config_dir: &Path, home_file: &Path) -> bool {
    let own = config_dir.join("CLAUDE.md");
    same_path(&own, home_file)
        || std::fs::read_to_string(own).is_ok_and(|text| {
            text.lines()
                .any(|line| line.trim() == "@~/.claude/CLAUDE.md")
        })
}

fn same_path(one: &Path, other: &Path) -> bool {
    matches!((one.canonicalize(), other.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

fn holds_text(file: &Path) -> bool {
    std::fs::metadata(file).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// The depth limit ends the walk of a folder that links back to itself.
const MAX_RULES_DEPTH: u8 = 8;

/// A rule is a `.md` file with text, and it can be in a subfolder.
fn holds_rules(folder: &Path, depth: u8) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                depth > 0 && holds_rules(&path, depth - 1)
            } else {
                path.extension().is_some_and(|ext| ext == "md") && holds_text(&path)
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{CheckLevel, config_dir_version_check, home_instructions_check};

    #[test]
    fn warns_once_for_instructions_in_the_home_folder_from_2_1_347() {
        #![expect(clippy::unwrap_used, reason = "test code")]
        let home = tempfile::tempdir().unwrap();
        let check = |version| home_instructions_check(home.path(), None, version);
        assert_eq!(check(Some("2.1.347")), None);
        std::fs::create_dir_all(home.path().join(".claude/rules")).unwrap();
        std::fs::write(home.path().join(".claude/CLAUDE.md"), "").unwrap();
        std::fs::write(home.path().join(".claude/rules/.DS_Store"), "x").unwrap();
        std::fs::create_dir_all(home.path().join(".claude/rules/sub")).unwrap();
        std::fs::write(home.path().join(".claude/rules/sub/empty.md"), "").unwrap();
        assert_eq!(check(Some("2.1.358")), None);
        std::fs::write(home.path().join(".claude/rules/a.md"), "x").unwrap();
        std::fs::write(home.path().join(".claude/CLAUDE.md"), "x").unwrap();
        let (level, text) = check(Some("2.1.358")).unwrap();
        assert_eq!(level, CheckLevel::Warn);
        assert!(text.contains("CLAUDE.md and "), "{text}");
        assert!(text.contains("@~/.claude/CLAUDE.md"), "{text}");
        assert_eq!(check(Some("2.1.346")), None);
        assert_eq!(check(Some("abc")), None);
        assert_eq!(check(None), None);
        let config = tempfile::tempdir().unwrap();
        std::fs::write(config.path().join("CLAUDE.md"), "a\n@~/.claude/CLAUDE.md\n").unwrap();
        let imported = home_instructions_check(home.path(), Some(config.path()), Some("2.1.358"));
        let (_, text) = imported.unwrap();
        assert!(!text.contains("CLAUDE.md and "), "{text}");
        let claude = home.path().join(".claude");
        let own = home_instructions_check(home.path(), Some(&claude), Some("2.1.358"));
        assert!(own.unwrap().1.contains("CLAUDE.md and "));
        std::fs::remove_file(config.path().join("CLAUDE.md")).unwrap();
        std::os::unix::fs::symlink(claude.join("CLAUDE.md"), config.path().join("CLAUDE.md"))
            .unwrap();
        std::os::unix::fs::symlink(claude.join("rules"), config.path().join("rules")).unwrap();
        let linked = home_instructions_check(home.path(), Some(config.path()), Some("2.1.358"));
        assert_eq!(linked, None);
    }

    #[test]
    fn no_check_when_the_variable_is_unset() {
        assert_eq!(config_dir_version_check(false, Some("2.1.333")), None);
    }

    #[test]
    fn warns_below_the_release_that_honours_the_variable() {
        let warn = Some(CheckLevel::Warn);
        assert_eq!(
            config_dir_version_check(true, Some("2.1.333")).map(|c| c.0),
            warn
        );
        assert_eq!(
            config_dir_version_check(true, Some("2.0.99")).map(|c| c.0),
            warn
        );
    }

    #[test]
    fn silent_at_and_above_the_release() {
        assert_eq!(config_dir_version_check(true, Some("2.1.334")), None);
        assert_eq!(config_dir_version_check(true, Some("2.1.335")), None);
        assert_eq!(config_dir_version_check(true, Some("3.0.0")), None);
    }

    #[test]
    fn an_unreadable_version_gives_info_not_a_warning() {
        assert_eq!(
            config_dir_version_check(true, None).map(|c| c.0),
            Some(CheckLevel::Info)
        );
    }

    #[test]
    fn a_pre_release_of_the_release_is_below_it() {
        assert_eq!(
            config_dir_version_check(true, Some("2.1.334-beta")).map(|c| c.0),
            Some(CheckLevel::Warn)
        );
    }

    #[test]
    fn a_version_that_is_not_a_number_gives_info() {
        assert_eq!(
            config_dir_version_check(true, Some("nightly")).map(|c| c.0),
            Some(CheckLevel::Info)
        );
    }

    proptest::proptest! {
        /// The level follows the version: a warning below 2.1.334 or on a pre-release of it, and
        /// silence on the release and above.
        #[test]
        fn the_level_follows_the_version(
            major in 0u64..4,
            minor in 0u64..3,
            patch in 0u64..400,
            pre in proptest::bool::ANY,
        ) {
            let text = if pre {
                format!("{major}.{minor}.{patch}-beta")
            } else {
                format!("{major}.{minor}.{patch}")
            };
            let base = (major, minor, patch);
            let below = base < (2, 1, 334) || (base == (2, 1, 334) && pre);
            let expected = below.then_some(CheckLevel::Warn);
            proptest::prop_assert_eq!(
                config_dir_version_check(true, Some(&text)).map(|c| c.0),
                expected,
                "version {}",
                text
            );
        }
    }
}
