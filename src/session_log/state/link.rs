//! The link state of one session in the map, and the pending marker that guards a transcript
//! start (#2834).
//!
//! A transcript start writes a pending marker first. When ICM starts the transcript but the link
//! cannot be recorded, the marker stays. Later events then see a start in progress and do not
//! start a second transcript, which would be a second orphan. The marker expires, so a start
//! that failed is tried again later.

use std::path::Path;

use llmenv_paths::write_owner_only_atomic;

use super::{insert_capped, load_at, load_for_write, lock_map};

/// The map value prefix for a transcript start in progress. A real ICM id never has it.
const PENDING_PREFIX: &str = "pending:";

/// The suffix of a pending marker that records a failed start. An older llmenv cannot parse the
/// time in front of it, so it reads the value as an expired marker. It never reads it as an ICM
/// transcript id.
const FAILED_SUFFIX: &str = ":failed";

/// How long a pending or failed marker blocks a new start. A start takes seconds, so a pending
/// marker reaches this age only when its start failed. For a failed marker, this is the delay
/// before the next try. The value is fixed, because only that delay depends on it.
const DEFAULT_PENDING_TTL_SECS: i64 = 600;

/// The link of one session in the map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Link {
    /// No entry, or a pending or failed marker that expired.
    Missing,
    /// A transcript start is in progress, or its link could not be recorded. `since` is the Unix
    /// second the marker was written.
    Pending { since: i64 },
    /// The last transcript start failed at `since`. No event starts another one until the marker
    /// expires, so one outage gives one notice and not one for each event (#4456).
    Failed { since: i64 },
    /// The session is linked to this ICM transcript id.
    Linked(String),
}

/// The link that a map `value` gives at `now` (Unix seconds).
///
/// A marker that does not parse cannot say when it was written, so it counts as expired. A
/// marker dated in the future also counts as expired: after the clock moves backward, it would
/// otherwise block every start until the clock catches up.
fn classify(value: Option<&str>, now: i64) -> Link {
    let Some(value) = value else {
        return Link::Missing;
    };
    let Some(rest) = value.strip_prefix(PENDING_PREFIX) else {
        return Link::Linked(value.to_owned());
    };
    let (since, failed) = match rest.strip_suffix(FAILED_SUFFIX) {
        Some(since) => (since, true),
        None => (rest, false),
    };
    match since.parse::<i64>() {
        Ok(since) if crate::util::ttl::is_within(since, now, DEFAULT_PENDING_TTL_SECS) => {
            if failed {
                Link::Failed { since }
            } else {
                Link::Pending { since }
            }
        }
        Ok(_) => Link::Missing,
        Err(e) => {
            crate::agent_notice::record_logged(format!(
                "a pending session link marker does not hold a time, so the link reads as \
                 missing: {e}. Fix: none is needed, because the next session start writes the \
                 link again."
            ));
            Link::Missing
        }
    }
}

/// Whether a map `value` is a pending marker that has expired at `now`.
pub(super) fn is_expired_marker(value: &str, now: i64) -> bool {
    value.starts_with(PENDING_PREFIX) && classify(Some(value), now) == Link::Missing
}

/// The link of `claude_session_id` in the map at `path`.
///
/// # Errors
/// The map file exists but cannot be read or parsed.
pub(crate) fn link_at(path: &Path, claude_session_id: &str, now: i64) -> anyhow::Result<Link> {
    let map = load_at(path)?;
    Ok(classify(
        map.get(claude_session_id).map(String::as_str),
        now,
    ))
}

