//! The session map that an older llmenv wrote: a transcript id, or a marker of a transcript
//! start. This llmenv starts no transcript from a hook, so it only reads the ids.

use std::path::Path;

use llmenv_paths::write_owner_only_atomic;

use super::{load_at, load_for_write, lock_map};

/// The map value prefix for a transcript start. A real ICM id never has it.
const PENDING_PREFIX: &str = "pending:";

/// The transcript id of `claude_session_id` in the map at `path`. A marker is not an id.
///
/// # Errors
/// The map file exists but cannot be read or parsed.
pub(crate) fn linked_id_at(path: &Path, claude_session_id: &str) -> anyhow::Result<Option<String>> {
    let mut map = load_at(path)?;
    Ok(map
        .remove(claude_session_id)
        .filter(|value| !value.starts_with(PENDING_PREFIX)))
}

/// Remove every link whose value is the ICM transcript `icm_session_id`. ICM answered that this id
/// does not exist, so no session may keep it. Otherwise each later event fails the same way (#4304).
///
/// Returns the number of links removed.
///
/// # Errors
/// The lock cannot be taken, or the map cannot be read or written.
pub(crate) fn forget_icm_session_at(path: &Path, icm_session_id: &str) -> anyhow::Result<usize> {
    let _lock = lock_map(path)?;
    let mut map = load_for_write(path)?;
    let before = map.len();
    map.retain(|_, value| value != icm_session_id);
    let removed = before.saturating_sub(map.len());
    if removed > 0 {
        write_owner_only_atomic(path, serde_json::to_string(&map)?.as_bytes())?;
    }
    Ok(removed)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    fn put(path: &Path, session: &str, id: &str) {
        let mut map = load_for_write(path).unwrap();
        map.insert(session.to_string(), id.to_string());
        std::fs::write(path, serde_json::to_string(&map).unwrap()).unwrap();
    }

    #[test]
    fn a_marker_is_not_a_transcript_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript-sessions.json");
        put(&path, "a", "01ICM");
        put(&path, "b", "pending:1000");
        assert_eq!(linked_id_at(&path, "a").unwrap().as_deref(), Some("01ICM"));
        assert_eq!(linked_id_at(&path, "b").unwrap(), None);
        assert_eq!(linked_id_at(&path, "c").unwrap(), None);
    }

    #[test]
    fn forgetting_a_dead_transcript_removes_each_link_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript-sessions.json");
        for (session, id) in [("a", "01DEAD"), ("b", "01DEAD"), ("c", "01LIVE")] {
            put(&path, session, id);
        }
        assert_eq!(forget_icm_session_at(&path, "01DEAD").unwrap(), 2);
        assert_eq!(forget_icm_session_at(&path, "01DEAD").unwrap(), 0);
        assert_eq!(linked_id_at(&path, "c").unwrap().as_deref(), Some("01LIVE"));
    }
}
