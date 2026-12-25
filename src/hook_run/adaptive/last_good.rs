//! The last good session start, served when the memory server gives no answer (#4593).
//! Design: `docs/superpowers/specs/2026-12-22-recall-speed-design.md`, part 3.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::agent_notice;
use crate::config::RECALL_CACHE_MAX_AGE_HOURS_RANGE;
use crate::hook_run::action::Recalled;
use crate::hook_run::recall::RecallBudget;
use crate::hook_run::recall_deadline::Cut;
use crate::hook_run::record_hash::hash_prefix;

use super::CUT_MARKER;
use super::scope::ScopeAnswers;

const VERSION: u32 = 1;
/// A wake-up pack and a scope set are a few KB each, so a larger file is not one that llmenv wrote.
const MAX_FILE_BYTES: u64 = 256 * 1024;
const PREFIX: &str = "recall-last-good-";
const DEFAULT_MAX_AGE_HOURS: u32 = 24;
const HOUR_SECS: u64 = 3600;

/// Text of one answer, with its save time in Unix seconds.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Text {
    at: i64,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    id: String,
    topic: String,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Records {
    at: i64,
    records: Vec<Record>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    wake: Option<Text>,
    project: Option<Text>,
    scope: BTreeMap<String, Records>,
}

/// The saved copy of one server, project, and scope set.
#[derive(Debug)]
pub(super) struct LastGood {
    path: PathBuf,
    max_age_secs: u64,
    now: i64,
    file: File,
    /// Whether an answer of this start replaced a part.
    changed: bool,
    /// The save time of the oldest part that was served.
    oldest_served: Option<i64>,
}

impl LastGood {
    /// Read the saved copy. `None` when `max_age_hours` is 0, which turns the file off.
    pub(super) fn open(
        state_dir: &Path,
        url: &str,
        project: Option<&str>,
        queries: &[String],
        max_age_hours: Option<u32>,
        now: i64,
    ) -> Option<Self> {
        let queries = queries.join("\n");
        let key = format!("{url}\n{}\n{queries}", project.unwrap_or_default());
        let path = state_dir.join(format!("{PREFIX}{}.json", hash_prefix(key.as_bytes())));
        let hours = max_age_hours.unwrap_or(DEFAULT_MAX_AGE_HOURS);
        if hours == 0 {
            // A user who turns the copy off wants its memory text gone. The copy of another
            // project stays, because its own entry can have the file on.
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("cannot delete {}: {e}", path.display());
            }
            return None;
        }
        Some(Self {
            file: read(&path),
            path,
            max_age_secs: u64::from(hours) * HOUR_SECS,
            now,
            changed: false,
            oldest_served: None,
        })
    }

    pub(super) fn save_wake(&mut self, text: &str) {
        self.file.wake = Some(self.stamp(text));
        self.changed = true;
    }

    pub(super) fn save_project(&mut self, text: &str) {
        self.file.project = Some(self.stamp(text));
        self.changed = true;
    }

    /// Replace the records of one scope query. A record that ICM cut short is never saved.
    pub(super) fn save_scope(&mut self, query: &str, records: &[Recalled]) {
        let records = records
            .iter()
            .filter(|r| !r.text.trim_end().ends_with(CUT_MARKER))
            .map(|r| Record {
                id: r.id.clone(),
                topic: r.topic.clone(),
                text: r.text.clone(),
            })
            .collect();
        let at = self.now;
        self.file
            .scope
            .insert(query.to_string(), Records { at, records });
        self.changed = true;
    }

    /// Save a wake-up answer. A failed call gets the saved text instead, when there is one.
    pub(super) fn wake_or_saved(
        &mut self,
        answer: anyhow::Result<String>,
    ) -> anyhow::Result<String> {
        match answer {
            Ok(text) => {
                self.save_wake(&text);
                Ok(text)
            }
            Err(e) => {
                let saved = self
                    .file
                    .wake
                    .clone()
                    .and_then(|part| self.served_text(part));
                match saved {
                    Some(text) => {
                        tracing::warn!("icm_wake_up failed, the saved copy goes out: {e:#}");
                        // The saved-copy notice does not name the budget, so this one does.
                        if let Some(cut) = e.downcast_ref::<Cut>() {
                            agent_notice::record(cut.notice());
                        }
                        Ok(text)
                    }
                    None => Err(e),
                }
            }
        }
    }

    /// Save the project memories of a call that answered, else return the saved ones.
    pub(super) fn project_or_saved(&mut self, own: String, answered: Option<bool>) -> String {
        if answered == Some(true) {
            self.save_project(&own);
            return own;
        }
        let saved = self
            .file
            .project
            .clone()
            .and_then(|part| self.served_text(part));
        saved.unwrap_or(own)
    }

    /// Save each scope query that answered. Then fill the room that is left with the saved
    /// records of each query that gave no answer.
    pub(super) fn scope(&mut self, answers: ScopeAnswers, budget: &mut RecallBudget) {
        for (query, records) in answers.answered {
            self.save_scope(&query, &records);
        }
        for query in answers.missed {
            let Some(part) = self.file.scope.get(&query) else {
                continue;
            };
            let at = part.at;
            if !self.young(at) {
                continue;
            }
            let records = part.records.iter().map(Record::recalled).collect();
            let before = budget.kept_keys().len();
            budget.add_records(records);
            if budget.kept_keys().len() > before {
                self.note_served(at);
            }
        }
    }

    /// Write the file if an answer changed it, and report the served copy to the agent.
    /// A failed write never fails the hook.
    pub(super) fn finish(self) {
        if let Some(at) = self.oldest_served {
            agent_notice::record(notice(self.now.saturating_sub(at).unsigned_abs()));
        }
        if !self.changed {
            return;
        }
        let file = File {
            version: VERSION,
            ..self.file
        };
        if let Err(e) = write(&self.path, &file) {
            tracing::warn!("cannot save {}: {e}", self.path.display());
        } else if let Some(dir) = self.path.parent() {
            // The longest limit that a key can have, so a short limit here does not delete
            // the copy of an entry with a long one.
            let longest = u64::from(*RECALL_CACHE_MAX_AGE_HOURS_RANGE.end());
            remove_older(dir, Duration::from_secs(longest * HOUR_SECS));
        }
    }

    fn stamp(&self, text: &str) -> Text {
        Text {
            at: self.now,
            text: text.to_string(),
        }
    }

    fn served_text(&mut self, part: Text) -> Option<String> {
        let usable = !part.text.is_empty() && self.young(part.at);
        if usable {
            self.note_served(part.at);
        }
        usable.then_some(part.text)
    }

    /// Whether a part saved at `at` may be served. A save time in the future gives a negative
    /// age, which the conversion refuses.
    fn young(&self, at: i64) -> bool {
        u64::try_from(self.now.saturating_sub(at)).is_ok_and(|age| age <= self.max_age_secs)
    }

    fn note_served(&mut self, at: i64) {
        self.oldest_served = Some(self.oldest_served.map_or(at, |old| old.min(at)));
    }
}

