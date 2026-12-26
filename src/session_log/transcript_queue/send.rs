//! The sender: it works through the queue files, one record at a time.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context as _;
use serde_json::json;

use super::append::lock_folder;
use super::cursor::{self, Cursor};
use super::line::Line;
use super::links::Links;
use super::{QUEUE_EXTENSION, folder};
use crate::hook_run::idempotency::request_id;
use crate::hook_run::mcp_client::{McpHttpClient, ToolError};
use crate::hook_run::recall_breaker::write::guard_server;
use crate::session_log::dispatch;

/// ICM waits up to 30 s for its database, so a shorter wait would store a record two times.
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(35);
/// An unsent event is kept this long.
pub(crate) const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// A refused record is tried again after this time, so a full disk of ICM loses little.
const ATTEMPT_SPACING_SECS: i64 = 3600;
const MAX_ATTEMPTS: u32 = 3;
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// What happens with the file after one step.
enum Step {
    /// One event left the file.
    Moved,
    /// Nothing is left to send.
    Empty,
    /// The record waits, and the server is fine.
    Wait,
}

pub(crate) struct Sender<'a> {
    pub(crate) state_dir: &'a Path,
    /// One client for each server key.
    pub(crate) servers: &'a BTreeMap<String, McpHttpClient>,
    /// The session map of an older llmenv. It is only read.
    pub(crate) old_links: PathBuf,
    pub(crate) now: i64,
    /// The pause between two records, so the sender does not fill the server.
    pub(crate) pause: Duration,
    pub(crate) budget: Duration,
}

