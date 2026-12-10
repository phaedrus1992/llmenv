//! Shared helper for the per-session state files `read_once` and
//! `repeat_detect` each keep under `state_dir/<feature>/{session_id}.json`.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::materialize::cache::{AgeSource, file_stamp_trusted};
use llmenv_util::bounded_lock::{LockWaitError, lock_exclusive_within};

/// A hook must not stall the agent on a busy state file, so a lock gives up after about 200 ms.
const LOCK_POLL: Duration = Duration::from_millis(10);
const LOCK_WAIT: Duration = Duration::from_millis(200);

/// Lock `dir/<key>.lock`, creating the owner-only directory and the file. `label` names the
/// state in log lines. `None` for an unsafe `key`, an I/O error, or a lock that stays busy.
pub(crate) fn lock_state_file(dir: &Path, key: &str, label: &str) -> Option<File> {
    lock_state_file_why(dir, key, label).ok()
}

/// Record a lock that is not taken, and return it. Each caller falls back on a missing lock.
/// A log line alone is dropped by the engine, so the agent hears the cause through a notice (#3312).
fn not_taken(why: String, timing: LockTiming) -> (Result<File, String>, LockTiming) {
    crate::agent_notice::record_logged(why.clone());
    (Err(why), timing)
}

/// [`lock_state_file`] with the reason for a lock that is not taken, for a caller that must name
/// the cause, such as a deny text.
///
/// # Errors
/// The `key` is not a plain name, the folder or the lock file cannot be made, or the lock stays
/// busy past about 200 ms.
pub(crate) fn lock_state_file_why(dir: &Path, key: &str, label: &str) -> Result<File, String> {
    lock_state_file_timed(dir, key, label).0
}

/// How long taking a state lock took (#3012).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LockTiming {
    /// Polls of the lock, so `1` means no contention. Zero when the lock file was never reached.
    pub attempts: u32,
    /// Time spent polling, in microseconds.
    pub wait_us: u64,
}

/// Open `dir/<key>.lock` for locking, and create the owner-only folder and the file. `label` names
/// the state in the error text.
fn open_lock_file(dir: &Path, key: &str, label: &str) -> Result<(File, PathBuf), String> {
    // The key can come from hook stdin; an unsafe value must never reach a path join.
    if !crate::paths::is_valid_short_name(key) {
        return Err(format!("the key for {label} is not a plain name"));
    }
    if let Err(e) = crate::paths::create_dir_owner_only(dir) {
        return Err(format!("cannot create {}: {e}", dir.display()));
    }
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(false).write(true).mode(0o600);
    let path = dir.join(format!("{key}.lock"));
    let file = crate::paths::refuse_symlink(&mut opts)
        .open(&path)
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    Ok((file, path))
}

/// [`lock_state_file_why`] with the poll count and wait time, whether or not the lock was taken.
///
/// # Errors
/// As [`lock_state_file_why`].
pub(crate) fn lock_state_file_timed(
    dir: &Path,
    key: &str,
    label: &str,
) -> (Result<File, String>, LockTiming) {
    let mut timing = LockTiming::default();
    let (file, path) = match open_lock_file(dir, key, label) {
        Ok(opened) => opened,
        Err(why) => return not_taken(why, timing),
    };
    let start = std::time::Instant::now();
    let (polls, outcome) = lock_exclusive_within(&file, LOCK_WAIT, LOCK_POLL);
    timing.attempts = polls;
    timing.wait_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
    match outcome {
        Ok(()) => {
            // Without a fresh age, the orphan prune can remove this live lock.
            if let Err(why) = refresh_lock_age(&file, &path) {
                return not_taken(why, timing);
            }
            (Ok(file), timing)
        }
        Err(LockWaitError::Io(e)) => {
            let why = format!(
                "cannot lock {}: {e}. Fix: check the permissions of that file and its folder.",
                path.display()
            );
            not_taken(why, timing)
        }
        Err(LockWaitError::StillHeld) => {
            let why = format!(
                "llmenv: the {label} lock {} stays held by another hook of this session, so this \
                 hook used its fallback. Fix: wait for that hook to finish, or end the session \
                 that holds it.",
                path.display()
            );
            not_taken(why, timing)
        }
    }
}

