//! The notice for content scopes that the walk could not judge, because part of the working
//! directory cannot be read (#3330, #4254).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The most folders that one notice names.
pub(crate) const NAMED_FOLDERS: usize = 3;

/// `EPERM` on Linux and macOS. A sandbox rule or a system protection returns it, and a file
/// permission returns `EACCES` (13) instead.
const EPERM: i32 = 1;

/// A folder that the content walk could not read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnreadFolder {
    pub(crate) path: PathBuf,
    pub(crate) reason: String,
    pub(crate) os_error: Option<i32>,
}

/// The text of the notice: the unknown scopes, the first folders that failed with the reason of
/// each, and a hint when the error says that a sandbox, not a file permission, refused the read.
pub(crate) fn text(unknown: &BTreeSet<&str>, folders: &[UnreadFolder], total: usize) -> String {
    let named = folders
        .iter()
        .take(NAMED_FOLDERS)
        .map(|f| format!("{} ({})", f.path.display(), f.reason))
        .collect::<Vec<_>>()
        .join("; ");
    let more = total.saturating_sub(folders.len().min(NAMED_FOLDERS));
    let more = if more > 0 {
        format!("; and {more} more")
    } else {
        String::new()
    };
    let sandbox = if folders
        .iter()
        .take(NAMED_FOLDERS)
        .any(|f| f.os_error == Some(EPERM))
    {
        " The error is \"Operation not permitted\", so a sandbox rule or a system protection may \
         have refused the read, and not a file permission."
    } else {
        ""
    };
    format!(
        "llmenv: the content scopes {unknown:?} did not match, and these folders of the working \
         directory cannot be read, so the scopes may match there: {named}{more}. Fix: check the \
         permissions of those folders.{sandbox}"
    )
}

/// The day number of `now`, in whole days since the epoch.
fn day_of(now: std::time::SystemTime) -> u64 {
    now.duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400)
}

/// Whether `notice` is due: it was not shown on `day`. A marker file in `state_dir` holds the day
/// of the last show, one file for each distinct text, so a new set of folders shows again.
fn due(state_dir: &Path, notice: &str, day: u64) -> bool {
    let digest = Sha256::digest(notice.as_bytes());
    let hex: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    let name = format!("unread-scope-notice-{hex}.day");
    let marker = state_dir.join(name);
    if std::fs::read_to_string(&marker).is_ok_and(|text| text.trim() == day.to_string()) {
        return false;
    }
    // A failed write shows the notice again on the next run, so it is never lost.
    if let Err(e) = std::fs::write(&marker, day.to_string()) {
        tracing::debug!("cannot write {}: {e}", marker.display());
    }
    true
}

/// Show `notice` once per day for each distinct text. The hooks run in a new process on every
/// tool call, so a per-process check alone repeats the notice on every call (#4254).
pub(crate) fn show_once_per_day(notice: String) {
    // A unit test must not leave a marker in the real state folder, so a test build always shows.
    let show = cfg!(test)
        || match crate::paths::state_dir() {
            Ok(dir) => due(&dir, &notice, day_of(std::time::SystemTime::now())),
            Err(_) => true,
        };
    if show {
        crate::agent_notice::record_logged(notice);
    } else {
        tracing::debug!("repeat of a notice today: {notice}");
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    fn folder(path: &str, reason: &str, os_error: Option<i32>) -> UnreadFolder {
        UnreadFolder {
            path: PathBuf::from(path),
            reason: reason.to_string(),
            os_error,
        }
    }

    #[test]
    fn the_text_names_each_folder_with_its_reason() {
        let unknown = BTreeSet::from(["helm-chart"]);
        let folders = [folder(
            "/work/locked",
            "Permission denied (os error 13)",
            Some(13),
        )];
        let text = text(&unknown, &folders, 1);
        assert!(
            text.contains("/work/locked (Permission denied (os error 13))"),
            "{text}"
        );
        assert!(text.contains("\"helm-chart\""), "{text}");
        assert!(text.contains("Fix:"), "{text}");
        assert!(!text.contains("sandbox"), "{text}");
        assert!(!text.contains("more"), "{text}");
    }

    #[test]
    fn the_text_names_at_most_three_folders_and_counts_the_rest() {
        let folders: Vec<UnreadFolder> = (0..3)
            .map(|i| folder(&format!("/w/f{i}"), "denied", Some(13)))
            .collect();
        let text = text(&BTreeSet::from(["a"]), &folders, 7);
        assert!(text.contains("/w/f0") && text.contains("/w/f2"), "{text}");
        assert!(text.contains("and 4 more"), "{text}");
    }

    #[test]
    fn an_eperm_error_says_a_sandbox_may_have_refused_the_read() {
        let folders = [folder(
            "/w/x",
            "Operation not permitted (os error 1)",
            Some(1),
        )];
        let text = text(&BTreeSet::from(["a"]), &folders, 1);
        assert!(text.contains("sandbox rule"), "{text}");
    }

    #[test]
    fn a_notice_is_due_once_a_day_for_each_text() {
        let dir = tempfile::tempdir().unwrap();
        assert!(
            due(dir.path(), "notice one", 20_000),
            "the first show is due"
        );
        assert!(
            !due(dir.path(), "notice one", 20_000),
            "the same day is not due again"
        );
        assert!(due(dir.path(), "notice two", 20_000), "another text is due");
        assert!(due(dir.path(), "notice one", 20_001), "the next day is due");
    }
}
