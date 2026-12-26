//! The outage notices: one at the first failure, one each hour while events wait, and one when
//! the queue is empty again.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::backlog::Backlog;

const FILE: &str = "transcript-queue-outage.json";
const REPEAT_SECS: i64 = 3600;

#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    noticed_at: i64,
}

/// Record the outcome of one sender run, and return the notice that it calls for. The queue
/// is read only when a notice is possible.
pub(crate) fn notice(state_dir: &Path, sent: usize, failed: bool, now: i64) -> Option<String> {
    let path = state_dir.join(FILE);
    let marker = llmenv_paths::read_file_bounded(&path, 1024)
        .ok()
        .flatten()
        .and_then(|bytes| serde_json::from_slice::<Marker>(&bytes).ok());
    if !failed {
        // Only a record that the server took shows that it accepts records again. Events of a
        // server that no memory entry names can still wait.
        if marker.is_none() || sent == 0 || Backlog::read(state_dir).total() > 0 {
            return None;
        }
        if let Err(e) = std::fs::remove_file(&path) {
            tracing::warn!("cannot delete {}: {e}", path.display());
            return None;
        }
        return Some(
            "llmenv: the memory server accepts transcript records again, and none waits on \
             disk. Fix: none is needed."
                .to_string(),
        );
    }
    if marker.is_some_and(|m| now.saturating_sub(m.noticed_at) < REPEAT_SECS) {
        return None;
    }
    let backlog = Backlog::read(state_dir);
    if backlog.total() == 0 {
        return None;
    }
    let body = serde_json::to_vec(&Marker { noticed_at: now }).ok()?;
    if let Err(e) = llmenv_paths::write_owner_only_atomic(&path, &body) {
        tracing::warn!("cannot write {}: {e}", path.display());
    }
    let age = backlog
        .oldest()
        .map_or(0, |at| now.saturating_sub(at).max(0));
    Some(format!(
        "llmenv: the memory server does not accept transcript records. {} events wait on disk, \
         the oldest for {}. llmenv keeps them for 7 days. Fix: run `llmenv doctor` to check the \
         memory server.",
        backlog.total(),
        age_text(age)
    ))
}

/// The age in minutes below 2 hours, and in hours from there.
pub(crate) fn age_text(secs: i64) -> String {
    let (count, unit) = if secs < 2 * REPEAT_SECS {
        (secs / 60, "minute")
    } else {
        (secs / REPEAT_SECS, "hour")
    };
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s}")
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use crate::session_log::transcript_queue::append::{MAX_QUEUE_BYTES, append};
    use crate::session_log::transcript_queue::folder;
    use crate::session_log::transcript_queue::line::tests::line;

    #[test]
    fn an_outage_gives_one_notice_each_hour_and_one_when_it_ends() {
        let state = tempfile::tempdir().unwrap();
        for content in ["one", "two"] {
            append(state.path(), "s-k", line(content), MAX_QUEUE_BYTES).unwrap();
        }
        let at = line("x").event.ts.parse::<jiff::Timestamp>().unwrap();
        let start = at.as_second() + 3 * REPEAT_SECS;
        let first = notice(state.path(), 0, true, start).unwrap();
        assert!(
            first.contains("2 events wait") && first.contains("for 3 hours"),
            "{first}"
        );
        assert_eq!(notice(state.path(), 0, true, start + REPEAT_SECS - 1), None);
        assert!(notice(state.path(), 0, true, start + REPEAT_SECS).is_some());
        assert_eq!(
            notice(state.path(), 1, false, start),
            None,
            "events still wait"
        );
        std::fs::remove_dir_all(folder(state.path())).unwrap();
        assert_eq!(notice(state.path(), 0, false, start), None, "no send");
        let end = notice(state.path(), 1, false, start).unwrap();
        assert!(end.contains("again"), "{end}");
        assert_eq!(notice(state.path(), 1, false, start), None);
    }
}