impl Record {
    fn recalled(&self) -> Recalled {
        Recalled {
            id: self.id.clone(),
            topic: self.topic.clone(),
            text: self.text.clone(),
        }
    }
}

/// The saved file, or an empty one when there is no usable file.
fn read(path: &Path) -> File {
    let bytes = match llmenv_paths::read_file_bounded(path, MAX_FILE_BYTES) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return File::default(),
        Err(e) => {
            tracing::warn!("ignoring the saved recall copy {}: {e}", path.display());
            return File::default();
        }
    };
    match serde_json::from_slice::<File>(&bytes) {
        Ok(file) if file.version == VERSION => file,
        Ok(file) => {
            tracing::warn!(
                "ignoring {}: version {} is not {VERSION}",
                path.display(),
                file.version
            );
            File::default()
        }
        Err(e) => {
            tracing::warn!("ignoring the corrupt file {}: {e}", path.display());
            File::default()
        }
    }
}

/// Write the file, unless it is too large to be read again. The older copy stays then.
fn write(path: &Path, file: &File) -> std::io::Result<()> {
    let body = serde_json::to_vec(file).map_err(std::io::Error::other)?;
    if u64::try_from(body.len()).is_ok_and(|len| len > MAX_FILE_BYTES) {
        return Err(std::io::Error::other(format!(
            "{} bytes is over the limit of {MAX_FILE_BYTES}",
            body.len()
        )));
    }
    llmenv_paths::write_owner_only_atomic(path, &body)
}

/// Delete each saved copy, and each temp file of one, that is older than `limit`. A link is
/// not followed.
fn remove_older(state_dir: &Path, limit: Duration) {
    let Ok(entries) = std::fs::read_dir(state_dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let ours = name.ends_with(".json") || name.ends_with(".tmp");
        if !name.starts_with(PREFIX) || !ours {
            continue;
        }
        // `DirEntry::metadata` does not follow a link.
        let old = entry.metadata().ok().filter(std::fs::Metadata::is_file);
        let age = old.and_then(|m| now.duration_since(m.modified().ok()?).ok());
        if age.is_some_and(|age| age > limit)
            && let Err(e) = std::fs::remove_file(entry.path())
        {
            tracing::warn!("cannot delete {}: {e}", entry.path().display());
        }
    }
}

fn notice(age_secs: u64) -> String {
    let (count, unit) = if age_secs < 2 * HOUR_SECS {
        (age_secs / 60, "minute")
    } else {
        (age_secs / HOUR_SECS, "hour")
    };
    let s = if count == 1 { "" } else { "s" };
    format!(
        "llmenv: a memory recall at session start failed, so llmenv used a saved copy of the \
         session-start memories that is {count} {unit}{s} old. A newer memory can be missing. \
         Fix: run `llmenv doctor` to check the memory server."
    )
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
