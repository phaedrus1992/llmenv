//! The notices that a `SessionStart` event adds for the agent (#2815).
//!
//! The hint about stale `state/tmp` entries is shown once per UTC day. The day is kept in a
//! marker file in the state directory, so a later session on the same day stays quiet.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::materialize::tmp_sweep::{self, StaleSummary};

use super::mcp_health;
use super::notice::problem_notice;
use crate::trace::SessionStartPhases;

/// The marker file that holds the UTC day of the last stale-entry hint.
const HINT_MARKER: &str = "stale-tmp-hint.day";

/// The fix for a problem with the state directory, named in every notice about it.
const STATE_FIX: &str = "run `llmenv doctor` to check the state directory";

const KIB: u64 = 1 << 10;
const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The notices for a `SessionStart` event: the MCP health line, the cache roots line, and the
/// stale `state/tmp` hint, then the `plugin-sync` warnings about a new major version.
/// Each part is joined in that order.
///
/// Returns a tuple of the notice string (if any) and the sub-phase timing data
/// for this session start (#3011).
pub(super) fn session_start_notices(
    rt: Option<&tokio::runtime::Runtime>,
    config: &crate::config::Config,
    config_dir: &Path,
    active: &crate::scope::ActiveScopes,
    roots_notice: Option<String>,
) -> (Option<String>, SessionStartPhases) {
    let (health, mut phases) =
        match rt.and_then(|rt| mcp_health::session_start_notice(rt, config, config_dir, active)) {
            Some((notice, phases)) => (Some(notice), phases),
            None => (None, SessionStartPhases::default()),
        };
    let base = match (health, roots_notice) {
        (Some(h), Some(r)) => Some(format!("{h}{r}")),
        (h, r) => h.or(r),
    };
    let t_stale = std::time::Instant::now();
    // The marker stays in the state folder of the user, so the hint shows one time a day. The
    // sweep also covers the state folder of this session.
    let tmp_state = crate::adapter::temp_dir::state_root()
        .and_then(|root| Ok((root, crate::paths::state_dir()?)));
    let hint = match (config.cache.tmp_gc_hours(), tmp_state) {
        // `null` turns the state/tmp sweep off, so no entry is stale (#2829, #4046).
        (None, _) => None,
        (Some(hours), Ok((marker_dir, session_dir))) => stale_tmp_hint(
            (&marker_dir, &session_dir),
            hours,
            SystemTime::now(),
            crate::materialize::cache::AgeSource::MtimeOrCtime,
            crate::materialize::open_files::open_paths,
        ),
        (Some(_), Err(e)) => Some(problem_notice(
            &format!("the stale state/tmp check did not run: {e:#}"),
            "run `llmenv doctor` to check the state directory",
        )),
    };
    if config.cache.tmp_gc_hours().is_some() {
        phases.stale_hint = Some(t_stale.elapsed());
    }
    let notices: Vec<String> = [base, hint, major_version_notice()]
        .into_iter()
        .flatten()
        .collect();
    let result = (!notices.is_empty()).then(|| notices.join("\n"));
    (result, phases)
}

/// Each warning of `plugin-sync` about a new major version that no session has had (#4483).
fn major_version_notice() -> Option<String> {
    crate::adapter::temp_dir::state_root()
        .and_then(|dir| crate::plugins::versions::take_notice(&dir))
        .unwrap_or_else(|e| {
            Some(problem_notice(
                &format!("the plugin version record is not usable: {e:#}"),
                "run `llmenv plugin-sync`, which starts a bad record again",
            ))
        })
}

/// The hint for stale `state/tmp` entries, or `None` when today's hint is already shown, or
/// when nothing is stale. A failed check returns a notice, so the problem reaches the agent.
/// The notice for the state folders that could not be read.
fn folder_notice(errors: &[String]) -> Option<String> {
    (!errors.is_empty()).then(|| {
        problem_notice(
            &format!("the stale state/tmp check failed: {}", errors.join("; ")),
            STATE_FIX,
        )
    })
}