/// Lock `dir/<key>.lock` only when it is free, without polling: a caller that starts one
/// background job wants a quick answer, not a queued lock. `label` names the state in the error
/// text. `Ok(None)` means another process holds it.
///
/// # Errors
/// The `key` is not a plain name, or the folder or the lock file cannot be made or locked.
pub(crate) fn try_lock_state_file(
    dir: &Path,
    key: &str,
    label: &str,
) -> Result<Option<File>, String> {
    let (file, path) = open_lock_file(dir, key, label)?;
    match file.try_lock() {
        Ok(()) => {
            // Without a fresh age, the orphan prune can remove this live lock.
            refresh_lock_age(&file, &path)?;
            Ok(Some(file))
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(e) => Err(format!(
            "cannot lock {}: {e}. Fix: check the permissions of that file and its folder.",
            path.display()
        )),
    }
}

/// Set a held lock's modified time to now, so the orphan prune keeps it.
///
/// # Errors
/// Returns the lock path, the cause, and a fix line when the time cannot be set.
fn refresh_lock_age(file: &File, path: &Path) -> Result<(), String> {
    file.set_modified(std::time::SystemTime::now())
        .map_err(|e| {
            format!(
                "cannot refresh the age of the lock {} ({e}). Fix: check the permissions of that \
                 file and its folder, or run `llmenv doctor` to check the state directory.",
                path.display()
            )
        })
}

/// Whether `path` is a state file the stale sweep may remove: a `.json` file, or a copy that a
/// corrupt move-aside kept (`<stem>.json.corrupt` or `<stem>.json.corrupt.N`, #3372). A copy is
/// not a `.json` file by extension, so it needs its own check.
fn is_prunable_state_file(path: &Path) -> bool {
    if path.extension().and_then(|e| e.to_str()) == Some("json") {
        return true;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some((stem, tail)) = name.split_once(".json.corrupt") else {
        return false;
    };
    let numbered = tail
        .strip_prefix('.')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    !stem.is_empty() && (tail.is_empty() || numbered)
}

/// Scan `dir` and delete the state files of [`is_prunable_state_file`] older than
/// `max_age_days`. Fail-soft: any stat/read error is logged and skipped, never propagated — pruning is
/// a best-effort cleanup, not correctness-critical. Each failure is also an agent
/// notice, because the engine drops a hook's stderr (#2746, #2833).
pub(crate) fn prune_stale_json_files(dir: &Path, max_age_days: u64) {
    prune_stale_json_files_with(dir, max_age_days, AgeSource::MtimeOrCtime);
}

/// [`prune_stale_json_files`] with the age source given. A file restored with an old mtime keeps
/// that mtime, so production counts the change time too (#3275).
fn prune_stale_json_files_with(dir: &Path, max_age_days: u64, source: AgeSource) {
    let max_age = Duration::from_secs(max_age_days.saturating_mul(86_400));
    let Some(entries) = read_dir_logged(dir, "stale-session pruning") else {
        return;
    };
    // One notice for the pass, not one for each entry of a folder that cannot be changed (#4226).
    let mut failures = crate::agent_notice::Batch::new(prune_failed_notice);
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                note_prune_failure(
                    &mut failures,
                    "cannot read an entry of the state folder",
                    dir,
                    &e,
                );
                continue;
            }
        };
        let path = entry.path();
        if !is_prunable_state_file(&path) {
            continue;
        }
        match file_age(&path, source) {
            Ok(Some(age)) if is_stale(age, max_age) => {
                if let Some(e) = removal_error_to_log(std::fs::remove_file(&path)) {
                    note_prune_failure(
                        &mut failures,
                        "cannot prune the stale state file",
                        &path,
                        &e,
                    );
                }
            }
            Ok(_) => {}
            Err(e) => {
                note_prune_failure(
                    &mut failures,
                    "cannot read the age of the state file",
                    &path,
                    &e,
                );
            }
        }
    }
}

/// Whether a file of `age` is past `max_age`. A file exactly at the limit is kept.
fn is_stale(age: Duration, max_age: Duration) -> bool {
    age > max_age
}

/// The age of `path`. `None` for a file that is gone, which is the normal outcome of a race.
/// An mtime a little in the future counts as age zero, so the file is kept. An mtime far in the
/// future gives way to the change time (#4227).
/// The age is the entry's own, not its target's: the caller removes the entry itself, so a
/// symlink must be judged by its own mtime (#3094, #3108).
fn file_age(path: &Path, source: AgeSource) -> std::io::Result<Option<Duration>> {
    file_age_at(path, source, std::time::SystemTime::now())
}

