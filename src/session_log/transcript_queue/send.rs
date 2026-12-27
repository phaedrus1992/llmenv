//! The sender: it works through the queue files, one record at a time.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde_json::json;

use super::append::lock_folder;
use super::cursor::Cursor;
use super::group::Group;
use super::line::Line;
use super::links::Links;
use super::prune::{KEEP, remove};
use super::{QUEUE_EXTENSION, folder};
use crate::hook_run::idempotency::request_id;
use crate::hook_run::mcp_client::{McpHttpClient, ToolError};
use crate::hook_run::recall_breaker::write::guard_server;
use crate::session_log::dispatch;

/// ICM waits up to 30 s for its database, so a shorter wait would store a record two times.
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(35);
/// A refused record is tried again after this time, so a full disk of ICM loses little.
const ATTEMPT_SPACING_SECS: i64 = 3600;
const MAX_ATTEMPTS: u32 = 3;
const LOCK_WAIT: Duration = Duration::from_secs(5);
const LOCAL_NOTICE: &str = "llmenv: the transcript queue on disk cannot be read or updated, so \
     some transcript records wait. Fix: run `llmenv doctor` to check the state folder. The cause \
     is in the llmenv log.";

/// What happens with a file after one step.
enum Step {
    /// ICM took one record.
    Moved,
    /// Events left the file with no send: one was too old, or ICM refused their record too often.
    Dropped,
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
    /// How old the oldest event of a group of tool events is when the group goes out.
    pub(crate) group_age: Duration,
}

