//! Reads the session store for listings and orders the `session ls` rows.

use std::path::Path;

use anyhow::Context;

#[cfg(test)]
use super::SESSION_READS;
use super::{Session, filter, sessions_dir};
use crate::util::time::RecordId;

/// Parse the JSON of one session file, then heal its `started_at`. `sort_listing` orders on that
/// field, so a value that does not parse reads as the time of the file, with one notice (#3882,
/// #3910). Every strict read of a session file uses this, so one file gets one value.
///
/// # Errors
/// Errors if `content` is not session JSON. The message names the file and the fix.
pub(super) fn parse_session(content: &str, path: &Path) -> anyhow::Result<Session> {
    let mut session: Session = serde_json::from_str(content).with_context(|| {
        format!(
            "session file {} is not valid session JSON. Repair or delete the file, then retry",
            path.display()
        )
    })?;
    let record = format!("session '{}'", session.id);
    crate::util::time::heal_stored_field(&mut session.started_at, "started_at", &record, path);
    Ok(session)
}

/// Every session in the store, failing on any file that cannot be read or parsed, or that has a
/// `started_at` that is not RFC 3339. A corrupt file is an error that names the file, not a
/// skipped entry.
/// The Stop reminder needs the full set, so a missing task in it must come from a real absence
/// and not from a corrupt file (#2628).
///
/// # Errors
/// Returns an error if the store cannot be read or any session file is corrupt.
pub(crate) fn list_sessions_strict(state_dir: &Path) -> anyhow::Result<Vec<Session>> {
    #[cfg(test)]
    SESSION_READS.with(|reads| reads.set(reads.get() + 1));
    let dir = sessions_dir(state_dir);
    // The folder is llmenv's own, so one that cannot be read is set to 0700 and listed again.
    let Some(entries) = crate::materialize::cache::read_dir_healing(&dir)
        .with_context(|| format!("reading sessions dir {}", dir.display()))?
    else {
        return Ok(Vec::new());
    };
    // A fixed order, so the file named in an error is the same on every run.
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_key(|e| e.as_ref().ok().map(std::fs::DirEntry::path));
    let mut sessions = Vec::new();
    for entry in entries {
        let path = entry
            .with_context(|| format!("reading an entry of {}", dir.display()))?
            .path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            tracing::debug!(path = %path.display(), "skipped a store entry that is not a .json file");
            continue;
        }
        let content = crate::paths::bounded::state_text_io(&path)
            .with_context(|| format!("reading session file {}", path.display()))?;
        let session = parse_session(&content, &path)?;
        sessions.push(session);
    }
    Ok(sessions)
}

/// Every open session tagged with `project`, read strictly. A corrupt session file is an error that names the file,
/// so its tasks are not dropped without a word (#2665).
///
/// # Errors
/// Returns an error if the sessions directory cannot be read or a session file is corrupt.
pub(crate) fn open_sessions_strict(
    state_dir: &Path,
    project: &str,
) -> anyhow::Result<Vec<Session>> {
    Ok(filter::open_visible(
        &list_sessions_strict(state_dir)?,
        project,
        None,
    ))
}

/// Orders the `session ls` rows: sessions of `project` first, then by start time, then by id.
/// Two sessions with the same start time are ordered by id, so the order does not depend on the
/// order that `read_dir` returns the files in. The strict read refuses an unreadable start time.
pub(crate) fn sort_listing(sessions: &mut [Session], project: &str) {
    sessions.sort_by(|a, b| {
        (a.project != project)
            .cmp(&(b.project != project))
            .then_with(|| {
                crate::util::time::cmp_instants(
                    &a.started_at,
                    RecordId(&a.id),
                    &b.started_at,
                    RecordId(&b.id),
                    "session started_at",
                )
                .then_with(|| a.id.cmp(&b.id))
            })
    });
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "a test fails loudly when its fixture is wrong"
)]
mod tests {
    use super::{Session, list_sessions_strict, parse_session, sessions_dir, sort_listing};
    use proptest::prelude::*;
    use tempfile::TempDir;