/// [`file_age`] against the clock `now` that the caller holds.
fn file_age_at(
    path: &Path,
    source: AgeSource,
    now: std::time::SystemTime,
) -> std::io::Result<Option<Duration>> {
    let stamp = match std::fs::symlink_metadata(path) {
        Ok(meta) => file_stamp_trusted(&meta, source, now)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // Hooks keep only ERROR-level logs, so the skew is logged at that level.
    let age = now.duration_since(stamp).unwrap_or_else(|_| {
        tracing::error!(
            path = %path.display(),
            "modified time is in the future (clock skew); the file is kept"
        );
        Duration::ZERO
    });
    Ok(Some(age))
}

/// The one notice for the entries that a prune pass could not read or remove (#4226). The example
/// is a path, never an error chain, because the notice spools to whichever project runs the next
/// hook (#3507). The log lists each entry with its cause.
fn prune_failed_notice(count: usize, example: &str) -> String {
    let (entries, stay) = if count == 1 {
        ("entry", "it stays")
    } else {
        ("entries", "they stay")
    };
    format!(
        "llmenv: cannot clean up {count} state {entries}, so {stay} on disk. The first is \
         {example}, and the llmenv log lists each one. Fix: check the permissions of those files \
         and their folder, or run `llmenv doctor` to check the state directory."
    )
}

/// Count a state-file pruning failure for the notice of the pass. The log shows each failure at
/// error level, which the default filter shows.
fn note_prune_failure(
    failures: &mut crate::agent_notice::Batch,
    what: &str,
    path: &Path,
    err: &std::io::Error,
) {
    failures.add(
        format!("{what} {} ({err}), so it stays on disk", path.display()),
        path.display().to_string(),
    );
}

/// The state file name for the agent that fired the hook. Parallel subagents share the session
/// id, so each subagent gets its own state (#2901, #2936). The main agent keeps the bare session
/// id, which the Stop handlers and the `/clear` reset also use. The agent part is a hash of the
/// session id and the agent id, so any `agent_id` is safe in a path and no two keys are equal.
/// A session id that is not a plain name comes back as it is, so the caller still rejects it.
pub(crate) fn agent_state_key(session_id: &str, payload: &serde_json::Value) -> String {
    let agent_id = match payload.get("agent_id") {
        None | Some(serde_json::Value::Null) => return session_id.to_string(),
        _ if !crate::paths::is_valid_short_name(session_id) => return session_id.to_string(),
        Some(serde_json::Value::String(id)) => id.clone(),
        Some(other) => other.to_string(),
    };
    let hash = super::record_hash::hash_prefix(format!("{session_id}\0{agent_id}").as_bytes());
    format!("{session_id}.agent-{hash}")
}

/// Whether a `SessionStart` `source` means the model's context was emptied, so
/// state that records what the model has seen no longer holds (#2381).
pub(crate) fn context_was_lost(source: Option<&str>) -> bool {
    matches!(source, Some("startup" | "clear" | "compact"))
}

/// Delete the read-once cache, the read-before-edit record, and the repeat-call
/// counter of one session.
/// After a compaction the model holds none of the file contents it read, so a
/// stale record would deny a re-read or excuse an edit of an unseen file.
/// The model also cannot remember the earlier calls, so a stale repeat counter
/// would warn about a call that is new to it.
/// Fail-soft: a file that cannot be removed is logged and the hook goes on.
fn reset_read_state(state_dir: &Path, session_id: &str) {
    if !crate::paths::is_valid_short_name(session_id) {
        crate::agent_notice::record_logged(format!(
            "llmenv: the read state was not reset, because the session id {session_id:?} is not \
             a plain name. Fix: check the session id that the engine sends to the hook."
        ));
        return;
    }
    for path in [
        super::read_once::session_cache_path(state_dir, session_id),
        super::slippage::stats_path(state_dir, session_id),
        super::repeat_detect::session_state_path(state_dir, session_id),
    ] {
        // The model lost this content in compaction, so a record that survives can deny a re-read
        // or excuse an edit. The agent must hear about it, because the engine drops hook stderr.
        if let Err(e) = remove_if_present(&path) {
            crate::agent_notice::record_logged(format!(
                "llmenv: cannot reset the read state {} ({e}), so a stale record may stay. Fix: \
                 check the permissions of that file and its folder, or run `llmenv doctor` to \
                 check the state directory.",
                path.display()
            ));
        }
    }
}

/// The compaction reset for the session `session_id`, when the engine sent one. A state dir that
/// cannot be found is an agent notice, because the engine drops hook stderr.
pub(crate) fn reset_read_state_after_compaction(
    session_id: Option<&str>,
    state_dir: impl FnOnce() -> anyhow::Result<PathBuf>,
) {
    let Some(session_id) = session_id else {
        return;
    };
    match state_dir() {
        Ok(state_dir) => reset_read_state(&state_dir, session_id),
        Err(e) => crate::agent_notice::record_logged(format!(
            "llmenv: the read state was not reset after compaction, because no state dir could be \
             found ({e}). Fix: set the state directory, or run `llmenv doctor` to check the paths."
        )),
    }
}

/// Remove `path`; a file that is already gone counts as removed.
fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The error to log for a file removal, or `None` when the file is already gone. A missing file
/// is the normal outcome of a race, so it is not an error (#2657).
pub(crate) fn removal_error_to_log(result: std::io::Result<()>) -> Option<std::io::Error> {
    match result {
        Ok(()) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(e),
    }
}

/// The entries of `dir`, or `None` after a log line and an agent notice that name why they
/// cannot be read. A missing directory is normal, so it returns `None` with no log.
fn read_dir_logged(dir: &Path, purpose: &str) -> Option<std::fs::ReadDir> {
    match std::fs::read_dir(dir) {
        Ok(entries) => Some(entries),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            tracing::error!("cannot read {} for {purpose}: {e}", dir.display());
            crate::agent_notice::record(format!(
                "llmenv: {purpose} cannot read {} ({e}), so old state files stay on disk. Fix: \
                 check the permissions of that folder, or run `llmenv doctor`.",
                dir.display()
            ));
            None
        }
    }
}