impl Sender<'_> {
    /// Send what is ready, and return the number of records and whether a server failed. A
    /// failure of one server ends the work for that server only, and a file that cannot be
    /// read or updated ends the work for that file only. The run lists the folder again until
    /// a pass moves nothing, so an event that arrives during the run goes out too.
    ///
    /// # Errors
    /// The links cannot be read, or the queue folder cannot be listed.
    pub(crate) async fn run(&self) -> anyhow::Result<(usize, bool)> {
        let started = Instant::now();
        let mut links = Links::load(self.state_dir)?;
        let mut dead = HashSet::new();
        let mut broken = HashSet::new();
        let mut refused_start = false;
        let mut sent = 0;
        loop {
            let mut moved = false;
            for queue in self.queues()? {
                let key = server_key_of(&queue).to_string();
                while started.elapsed() < self.budget && !broken.contains(&queue) {
                    let client = self.servers.get(&key).filter(|_| !dead.contains(&key));
                    match self.step(&queue, &key, client, &mut links).await {
                        Ok(Step::Moved) => {
                            sent += 1;
                            moved = true;
                            tokio::time::sleep(self.pause).await;
                        }
                        Ok(Step::Dropped) => moved = true,
                        Ok(Step::Empty) => match self.delete_finished(&queue) {
                            Ok(true) => break,
                            Ok(false) => {}
                            Err(e) => {
                                tracing::error!("{} stays: {e:#}", queue.display());
                                break;
                            }
                        },
                        Ok(Step::Wait) => break,
                        Err(e) if e.is::<Local>() => {
                            tracing::error!("{} is skipped: {e:#}", queue.display());
                            crate::agent_notice::record_logged(LOCAL_NOTICE.to_string());
                            broken.insert(queue.clone());
                        }
                        // ICM answers, so the other sessions of this server go on.
                        Err(e) if e.is::<StartRefused>() => {
                            tracing::error!("{} waits: {e:#}", queue.display());
                            refused_start = true;
                            break;
                        }
                        Err(e) => {
                            tracing::error!("transcript records of one server wait: {e:#}");
                            dead.insert(key.clone());
                            break;
                        }
                    }
                }
            }
            if !moved || started.elapsed() >= self.budget {
                return Ok((sent, refused_start || !dead.is_empty()));
            }
        }
    }

    /// The queue files, the one with the oldest unsent event first.
    fn queues(&self) -> anyhow::Result<Vec<PathBuf>> {
        let dir = folder(self.state_dir);
        let entries = match std::fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).context(format!("cannot list {}", dir.display())),
        };
        let mut queues: Vec<(String, PathBuf)> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|path| path.extension().is_some_and(|x| x == QUEUE_EXTENSION))
            .map(|path| {
                let first = Cursor::load(&path).and_then(|c| c.next(&path));
                let time = first.ok().flatten().map(|(line, _)| line.event.ts);
                (time.unwrap_or_default(), path)
            })
            .collect();
        queues.sort();
        Ok(queues.into_iter().map(|(_, path)| path).collect())
    }

    /// Send or drop the next event of `queue`. With no `client`, only an event that is too old
    /// leaves the file.
    async fn step(
        &self,
        queue: &Path,
        key: &str,
        client: Option<&McpHttpClient>,
        links: &mut Links,
    ) -> anyhow::Result<Step> {
        let mut cursor = Cursor::load(queue).context(Local)?;
        let Some((line, end)) = cursor.next(queue).context(Local)? else {
            return Ok(Step::Empty);
        };
        if self.expired(&line.event.ts) {
            cursor.advance(end);
            cursor.save(queue).context(Local)?;
            return Ok(Step::Dropped);
        }
        let recent = cursor
            .attempted_at
            .is_some_and(|at| self.now.saturating_sub(at) < ATTEMPT_SPACING_SECS);
        let Some(client) = client.filter(|_| !recent) else {
            return Ok(Step::Wait);
        };
        let until = cursor.in_flight.as_ref().map(|(end, _)| *end);
        let age = i64::try_from(self.group_age.as_secs()).unwrap_or(i64::MAX);
        let group = Group::collect(&cursor, queue, (line, end), until, self.now, age);
        let Group::Ready(line, end) = group.context(Local)? else {
            return Ok(Step::Wait);
        };
        // The range and the id are saved before the send, so a run after a crash sends the
        // same record with the same id.
        if cursor.in_flight.is_none() {
            let at = cursor.position.to_string();
            let id = request_id(&["transcript-queue", &cursor.queue, &at]);
            cursor.in_flight = Some((end, id));
            cursor.save(queue).context(Local)?;
        }
        let id = cursor
            .in_flight
            .clone()
            .map(|(_, id)| id)
            .unwrap_or_default();
        match self.deliver(queue, key, client, links, *line, &id).await {
            Ok(()) => {
                cursor.advance(end);
                cursor.save(queue).context(Local)?;
                Ok(Step::Moved)
            }
            Err(e) if e.is::<ToolError>() => self.refused(queue, cursor, end, &e),
            Err(e) if e.is::<StartRefused>() => {
                // The same spacing as a refused record, with no try counted: no event is lost.
                cursor.attempted_at = Some(self.now);
                cursor.save(queue).context(Local)?;
                Err(e)
            }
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
                    // A transcript that cannot be linked would be empty, so the write comes first.
                    links.save().context(Local)?;
                    let project = line.project.as_deref();
                    let start =
                        dispatch::start_session(client, &line.adapter, project, &line.start);
                    // A failed start is never a refused record, so it loses no event.
                    let id = guard_server(self.state_dir, key, start)
                        .await
                        .map_err(|e| {
                            if e.is::<ToolError>() {
                                anyhow::Error::new(StartRefused(format!("{e:#}")))
                            } else {
                                e.context("cannot start a transcript")
                            }
                        })?;
                    links.set(stem, &id, self.now).context(Local)?;
                    id
                }
            };
            let record = dispatch::record(client, &id, &event);
            match guard_server(self.state_dir, key, record).await {
                Err(e) if !replaced && gone(&e, &id) => {
                    links.forget(stem, self.now).context(Local)?;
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
        cursor.attempts += 1;
        cursor.attempted_at = Some(self.now);
        if cursor.attempts < MAX_ATTEMPTS {
            tracing::error!("ICM refused a transcript record: {error:#}");
            cursor.save(queue).context(Local)?;
            return Ok(Step::Wait);
        }
        tracing::error!("a transcript record is skipped after {MAX_ATTEMPTS} tries: {error:#}");
        crate::agent_notice::record_logged(
            "llmenv: the memory server refused a transcript record 3 times, so llmenv skipped \
             it, with each event that it held. Fix: run `llmenv doctor` to check the memory server. The cause is in the llmenv \
             log."
                .to_string(),
        );
        cursor.advance(end);
        cursor.save(queue).context(Local)?;
        Ok(Step::Dropped)
    }

    fn expired(&self, ts: &str) -> bool {
        let Ok(at) = ts.parse::<jiff::Timestamp>() else {
            return false;
        };
        let age = self.now.saturating_sub(at.as_second());
        u64::try_from(age).is_ok_and(|age| age > KEEP.as_secs())
    }

    /// Delete a queue file whose events ICM has. The check runs under the lock, so an event
    /// that a hook appends now is not lost. `false` means that such an event arrived.
    fn delete_finished(&self, queue: &Path) -> anyhow::Result<bool> {
        let _lock = lock_folder(self.state_dir, LOCK_WAIT)?;
        let left = Cursor::load(queue).and_then(|c| c.next(queue));
        // A file that cannot be read can hold an unsent event, so it stays.
        if left.context(Local)?.is_some() {
            return Ok(false);
        }
        remove(queue);
        Ok(true)
    }
}

/// The context of an error of the state folder, which says nothing about the memory server.
#[derive(Debug, thiserror::Error)]
#[error("the transcript queue cannot be read or updated")]
struct Local;

/// ICM refused to start a transcript. The events of that session wait.
#[derive(Debug, thiserror::Error)]
#[error("cannot start a transcript: {0}")]
struct StartRefused(String);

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