    fn session(id: &str, project: &str, started_at: &str) -> Session {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": null,
            "project": project,
            "started_at": started_at,
            "last_activity": started_at,
        }))
        .expect("a minimal session parses")
    }

    #[test]
    fn the_strict_read_names_the_file_that_sorts_first() {
        let dir = TempDir::new().expect("test");
        std::fs::create_dir_all(sessions_dir(dir.path())).expect("test");
        for name in ["b.json", "c.json", "a.json"] {
            std::fs::write(sessions_dir(dir.path()).join(name), "{ not json").expect("test");
        }
        let err = list_sessions_strict(dir.path()).expect_err("corrupt files must fail");
        assert!(format!("{err:#}").contains("a.json"), "{err:#}");
    }

    /// An unreadable sessions folder is set to 0700 and listed, not an error that blocks the
    /// Stop reminder.
    #[cfg(unix)]
    #[test]
    fn the_strict_read_heals_an_unreadable_sessions_folder() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new().expect("test");
        let folder = sessions_dir(dir.path());
        std::fs::create_dir_all(&folder).expect("test");
        let good = serde_json::to_string(&session("heal-final", "p", "2026-01-01T00:00:00Z"))
            .expect("serialize");
        std::fs::write(folder.join("heal-final.json"), good).expect("test");
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o000)).expect("test");

        let sessions = list_sessions_strict(dir.path()).expect("an owned folder is healed");

        let mode = std::fs::metadata(&folder)
            .expect("test")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700, "the folder is healed: {mode:o}");
        assert_eq!(sessions.len(), 1);
    }

    #[test]
    fn the_strict_read_heals_an_unreadable_started_at_and_says_so() {
        let dir = TempDir::new().expect("test");
        std::fs::create_dir_all(sessions_dir(dir.path())).expect("test");
        let path = sessions_dir(dir.path()).join("heal-3910.json");
        let bad =
            serde_json::to_string(&session("heal-3910", "p", "yesterday")).expect("serialize");
        std::fs::write(&path, &bad).expect("test");

        let sessions = list_sessions_strict(dir.path()).expect("a bad started_at is healed");
        let read = sessions.iter().find(|s| s.id == "heal-3910").expect("kept");
        assert!(crate::util::time::validate_stored(&read.started_at).is_ok());
        assert_ne!(read.started_at, "yesterday");
        assert_eq!(
            std::fs::read_to_string(&path).expect("test"),
            bad,
            "a read does not write"
        );
        crate::agent_notice::assert_noticed(&[
            "heal-3910",
            "started_at",
            "\"yesterday\"",
            &path.display().to_string(),
            &read.started_at,
        ]);
    }

    /// Code 0 is an unreadable start time. Codes 1 to 3 are readable instants.
    fn started_at(code: u8) -> String {
        match code {
            0 => "garbage".to_string(),
            n => format!("2026-01-01T00:00:0{n}Z"),
        }
    }

    proptest! {
        // A session that was written reads back as the same session.
        #[test]
        fn a_written_session_reads_back(
            id in "[a-z0-9]{1,8}",
            project in "[a-z]{1,6}",
            secs in 0i64..1_700_000_000,
        ) {
            let at = jiff::Timestamp::from_second(secs).expect("in range").to_string();
            let written = session(&id, &project, &at);
            let text = serde_json::to_string(&written).expect("serialize");
            let read = parse_session(&text, std::path::Path::new("s.json")).expect("valid");
            prop_assert_eq!(read, written);
        }

        // Any text gives a result and never a panic. A session that parses always has a start
        // time that is RFC 3339.
        #[test]
        fn any_text_gives_a_result_and_a_session_has_a_valid_start(text in "\\PC{0,200}") {
            if let Ok(read) = parse_session(&text, std::path::Path::new("s.json")) {
                prop_assert!(crate::util::time::validate_stored(&read.started_at).is_ok());
            }
        }

        // The strict read keeps the session. A start time that was good and not in the future
        // stays as it is, and any other value reads as a readable time (#3882, #3910).
        #[test]
        fn the_strict_read_keeps_a_good_start_and_heals_any_other(
            started_at in prop_oneof![
                (0i64..4_000_000_000).prop_map(|s| jiff::Timestamp::from_second(s)
                    .expect("in range")
                    .to_string()),
                "\\PC{0,30}",
            ],
        ) {
            let dir = TempDir::new().expect("test");
            std::fs::create_dir_all(sessions_dir(dir.path())).expect("test");
            let body = serde_json::to_string(&session("p1", "p", &started_at)).expect("serialize");
            std::fs::write(sessions_dir(dir.path()).join("p1.json"), body).expect("test");
            let read = list_sessions_strict(dir.path()).expect("the read keeps the session");
            prop_assert_eq!(read.len(), 1);
            prop_assert!(crate::util::time::validate_stored(&read[0].started_at).is_ok());
            let past = started_at
                .parse::<jiff::Timestamp>()
                .is_ok_and(|ts| ts <= jiff::Timestamp::now());
            if past {
                prop_assert_eq!(&read[0].started_at, &started_at);
            }
        }

        // The listing must not depend on the order of the input. Unreadable start times compare
        // equal, so only the id keeps the order fixed.
        #[test]
        fn sort_listing_does_not_depend_on_input_order(
            rows in proptest::collection::vec(("[a-c]{1,2}", "[pq]", 0u8..4), 0..10),
        ) {
            let mut forward: Vec<Session> = rows
                .iter()
                .map(|(id, project, code)| session(id, project, &started_at(*code)))
                .collect();
            let mut backward = forward.clone();
            backward.reverse();
            sort_listing(&mut forward, "p");
            sort_listing(&mut backward, "p");
            let ids = |s: &[Session]| s.iter().map(|x| x.id.clone()).collect::<Vec<_>>();
            prop_assert_eq!(ids(&forward), ids(&backward));
        }
    }
}