/// Whether the session file at `json` is gone. A dangling link still counts as present, since
/// the entry exists and belongs to its session. `exists()` follows the link and would say absent
/// (#3116). An unreadable entry counts as present, so the lock is kept and the cause is logged.
pub(super) fn json_entry_is_absent(json: &Path) -> bool {
    let mut failures = crate::agent_notice::Batch::new(prune_failed_notice);
    entry_is_absent(json, &mut failures)
}

/// [`json_entry_is_absent`] for a loop, which counts its failures in `failures` (#4226).
fn entry_is_absent(json: &Path, failures: &mut crate::agent_notice::Batch) -> bool {
    match std::fs::symlink_metadata(json) {
        Ok(_) => false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            note_prune_failure(
                failures,
                "cannot read the session file, so the lock stays",
                json,
                &e,
            );
            false
        }
    }
}

/// Remove `.lock` files in `dir` older than `max_age_days` whose `.json` is gone. A session in its
/// first update holds a lock with no `.json` yet; removing that lock would let a second writer
/// lock a new file and lose an update, so only old locks go.
pub(crate) fn prune_orphan_locks(dir: &Path, max_age_days: u64) {
    prune_orphan_locks_with(dir, max_age_days, AgeSource::MtimeOrCtime);
}

/// [`prune_orphan_locks`] with the age source given (#3275).
fn prune_orphan_locks_with(dir: &Path, max_age_days: u64, source: AgeSource) {
    let Some(entries) = read_dir_logged(dir, "stale lock pruning") else {
        return;
    };
    let max_age = Duration::from_secs(max_age_days.saturating_mul(86_400));
    // One notice for the pass, not one for each lock (#4226).
    let mut failures = crate::agent_notice::Batch::new(prune_failed_notice);
    for entry in entries {
        let path = match entry {
            Ok(entry) => entry.path(),
            Err(e) => {
                note_prune_failure(
                    &mut failures,
                    "cannot read an entry of the lock folder",
                    dir,
                    &e,
                );
                continue;
            }
        };
        if path.extension().and_then(|e| e.to_str()) != Some("lock") {
            continue;
        }
        // A lock whose age cannot be read is kept, and the cause is logged (#2858).
        let stale = match file_age(&path, source) {
            Ok(age) => age.is_some_and(|age| is_stale(age, max_age)),
            Err(e) => {
                note_prune_failure(&mut failures, "cannot read the age of the lock", &path, &e);
                false
            }
        };
        if stale
            && entry_is_absent(&path.with_extension("json"), &mut failures)
            && let Some(e) = removal_error_to_log(std::fs::remove_file(&path))
        {
            note_prune_failure(&mut failures, "cannot remove the stale lock", &path, &e);
        }
    }
}

#[cfg(test)]
mod removal_tests {
    use super::removal_error_to_log;
    use std::io::{Error, ErrorKind};

    #[test]
    fn a_removal_that_succeeds_or_finds_nothing_logs_nothing() {
        assert!(removal_error_to_log(Ok(())).is_none());
        assert!(removal_error_to_log(Err(Error::from(ErrorKind::NotFound))).is_none());
    }

    #[test]
    fn any_other_removal_error_is_returned_to_log() {
        let logged = removal_error_to_log(Err(Error::from(ErrorKind::PermissionDenied)));
        assert_eq!(logged.map(|e| e.kind()), Some(ErrorKind::PermissionDenied));
    }
}

/// Seconds since the Unix epoch; 0 for a clock set before 1970.
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod reset_tests;