fn stale_tmp_hint(
    (marker_dir, session_dir): (&Path, &Path),
    hours: u64,
    now: SystemTime,
    source: crate::materialize::cache::AgeSource,
    in_use: impl FnOnce() -> anyhow::Result<Vec<std::path::PathBuf>>,
) -> Option<String> {
    let day = utc_day(now);
    let marker = marker_dir.join(HINT_MARKER);
    // The day, and after a failed list of open files also `recheck` for a folder that was not
    // read.
    let recheck = format!("{day} recheck");
    let mut folders_only = false;
    match crate::paths::bounded::state_text_io(&marker) {
        Ok(text) if text.trim() == day.to_string() => return None,
        Ok(text) => folders_only = text.trim() == recheck,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Some(problem_notice(
                &format!("cannot read {}: {e}", marker.display()),
                STATE_FIX,
            ));
        }
    }
    let older_than = Duration::from_secs(hours.saturating_mul(3600));
    let dirs = match crate::adapter::temp_dir::sweep_dirs(session_dir) {
        Ok(dirs) => dirs,
        Err(e) => {
            return Some(problem_notice(
                &format!("the stale state/tmp check failed: {e:#}"),
                STATE_FIX,
            ));
        }
    };
    let rule = crate::materialize::expiry::AgeRule { older_than, source };
    if folders_only {
        // The list of open files already failed today, so this check does not run `lsof`.
        let (_, errors) = tmp_sweep::stale_summary_of(&dirs, rule, || Ok(Vec::new()));
        return folder_notice(&errors);
    }
    let listing_failed = std::cell::Cell::new(false);
    let in_use = || in_use().inspect_err(|_| listing_failed.set(true));
    let (summary, errors) = tmp_sweep::stale_summary_of(&dirs, rule, in_use);
    let failed = folder_notice(&errors);
    // A failed write repeats the hint in the next session, so the problem is shown each time.
    // A folder that could not be read is checked again too (#4793). A failed list of open files
    // is not, because `lsof` can hang for a minute.
    let write_problem = (errors.is_empty() || listing_failed.get())
        .then(|| {
            let done = if errors.is_empty() {
                day.to_string()
            } else {
                recheck
            };
            std::fs::write(&marker, done).err()
        })
        .flatten()
        .map(|e| {
            problem_notice(
                &format!("cannot write {}: {e}", marker.display()),
                STATE_FIX,
            )
        });
    let hint = (summary.count > 0).then(|| stale_tmp_text(&summary, hours));
    let unreadable = (summary.unreadable > 0).then(|| {
        problem_notice(
            &format!(
                "{} state/tmp entries could not be read for the stale check",
                summary.unreadable
            ),
            STATE_FIX,
        )
    });
    [hint, failed, unreadable, write_problem]
        .into_iter()
        .flatten()
        .reduce(|acc, next| format!("{acc}\n{next}"))
}

/// The one-line hint. It names the count, the size, the retention, and the command.
fn stale_tmp_text(summary: &StaleSummary, hours: u64) -> String {
    format!(
        "llmenv: {} state/tmp entries ({}{}) have not changed in {hours} hours. \
         Fix: run `llmenv clean` to remove them.",
        summary.count,
        if summary.bytes_partial {
            "at least "
        } else {
            ""
        },
        human_bytes(summary.bytes)
    )
}

/// The whole UTC days since the Unix epoch. A clock before the epoch counts as day 0.
fn utc_day(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400)
}

/// A byte count in the largest unit that keeps the number at least 1. Integer division only,
/// so the text is exact and needs no float cast.
fn human_bytes(bytes: u64) -> String {
    if bytes >= GIB {
        format!("{} GiB", bytes / GIB)
    } else if bytes >= MIB {
        format!("{} MiB", bytes / MIB)
    } else if bytes >= KIB {
        format!("{} KiB", bytes / KIB)
    } else {
        format!("{bytes} B")
    }
}

// The tests pass an empty in-use list, so no test runs a system-wide `lsof` (#3428).
#[cfg(test)]
mod tests;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod unit_tests {
    use proptest::prelude::*;

    use super::human_bytes;

    proptest! {
        /// The number always fits its unit: it is at least 1 in its unit, and below the next one.
        #[test]
        fn the_unit_keeps_the_number_in_range(bytes in 1024_u64..u64::MAX) {
            let text = human_bytes(bytes);
            let (number, unit) = text.split_once(' ').unwrap();
            let number: u64 = number.parse().unwrap();

            let (unit_size, next) = match unit {
                "KiB" => (1 << 10, 1 << 20),
                "MiB" => (1 << 20, 1 << 30),
                "GiB" => (1 << 30, u64::MAX),
                other => panic!("unexpected unit {other}"),
            };
            prop_assert!(number >= 1);
            prop_assert_eq!(number, bytes / unit_size);
            prop_assert!(bytes < next || next == u64::MAX);
        }
    }
}

#[cfg(all(test, unix))]
mod failure_tests;
