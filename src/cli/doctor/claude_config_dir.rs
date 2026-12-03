//! The Claude Code version check for `CLAUDE_CONFIG_DIR` (#4188).
//!
//! Before 2.1.334, `/memory` and `/statusline` ignore `CLAUDE_CONFIG_DIR`. A user edit then lands
//! in `~/.claude`, which llmenv does not own, and the managed settings ignore it.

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
             /memory and /statusline fix cannot be checked"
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

#[cfg(test)]
mod tests {
    use super::{CheckLevel, config_dir_version_check};

    fn level(check: Option<(CheckLevel, String)>) -> Option<u8> {
        check.map(|(l, _)| match l {
            CheckLevel::Pass => 0,
            CheckLevel::Warn => 1,
            CheckLevel::Info => 2,
        })
    }

    #[test]
    fn no_check_when_the_variable_is_unset() {
        assert_eq!(
            level(config_dir_version_check(false, Some("2.1.333"))),
            None
        );
    }

    #[test]
    fn warns_below_the_release_that_honours_the_variable() {
        assert_eq!(
            level(config_dir_version_check(true, Some("2.1.333"))),
            Some(1)
        );
        assert_eq!(
            level(config_dir_version_check(true, Some("2.0.99"))),
            Some(1)
        );
    }

    #[test]
    fn silent_at_and_above_the_release() {
        assert_eq!(level(config_dir_version_check(true, Some("2.1.334"))), None);
        assert_eq!(level(config_dir_version_check(true, Some("2.1.335"))), None);
        assert_eq!(level(config_dir_version_check(true, Some("3.0.0"))), None);
    }

    #[test]
    fn an_unreadable_version_gives_info_not_a_warning() {
        assert_eq!(level(config_dir_version_check(true, None)), Some(2));
    }

    #[test]
    fn a_pre_release_of_the_release_is_below_it() {
        assert_eq!(
            level(config_dir_version_check(true, Some("2.1.334-beta"))),
            Some(1)
        );
    }

    #[test]
    fn a_version_that_is_not_a_number_gives_info() {
        assert_eq!(
            level(config_dir_version_check(true, Some("nightly"))),
            Some(2)
        );
    }
}
