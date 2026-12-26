//! The read side of a queue file: how far ICM has the events, and the next event to send.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use super::line::{Line, MAX_LINE_BYTES};
use super::{CURSOR_EXTENSION, regular_or_absent};

/// The `.pos` file of one queue file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Cursor {
    /// The queue id of the file that `position` counts in.
    pub(crate) queue: String,
    /// The byte after the last event that ICM has. 0 before the first one.
    pub(crate) position: u64,
    #[serde(default)]
    pub(crate) in_flight: Option<(u64, String)>,
    /// How many times ICM refused the record that is in flight.
    #[serde(default)]
    pub(crate) attempts: u32,
    #[serde(default)]
    pub(crate) attempted_at: Option<i64>,
}

pub(crate) fn path_of(queue: &Path) -> PathBuf {
    queue.with_extension(CURSOR_EXTENSION)
}

impl Cursor {
    /// The cursor of `queue`. A missing, damaged, or older `.pos` file gives a new cursor.
    ///
    /// # Errors
    /// The queue file cannot be read.
    pub(crate) fn load(queue: &Path) -> anyhow::Result<Self> {
        let id = queue_id(queue)?;
        let saved = llmenv_paths::read_file_bounded(&path_of(queue), 64 * 1024)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .filter(|c| c.queue == id);
        Ok(saved.unwrap_or(Self {
            queue: id,
            ..Self::default()
        }))
    }

    /// # Errors
    /// The `.pos` file cannot be written.
    pub(crate) fn save(&self, queue: &Path) -> anyhow::Result<()> {
        let path = path_of(queue);
        let body = serde_json::to_vec(self).context("cannot serialize the queue position")?;
        llmenv_paths::write_owner_only_atomic(&path, &body)
            .with_context(|| format!("cannot write {}", path.display()))
    }

    /// Move past the record that ended at `end`.
    pub(crate) fn advance(&mut self, end: u64) {
        self.position = end;
        self.in_flight = None;
        self.attempts = 0;
        self.attempted_at = None;
    }

    /// The time of each unsent event, in order. It moves the position to the end.
    ///
    /// # Errors
    /// The queue file cannot be read.
    pub(crate) fn unsent(&mut self, queue: &Path) -> anyhow::Result<Vec<String>> {
        let mut times = Vec::new();
        while let Some((line, end)) = self.next(queue)? {
            times.push(line.event.ts);
            self.advance(end);
        }
        Ok(times)
    }

    /// The first complete event after the position, and the byte after it. A damaged line and a last line with no line
    /// end are passed over. `None` when no event is left.
    ///
    /// # Errors
    /// The queue file cannot be read.
    pub(crate) fn next(&self, queue: &Path) -> anyhow::Result<Option<(Line, u64)>> {
        let mut reader = open(queue)?;
        let mut at = self.position;
        reader.seek(SeekFrom::Start(at))?;
        let mut bytes = Vec::new();
        loop {
            bytes.clear();
            let limit = MAX_LINE_BYTES as u64 + 1;
            let read = (&mut reader).take(limit).read_until(b'\n', &mut bytes)?;
            if read == 0 {
                return Ok(None);
            }
            at += u64::try_from(read).context("a queue line is too long")?;
            if !bytes.ends_with(b"\n") {
                // A longer line is damaged: pass over the rest of it.
                let rest = reader.skip_until(b'\n')?;
                if rest == 0 {
                    return Ok(None);
                }
                at += u64::try_from(rest).context("a queue line is too long")?;
                continue;
            }
            if let Ok(line) = serde_json::from_slice::<Line>(&bytes) {
                return Ok(Some((line, at)));
            }
        }
    }
}

fn open(queue: &Path) -> anyhow::Result<BufReader<File>> {
    regular_or_absent(queue)?;
    let file = File::open(queue).with_context(|| format!("cannot read {}", queue.display()))?;
    Ok(BufReader::new(file))
}

/// The random id in the first line of a queue file.
fn queue_id(queue: &Path) -> anyhow::Result<String> {
    let mut first = Vec::new();
    open(queue)?
        .take(128)
        .read_until(b'\n', &mut first)
        .with_context(|| format!("cannot read {}", queue.display()))?;
    Ok(String::from_utf8_lossy(&first).trim_end().to_string())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::session_log::transcript_queue::append::{MAX_QUEUE_BYTES, append};
    use crate::session_log::transcript_queue::folder;
    use crate::session_log::transcript_queue::line::tests::line;

    fn queue(state: &Path, events: &[&str]) -> PathBuf {
        for content in events {
            append(state, "s-k", line(content), MAX_QUEUE_BYTES).unwrap();
        }
        folder(state).join("s-k.jsonl")
    }

    fn contents(cursor: &mut Cursor, queue: &Path) -> Vec<String> {
        std::iter::from_fn(|| {
            let (line, end) = cursor.next(queue).unwrap()?;
            cursor.advance(end);
            Some(line.event.content)
        })
        .collect()
    }

    #[test]
    fn events_come_out_in_order_and_a_saved_position_is_kept() {
        let state = tempfile::tempdir().unwrap();
        let queue = queue(state.path(), &["one", "two"]);
        let mut cursor = Cursor::load(&queue).unwrap();
        let (_, end) = cursor.next(&queue).unwrap().unwrap();
        cursor.advance(end);
        cursor.save(&queue).unwrap();
        let mut again = Cursor::load(&queue).unwrap();
        assert_eq!(contents(&mut again, &queue), ["two"]);
    }

    #[test]
    fn a_cut_last_line_is_passed_over_and_a_new_event_still_comes_out() {
        let state = tempfile::tempdir().unwrap();
        let path = queue(state.path(), &["one"]);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        file.write_all(b"{\"cut").unwrap();
        let mut cursor = Cursor::load(&path).unwrap();
        assert_eq!(contents(&mut cursor, &path), ["one"]);
        queue(state.path(), &["two"]);
        assert_eq!(contents(&mut cursor, &path), ["two"]);
    }

    #[test]
    fn the_position_of_an_older_file_is_not_used() {
        let state = tempfile::tempdir().unwrap();
        let path = queue(state.path(), &["one"]);
        let old = Cursor {
            queue: "older".to_string(),
            position: 999,
            ..Cursor::default()
        };
        old.save(&path).unwrap();
        assert_eq!(contents(&mut Cursor::load(&path).unwrap(), &path), ["one"]);
    }
}
