//! The once-per-outage gate for the notice of a failed session log record (#4295).
//!
//! A record job that fails claims a marker file for its session and its failure kind. A later
//! failure of the same kind finds the marker and adds no notice, so the agent sees one notice for
//! an outage, not one for each event. A record that succeeds removes the markers of its session.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The start of each marker file name in the state folder.
const MARKER_PREFIX: &str = "session-log-record.outage.";

/// A marker that no record has removed for this long belongs to a session that ended in the outage.
/// Seven days is the keep time of the other per-session files in the state folder.
const STALE_MARKER_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The longest session id part of a marker name. A real id is a ULID or a UUID, well under this.
const MAX_SESSION_PART: usize = 64;

/// The failure that a marker stands for. Each kind has its own cause and fix, so each gets its own
/// notice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The memory server did not accept the record.
    Server,
    /// The job could not read its input or its config.
    State,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Server => "server",
            Kind::State => "state",
        }
    }
}

/// The markers of one session in one state folder.
pub(super) struct Outage {
    dir: PathBuf,
    session: String,
}

impl Outage {
    /// The markers of `session_id` in the state folder `dir`.
    pub(super) fn new(dir: &Path, session_id: &str) -> Self {
        Self {
            dir: dir.to_path_buf(),
            session: file_part(session_id),
        }
    }

    /// The markers of the session that the record payload names, in the state folder of this
    /// process. `None` when the state folder cannot be resolved. The notice may then repeat, and
    /// the cause is logged.
    pub(super) fn for_payload(payload_json: &str) -> Option<Self> {
        let session = crate::trace::json_str(payload_json, "session_id").unwrap_or_default();
        match crate::paths::state_dir() {
            Ok(dir) => Some(Self::new(&dir, &session)),
            Err(e) => {
                tracing::error!(
                    error = %e,
                    "cannot find the state folder for the session log outage marker, so its \
                     notice may repeat"
                );
                None
            }
        }
    }

    fn path(&self, kind: Kind) -> PathBuf {
        self.dir
            .join(format!("{MARKER_PREFIX}{}.{}", kind.label(), self.session))
    }

    /// Claim the notice of a record that the memory server did not accept. See [`Self::claim`].
    pub(super) fn claim_server(&self) -> bool {
        self.claim(Kind::Server)
    }

    /// Claim the notice of a record job that could not read its input or its config. See
    /// [`Self::claim`].
    pub(super) fn claim_state(&self) -> bool {
        self.claim(Kind::State)
    }

    /// Claim the notice of `kind`. `true` means that no marker stood, so the caller gives the
    /// notice. The create is atomic, so two jobs that fail together give one notice. A marker that
    /// cannot be written is logged, and the notice is given, because a repeated notice is better
    /// than a lost one.
    fn claim(&self, kind: Kind) -> bool {
        let path = self.path(kind);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        match options.open(&path) {
            Ok(_) => {
                prune_stale(&self.dir);
                true
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
            Err(e) => {
                tracing::error!(
                    error = %e,
                    path = %path.display(),
                    "cannot write the session log outage marker, so its notice may repeat"
                );
                true
            }
        }
    }

    /// Remove the markers of this session, after one of its records succeeded.
    pub(super) fn clear(&self) {
        for kind in [Kind::Server, Kind::State] {
            remove_marker(&self.path(kind));
        }
    }
}

/// The part of a marker name that holds the session id. Only ASCII letters, digits, `-`, and `_`
/// stay, so the id cannot name another folder.
fn file_part(session_id: &str) -> String {
    let part: String = session_id
        .chars()
        .take(MAX_SESSION_PART)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if part.is_empty() {
        "unknown".to_owned()
    } else {
        part
    }
}

/// Remove a marker. A marker that is already gone is not an error.
fn remove_marker(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != ErrorKind::NotFound
    {
        tracing::error!(
            error = %e,
            path = %path.display(),
            "cannot remove the session log outage marker, so its notice may be skipped"
        );
    }
}

/// Remove the markers in `dir` that are older than [`STALE_MARKER_AGE`]. A session that ended in an
/// outage never clears its marker, so the folder would otherwise grow.
fn prune_stale(dir: &Path) {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            tracing::error!(
                error = %e,
                path = %dir.display(),
                "cannot list the state folder to remove old session log outage markers"
            );
            return;
        }
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(MARKER_PREFIX)
        {
            continue;
        }
        let age = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok());
        if age.is_some_and(|age| age > STALE_MARKER_AGE) {
            remove_marker(&entry.path());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn outage(dir: &Path, session: &str) -> Outage {
        Outage::new(dir, session)
    }

    #[test]
    fn the_first_claim_wins_and_a_second_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let outage = outage(dir.path(), "s1");
        assert!(outage.claim(Kind::Server));
        assert!(!outage.claim(Kind::Server));
    }

    #[test]
    fn each_kind_and_each_session_has_its_own_marker() {
        let dir = tempfile::tempdir().unwrap();
        assert!(outage(dir.path(), "s1").claim(Kind::Server));
        assert!(outage(dir.path(), "s1").claim(Kind::State));
        assert!(outage(dir.path(), "s2").claim(Kind::Server));
    }

    #[test]
    fn a_cleared_session_can_claim_again() {
        let dir = tempfile::tempdir().unwrap();
        let outage = outage(dir.path(), "s1");
        assert!(outage.claim(Kind::Server));
        assert!(outage.claim(Kind::State));
        outage.clear();
        assert!(outage.claim(Kind::Server));
        assert!(outage.claim(Kind::State));
        // Clearing a session with no marker is not an error.
        let other = self::outage(dir.path(), "s9");
        other.clear();
    }

    #[test]
    fn an_old_marker_of_another_session_is_removed_by_the_next_claim() {
        let dir = tempfile::tempdir().unwrap();
        let old = outage(dir.path(), "old");
        assert!(old.claim(Kind::Server));
        let file = std::fs::File::options()
            .write(true)
            .open(old.path(Kind::Server))
            .unwrap();
        file.set_modified(SystemTime::now() - STALE_MARKER_AGE - Duration::from_secs(60))
            .unwrap();
        assert!(outage(dir.path(), "new").claim(Kind::Server));
        assert!(!old.path(Kind::Server).exists());
        assert!(outage(dir.path(), "new").path(Kind::Server).exists());
    }

    #[test]
    fn a_session_id_cannot_name_another_folder() {
        assert_eq!(file_part("../../etc/x"), "______etc_x");
        assert_eq!(file_part(""), "unknown");
        assert_eq!(file_part("ok:01M8ZT"), "ok_01M8ZT");
        assert_eq!(file_part(&"a".repeat(200)).len(), MAX_SESSION_PART);
    }
}
