//! What waits in the queue, for the outage notice and for `llmenv doctor`.

use std::collections::BTreeMap;
use std::path::Path;

use super::cursor::Cursor;
use super::{QUEUE_EXTENSION, folder};

/// The unsent events of the queue folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Backlog {
    /// For each server key, the unsent events and the Unix second of the oldest one.
    pub(crate) events: BTreeMap<String, (usize, Option<i64>)>,
}

impl Backlog {
    /// Read the queue folder. A file that cannot be read counts nothing.
    pub(crate) fn read(state_dir: &Path) -> Self {
        let mut backlog = Self::default();
        let Ok(entries) = std::fs::read_dir(folder(state_dir)) else {
            return backlog;
        };
        for queue in entries.flatten().map(|e| e.path()) {
            if queue.extension().is_some_and(|x| x == QUEUE_EXTENSION) {
                backlog.add(&queue);
            }
        }
        backlog
    }

    pub(crate) fn total(&self) -> usize {
        self.events.values().map(|(count, _)| count).sum()
    }

    pub(crate) fn oldest(&self) -> Option<i64> {
        self.events.values().filter_map(|(_, oldest)| *oldest).min()
    }

    fn add(&mut self, queue: &Path) {
        let stem = queue
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let key = stem.rsplit_once('-').map_or("", |(_, key)| key);
        let Ok(mut cursor) = Cursor::load(queue) else {
            return;
        };
        let Ok(events) = cursor.unsent(queue) else {
            return;
        };
        if events.is_empty() {
            return;
        }
        let first = events
            .first()
            .and_then(|ts| ts.parse::<jiff::Timestamp>().ok())
            .map(|ts| ts.as_second());
        let server = self.events.entry(key.to_string()).or_default();
        server.0 += events.len();
        server.1 = [server.1, first].into_iter().flatten().min();
    }
}