/// Write a pending marker for `claude_session_id`, if its link is still `seen`. `false` means
/// another hook changed the link first, so this one must not start a transcript. The write also
/// proves that the map can be written before ICM starts a transcript (#2667).
///
/// # Errors
/// The lock cannot be taken, or the map cannot be read or written.
pub(crate) fn claim_pending_at(
    path: &Path,
    claude_session_id: &str,
    seen: &Link,
    now: i64,
) -> anyhow::Result<bool> {
    let _lock = lock_map(path)?;
    let mut map = load_for_write(path)?;
    let current = classify(map.get(claude_session_id).map(String::as_str), now);
    if current != *seen || matches!(current, Link::Pending { .. }) {
        return Ok(false);
    }
    insert_capped(
        &mut map,
        claude_session_id,
        &format!("{PENDING_PREFIX}{now}"),
        now,
    );
    write_owner_only_atomic(path, serde_json::to_string(&map)?.as_bytes())?;
    Ok(true)
}

/// Write a failed marker for `claude_session_id`, after a start that failed. Later events skip
/// the start until the marker expires (#4456). Returns `false`, and writes nothing, when the
/// session has a real link, because another hook linked it first.
///
/// # Errors
/// The lock cannot be taken, or the map cannot be read or written.
pub(crate) fn mark_failed_at(
    path: &Path,
    claude_session_id: &str,
    now: i64,
) -> anyhow::Result<bool> {
    let _lock = lock_map(path)?;
    let mut map = load_for_write(path)?;
    if let Some(Link::Linked(_)) = map
        .get(claude_session_id)
        .map(|value| classify(Some(value), now))
    {
        return Ok(false);
    }
    insert_capped(
        &mut map,
        claude_session_id,
        &format!("{PENDING_PREFIX}{now}{FAILED_SUFFIX}"),
        now,
    );
    write_owner_only_atomic(path, serde_json::to_string(&map)?.as_bytes())?;
    Ok(true)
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
    use crate::session_log::state::{lookup_session_at, record_session_at};

    fn map_path() -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("transcript-sessions.json");
        (dir, path)
    }

    #[test]
    fn a_failed_marker_blocks_a_start_until_it_expires() {
        let (_dir, path) = map_path();
        let seen = Link::Missing;
        assert!(claim_pending_at(&path, "c1", &seen, 1000).unwrap());
        assert!(mark_failed_at(&path, "c1", 1000).unwrap());
        assert_eq!(
            link_at(&path, "c1", 1100).unwrap(),
            Link::Failed { since: 1000 }
        );
        assert_eq!(link_at(&path, "c1", 1601).unwrap(), Link::Missing);
        assert!(is_expired_marker("pending:1000:failed", 1601));
        assert!(!is_expired_marker("pending:1000:failed", 1100));
    }

    #[test]
    fn a_failed_mark_keeps_a_real_link() {
        let (_dir, path) = map_path();
        record_session_at(&path, "c1", "icm-1").unwrap();
        assert!(!mark_failed_at(&path, "c1", 1000).unwrap());
        assert_eq!(
            link_at(&path, "c1", 1000).unwrap(),
            Link::Linked("icm-1".to_owned())
        );
    }

    #[test]
    fn a_failed_mark_is_written_when_the_pending_marker_is_gone() {
        let (_dir, path) = map_path();
        assert!(mark_failed_at(&path, "c1", 1000).unwrap());
        assert_eq!(
            link_at(&path, "c1", 1000).unwrap(),
            Link::Failed { since: 1000 }
        );
    }

    #[test]
    fn an_older_build_reads_a_failed_marker_as_an_unparsable_pending_marker() {
        // The older build strips `pending:` and parses the rest as a number. The suffix stops it.
        assert!("1000:failed".parse::<i64>().is_err());
    }

    #[test]
    fn a_fresh_marker_is_pending_and_an_old_or_bad_one_is_missing() {
        assert_eq!(classify(None, 1000), Link::Missing);
        assert_eq!(
            classify(Some("pending:1000"), 1000),
            Link::Pending { since: 1000 }
        );
        assert_eq!(
            classify(Some("pending:1000"), 1599),
            Link::Pending { since: 1000 }
        );
        // A marker from the future, after the clock moved backward, does not block a start.
        assert_eq!(classify(Some("pending:2000"), 1000), Link::Missing);
        assert_eq!(classify(Some("pending:1000"), 1600), Link::Missing);
        assert_eq!(classify(Some("pending:x"), 1000), Link::Missing);
        assert_eq!(
            classify(Some("icm-1"), 1000),
            Link::Linked("icm-1".to_owned())
        );
    }

    /// Every session that links a dead transcript loses the link, and no other link moves (#4304).
    #[test]
    fn forgetting_a_dead_transcript_removes_each_link_to_it() {
        let (_dir, path) = map_path();
        record_session_at(&path, "c1", "ok:dead").unwrap();
        record_session_at(&path, "c2", "ok:dead").unwrap();
        record_session_at(&path, "c3", "icm-live").unwrap();
        assert_eq!(forget_icm_session_at(&path, "ok:dead").unwrap(), 2);
        assert_eq!(link_at(&path, "c1", 1000).unwrap(), Link::Missing);
        assert_eq!(link_at(&path, "c2", 1000).unwrap(), Link::Missing);
        assert_eq!(
            link_at(&path, "c3", 1000).unwrap(),
            Link::Linked("icm-live".to_owned())
        );
    }

    #[test]
    fn forgetting_an_id_with_no_link_removes_nothing() {
        let (_dir, path) = map_path();
        record_session_at(&path, "c1", "icm-live").unwrap();
        assert_eq!(forget_icm_session_at(&path, "ok:dead").unwrap(), 0);
        assert_eq!(
            link_at(&path, "c1", 1000).unwrap(),
            Link::Linked("icm-live".to_owned())
        );
    }

    #[test]
    fn a_claim_blocks_a_second_claim_until_it_expires() {
        let (_dir, path) = map_path();
        assert!(claim_pending_at(&path, "c1", &Link::Missing, 1000).unwrap());
        assert_eq!(
            link_at(&path, "c1", 1001).unwrap(),
            Link::Pending { since: 1000 }
        );
        assert!(!claim_pending_at(&path, "c1", &Link::Missing, 1001).unwrap());
        // A lookup for logging sees no transcript while the start is pending.
        assert_eq!(lookup_session_at(&path, "c1").unwrap(), None);
        assert!(
            claim_pending_at(&path, "c1", &Link::Missing, 1000 + DEFAULT_PENDING_TTL_SECS).unwrap()
        );
    }

    #[test]
    fn a_claim_fails_when_another_hook_linked_the_session_first() {
        let (_dir, path) = map_path();
        record_session_at(&path, "c1", "icm-other").unwrap();
        assert!(!claim_pending_at(&path, "c1", &Link::Missing, 1000).unwrap());
        let seen = Link::Linked("icm-other".to_owned());
        assert!(claim_pending_at(&path, "c1", &seen, 1000).unwrap());
    }

    #[test]
    fn an_insert_drops_expired_markers_and_keeps_live_ones() {
        let mut map = std::collections::BTreeMap::new();
        map.insert("old".to_owned(), "pending:0".to_owned());
        map.insert("fresh".to_owned(), "pending:1000".to_owned());
        map.insert("linked".to_owned(), "icm-a".to_owned());
        insert_capped(&mut map, "new", "icm-b", 1000);
        let keys: Vec<&str> = map.keys().map(String::as_str).collect();
        assert_eq!(keys, ["fresh", "linked", "new"]);
    }

    #[test]
    fn a_claim_fails_when_the_lock_file_cannot_be_opened() {
        // A directory where the lock file belongs stops the lock step. The map is not written.
        let (dir, path) = map_path();
        std::fs::create_dir(dir.path().join("transcript-sessions.lock")).unwrap();
        assert!(claim_pending_at(&path, "c1", &Link::Missing, 1000).is_err());
        assert!(!path.exists(), "no map may be written without the lock");
    }

    use proptest::prelude::*;
    proptest! {
        #[test]
        fn classify_follows_the_marker_rules(value in "\\PC{0,24}", now in -10_000i64..10_000) {
            let got = classify(Some(&value), now);
            match value.strip_prefix(PENDING_PREFIX) {
                None => prop_assert_eq!(got, Link::Linked(value.clone())),
                Some(rest) => {
                    let (time, failed) = match rest.strip_suffix(FAILED_SUFFIX) {
                        Some(time) => (time, true),
                        None => (rest, false),
                    };
                    let fresh = time
                        .parse::<i64>()
                        .is_ok_and(|since| (0..DEFAULT_PENDING_TTL_SECS).contains(&now.saturating_sub(since)));
                    prop_assert_eq!(matches!(got, Link::Pending { .. }), fresh && !failed);
                    prop_assert_eq!(matches!(got, Link::Failed { .. }), fresh && failed);
                    prop_assert_eq!(got == Link::Missing, !fresh);
                }
            }
        }

        // Both marker kinds follow the same window, whatever the time and the age.
        #[test]
        fn a_marker_of_either_kind_lasts_only_inside_its_window(
            since in -10_000i64..10_000,
            age in -2_000i64..2_000,
            failed in any::<bool>(),
        ) {
            let suffix = if failed { FAILED_SUFFIX } else { "" };
            let got = classify(Some(&format!("{PENDING_PREFIX}{since}{suffix}")), since + age);
            let inside = (0..DEFAULT_PENDING_TTL_SECS).contains(&age);
            let expected = match (inside, failed) {
                (false, _) => Link::Missing,
                (true, true) => Link::Failed { since },
                (true, false) => Link::Pending { since },
            };
            prop_assert_eq!(got, expected);
        }

        #[test]
        fn a_marker_is_pending_only_inside_its_window(since in -10_000i64..10_000, age in -2_000i64..2_000) {
            let now = since + age;
            let got = classify(Some(&format!("{PENDING_PREFIX}{since}")), now);
            let pending = (0..DEFAULT_PENDING_TTL_SECS).contains(&age);
            prop_assert_eq!(got == (Link::Pending { since }), pending);
        }

        #[test]
        fn a_claim_never_changes_the_other_pairs(
            pairs in prop::collection::vec(("[a-z]{1,8}", "icm-[a-z0-9]{1,8}"), 0..8),
        ) {
            let (_dir, path) = map_path();
            for (claude, icm) in &pairs {
                record_session_at(&path, claude, icm).unwrap();
            }
            let mut before = load_at(&path).unwrap();
            before.remove("new-session-0");
            prop_assert!(claim_pending_at(&path, "new-session-0", &Link::Missing, 1000).unwrap());
            let mut after = load_at(&path).unwrap();
            after.remove("new-session-0");
            prop_assert_eq!(after, before);
        }

        /// After the call no value equals the id, the count is the number of links that held it,
        /// every other pair is unchanged, and a second call removes nothing (#4304).
        #[test]
        fn forgetting_an_id_removes_exactly_its_links(
            pairs in prop::collection::btree_map("[a-z]{1,8}", "icm-[a-z0-9]{1,3}", 0..8),
            target in "icm-[a-z0-9]{1,3}",
        ) {
            let (_dir, path) = map_path();
            for (claude, icm) in &pairs {
                record_session_at(&path, claude, icm).unwrap();
            }
            let before = load_at(&path).unwrap();
            let expected = before.values().filter(|value| **value == target).count();

            prop_assert_eq!(forget_icm_session_at(&path, &target).unwrap(), expected);

            let after = load_at(&path).unwrap();
            let kept: std::collections::BTreeMap<String, String> =
                before.into_iter().filter(|(_, value)| *value != target).collect();
            prop_assert_eq!(after, kept);
            prop_assert_eq!(forget_icm_session_at(&path, &target).unwrap(), 0);
        }
    }
}