impl Sender<'_> {
    /// Send what is ready, and return the number of records and whether a server failed. A
    /// failure of one server ends the work for that server only.
    ///
    /// # Errors
    /// The links cannot be read, or the queue folder cannot be listed.
    pub(crate) async fn run(&self) -> anyhow::Result<(usize, bool)> {
        let started = Instant::now();
        let mut links = Links::load(self.state_dir)?;
        let mut dead = HashSet::new();
        let mut sent = 0;
        for queue in self.queues()? {
            let key = server_key_of(&queue);
            let Some(client) = self.servers.get(key).filter(|_| !dead.contains(key)) else {
                continue;
            };
            while started.elapsed() < self.budget {
                match self.step(&queue, key, client, &mut links).await {
                    Ok(Step::Moved) => {
                        sent += 1;
                        tokio::time::sleep(self.pause).await;
                    }
                    Ok(Step::Empty) => {
                        self.delete_finished(&queue)?;
                        break;
                    }
                    Ok(Step::Wait) => break,
                    Err(e) => {
                        tracing::error!("transcript records of one server wait on disk: {e:#}");
                        dead.insert(key.to_string());
                        break;
                    }
                }
            }
        }
        Ok((sent, !dead.is_empty()))
    }

    /// The queue files, the one with the oldest write first. An old file is deleted.
    fn queues(&self) -> anyhow::Result<Vec<PathBuf>> {
        let dir = folder(self.state_dir);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).context(format!("cannot list {}", dir.display())),
        };
        let mut queues = Vec::new();
        for path in entries.flatten().map(|e| e.path()) {
            if path.extension().is_none_or(|x| x != QUEUE_EXTENSION) {
                continue;
            }
            let Ok(written) = path.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            let age = SystemTime::now()
                .duration_since(written)
                .unwrap_or_default();
            if age > KEEP {
                let _lock = lock_folder(self.state_dir, LOCK_WAIT)?;
                remove(&path);
                continue;
            }
            queues.push((written, path));
        }
        queues.sort();
        Ok(queues.into_iter().map(|(_, path)| path).collect())
    }

    /// Send or drop the next event of `queue`.
    async fn step(
        &self,
        queue: &Path,
        key: &str,
        client: &McpHttpClient,
        links: &mut Links,
    ) -> anyhow::Result<Step> {
        let mut cursor = Cursor::load(queue)?;
        let Some((line, end)) = cursor.next(queue)? else {
            return Ok(Step::Empty);
        };
        if self.expired(&line.event.ts) {
            cursor.advance(end);
            cursor.save(queue)?;
            return Ok(Step::Moved);
        }
        // The id is saved before the send, so a run after a crash sends the same one.
        if cursor.in_flight.is_none() {
            let at = cursor.position.to_string();
            let id = request_id(&["transcript-queue", &cursor.queue, &at]);
            cursor.in_flight = Some((end, id));
            cursor.save(queue)?;
        }
        let id = cursor
            .in_flight
            .clone()
            .map(|(_, id)| id)
            .unwrap_or_default();
        match self.deliver(queue, key, client, links, line, &id).await {
            Ok(()) => {
                cursor.advance(end);
                cursor.save(queue)?;
                Ok(Step::Moved)
            }
            Err(e) if e.is::<ToolError>() => self.refused(queue, cursor, end, &e),
            Err(e) => Err(e),
        }
    }

    /// Record `line` in the transcript of its queue, and start one when there is none. A
    /// transcript that ICM lost is replaced one time.
    async fn deliver(
        &self,
        queue: &Path,
        key: &str,
        client: &McpHttpClient,
        links: &mut Links,
        line: Line,
        request: &str,
    ) -> anyhow::Result<()> {
        let stem = queue
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let mut event = line.event;
        if !event.fields.is_object() {
            event.fields = json!({});
        }
        event.fields["request_id"] = json!(request);
        event.fields["event_time"] = json!(event.ts);
        let mut replaced = false;
        loop {
            let id = match links.get(stem, &line.session, &self.old_links) {
                Some(id) => id,
                None => {
                    let project = line.project.as_deref();
                    let start =
                        dispatch::start_session(client, &line.adapter, project, &line.start);
                    let id = guard_server(self.state_dir, key, start).await?;
                    links.set(stem, &id)?;
                    id
                }
            };
            let record = dispatch::record(client, &id, &event);
            match guard_server(self.state_dir, key, record).await {
                Err(e) if !replaced && gone(&e, &id) => {
                    links.forget(stem)?;
                    replaced = true;
                }
                result => return result,
            }
        }
    }

    /// ICM refused the record. After [`MAX_ATTEMPTS`], the record is skipped.
    fn refused(
        &self,
        queue: &Path,
        mut cursor: Cursor,
        end: u64,
        error: &anyhow::Error,
    ) -> anyhow::Result<Step> {
        let recent = cursor
            .attempted_at
            .is_some_and(|at| self.now.saturating_sub(at) < ATTEMPT_SPACING_SECS);
        if recent {
            return Ok(Step::Wait);
        }
        cursor.attempts += 1;
        cursor.attempted_at = Some(self.now);
        if cursor.attempts < MAX_ATTEMPTS {
            tracing::error!("ICM refused a transcript record: {error:#}");
            cursor.save(queue)?;
            return Ok(Step::Wait);
        }
        tracing::error!("a transcript record is skipped after {MAX_ATTEMPTS} tries: {error:#}");
        crate::agent_notice::record_logged(
            "llmenv: the memory server refused a transcript record 3 times, so llmenv skipped \
             it. Fix: run `llmenv doctor` to check the memory server. The cause is in the llmenv \
             log."
                .to_string(),
        );
        cursor.advance(end);
        cursor.save(queue)?;
        Ok(Step::Moved)
    }

    fn expired(&self, ts: &str) -> bool {
        let Ok(at) = ts.parse::<jiff::Timestamp>() else {
            return false;
        };
        let age = self.now.saturating_sub(at.as_second());
        u64::try_from(age).is_ok_and(|age| age > KEEP.as_secs())
    }

    /// Delete a queue file whose events ICM has. The check runs under the lock, so an event
    /// that a hook appends now is not lost.
    fn delete_finished(&self, queue: &Path) -> anyhow::Result<()> {
        let _lock = lock_folder(self.state_dir, LOCK_WAIT)?;
        if Cursor::load(queue)?.next(queue)?.is_none() {
            remove(queue);
        }
        Ok(())
    }
}

/// The queue file first, then its position: a position with no file is ignored.
fn remove(queue: &Path) {
    for path in [queue.to_path_buf(), cursor::path_of(queue)] {
        if let Err(e) = std::fs::remove_file(&path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::error!("cannot delete {}: {e}", path.display());
        }
    }
}

/// The server key is the last part of the file name.
fn server_key_of(queue: &Path) -> &str {
    let stem = queue
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    stem.rsplit_once('-').map_or("", |(_, key)| key)
}

fn gone(error: &anyhow::Error, id: &str) -> bool {
    error
        .downcast_ref::<ToolError>()
        .is_some_and(|e| e.text.contains(&dispatch::record_gone_text(id)))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
