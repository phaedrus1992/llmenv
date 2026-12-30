//! Request ids and the seen-set that keep a detached recorder from storing the same thing twice
//! (#2397). Design: docs/design/issue-2397-detached-idempotency.md
//!
//! The parent derives the id from the event, so a re-spawn or a resumed checkpoint (#2396) sends
//! the same id. The child checks the seen-set before its ICM call and records the id after the
//! call succeeds, so a failed call can be retried. ICM accepts no request id yet, so a duplicate
//! from a lost response stays possible until it does.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::session_ledger::hash_prefix;
use super::session_state::{prune_orphan_locks, prune_stale_json_files, try_lock_state_file};

/// Ids kept per key. The oldest id goes first.
const MAX_IDS: usize = 1000;
const STALE_DAYS: u64 = 7;
const LABEL: &str = "idempotency seen-set";
/// A hook must not stall the agent on a busy set, so the wait ends after about 200 ms.
const LOCK_WAIT: Duration = Duration::from_millis(200);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// A stable id for one event: the first 16 hex characters of the SHA-256 over `parts`. Each part
/// is length-prefixed, so `["ab", "c"]` and `["a", "bc"]` differ.
#[must_use]
pub(crate) fn request_id(parts: &[&str]) -> String {
    let mut bytes = Vec::new();
    for part in parts {
        bytes.extend_from_slice(&(part.len() as u64).to_le_bytes());
        bytes.extend_from_slice(part.as_bytes());
    }
    hash_prefix(&bytes)
}

/// The seen-set files under `state_dir/idempotency/<key>.json`.
#[derive(Debug, Clone)]
pub(crate) struct SeenStore {
    dir: PathBuf,
}

impl SeenStore {
    fn new(state_dir: &Path) -> Self {
        Self {
            dir: state_dir.join("idempotency"),
        }
    }

    /// The lock of the set of `key`. `None` when it cannot be taken. A busy lock goes to the log
    /// only: tools that run at once share the set, the fallback is safe, and the agent has nothing
    /// to do (#4649).
    fn lock(&self, key: &str) -> Option<std::fs::File> {
        let start = Instant::now();
        loop {
            match try_lock_state_file(&self.dir, key, LABEL) {
                Ok(Some(file)) => return Some(file),
                Ok(None) if start.elapsed() < LOCK_WAIT => std::thread::sleep(LOCK_POLL),
                Ok(None) => {
                    tracing::warn!("the {LABEL} of {key} stays locked, so this hook skips it");
                    return None;
                }
                Err(why) => {
                    crate::agent_notice::record_logged(why);
                    return None;
                }
            }
        }
    }

    /// Whether `id` was recorded under `key`. A busy lock, an unsafe `key`, or an unreadable
    /// file reads as "not seen": the call then runs, which is the safe side for a lost record.
    fn contains(&self, key: &str, id: &str) -> bool {
        let Some(_lock) = self.lock(key) else {
            return false;
        };
        self.read(key)
            .is_some_and(|ids| ids.iter().any(|i| i == id))
    }

    /// Record `id` under `key`, dropping the oldest id past [`MAX_IDS`]. Fail-soft: the call that
    /// the id guards has already succeeded, so a failed write is logged and dropped.
    fn record(&self, key: &str, id: &str) {
        let Some(_lock) = self.lock(key) else {
            return;
        };
        // A corrupt file starts a fresh set; an unreadable one is left alone.
        let Some(mut ids) = self.read(key) else {
            return;
        };
        if ids.iter().any(|i| i == id) {
            return;
        }
        ids.push_back(id.to_string());
        let excess = ids.len().saturating_sub(MAX_IDS);
        ids.drain(..excess);
        prune_stale_json_files(&self.dir, STALE_DAYS);
        prune_orphan_locks(&self.dir, STALE_DAYS);
        let path = self.path(key);
        let result = serde_json::to_vec(&ids)
            .map_err(std::io::Error::other)
            .and_then(|bytes| crate::paths::write_owner_only_atomic(&path, &bytes));
        if let Err(e) = result {
            crate::agent_notice::record_logged(format!(
                "llmenv: cannot save the {LABEL} {}, so a repeated event can run again: {e}. \
                 Fix: check that the state folder is writable.",
                path.display()
            ));
        }
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// The stored ids: empty for a missing or corrupt file, `None` for a file that exists but
    /// cannot be read.
    fn read(&self, key: &str) -> Option<VecDeque<String>> {
        let path = self.path(key);
        // Bytes, not text: a write cut inside a UTF-8 character is corrupt, not unreadable (#3445).
        match crate::paths::bounded::state_bytes_io(&path) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                crate::agent_notice::record_logged(format!(
                    "llmenv: the {LABEL} {} is corrupt, so it started empty and an event that \
                     already ran can run again: {e}. Fix: remove the file if this repeats.",
                    path.display()
                ));
                VecDeque::new()
            })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(VecDeque::new()),
            Err(e) => {
                crate::agent_notice::record_logged(format!(
                    "llmenv: cannot read the {LABEL} {}, so the event id is not recorded and the event \
                     can run again: {e}. Fix: fix its permissions, or remove the file.",
                    path.display()
                ));
                None
            }
        }
    }
}

/// A key that is always safe as a file name: `raw` itself when it is a valid short name, else a
/// hash of it. A transcript id from ICM has no promised character set.
#[must_use]
fn state_key(raw: &str) -> String {
    if crate::paths::is_valid_short_name(raw) {
        raw.to_string()
    } else {
        hash_prefix(raw.as_bytes())
    }
}

/// The idempotency check for one detached call: skip the call when its id is already recorded,
/// and record the id once the call has succeeded.
#[derive(Debug)]
pub(crate) struct Guard {
    store: SeenStore,
    key: String,
    id: String,
}

impl Guard {
    /// `None` when there is nothing to guard with: no state dir, or an empty id (a payload from
    /// an older llmenv). The call then runs unguarded.
    #[must_use]
    pub(crate) fn new(state_dir: Option<&Path>, key: &str, id: &str) -> Option<Self> {
        if id.is_empty() {
            return None;
        }
        Some(Self {
            store: SeenStore::new(state_dir?),
            key: state_key(key),
            id: id.to_string(),
        })
    }

    /// Whether the call already succeeded for this id.
    pub(crate) fn already_done(&self) -> bool {
        let done = self.store.contains(&self.key, &self.id);
        if done {
            tracing::debug!("request {} already recorded, skipped", self.id);
        }
        done
    }

    /// Mark the call as done. Call only after it succeeded.
    pub(crate) fn done(&self) {
        self.store.record(&self.key, &self.id);
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
