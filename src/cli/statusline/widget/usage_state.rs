//! Usage-state files that carry the last reading of each usage window, for the pace delta.

use super::*;

/// Delta from the previously-recorded used percentage for `key`, e.g.
/// `" (+4.5)"`. Best-effort: reads/writes a small `<state_dir>/<key>` file
/// (`"<pct> <unix_ts>"`), rewriting at most once a minute so the delta
/// reflects real change rather than per-render noise. Empty when there's no
/// state dir, no prior sample, the change rounds to zero, or the prior sample is not in the same
/// usage zone as `now`. `zone_start` is the start of the zone that holds `now`; `None` when the
/// window has no reset time, so no zone is known.
pub(super) fn usage_delta(
    state_dir: Option<&Path>,
    key: &str,
    pct: f64,
    now: i64,
    zone_start: Option<i64>,
) -> String {
    let Some(dir) = state_dir else {
        return String::new();
    };
    let path = dir.join(key);
    let prev = read_usage_state(&path);
    let stale = match prev {
        UsageState::Sample(_, ts) => !crate::util::ttl::is_within(ts, now, 60),
        UsageState::First | UsageState::Unreadable => true,
    };
    if stale {
        write_usage_state(&path, pct, now);
    }
    match prev {
        UsageState::Sample(prev_pct, ts) if in_zone(ts, now, zone_start) => {
            format_delta(pct - prev_pct)
        }
        UsageState::Sample(..) | UsageState::First => String::new(),
        // The marker takes the value, so an unreadable state does not look like no change
        // (#3745). The write above replaces the file for the next render.
        UsageState::Unreadable => format!(" ({})", crate::cli::statusline::UNKNOWN_MARKER),
    }
}

/// Whether a sample taken at `ts` is comparable with `now` inside the zone that starts at
/// `zone_start`. A sample from an earlier zone, or one dated after `now`, is not comparable.
/// The zone itself is the reset window, so no extra age constant is needed.
fn in_zone(ts: i64, now: i64, zone_start: Option<i64>) -> bool {
    zone_start.is_some_and(|start| ts >= start && ts <= now)
}

/// What the state file holds.
#[derive(Clone, Copy)]
enum UsageState {
    /// No file: the first sample.
    First,
    /// The last reading and its time.
    Sample(f64, i64),
    /// The file cannot be read or parsed.
    Unreadable,
}

fn read_usage_state(path: &Path) -> UsageState {
    let contents = match crate::paths::bounded::state_text_io(path) {
        Ok(contents) => contents,
        // A missing file is the first sample. Any other read error is logged, not hidden.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return UsageState::First,
        Err(e) => {
            tracing::error!("usage state {} cannot be read: {e}", path.display());
            return UsageState::Unreadable;
        }
    };
    let mut it = contents.split_whitespace();
    let parsed = it
        .next()
        .and_then(|p| p.parse().ok())
        .zip(it.next().and_then(|t| t.parse().ok()));
    match parsed {
        Some((pct, ts)) => UsageState::Sample(pct, ts),
        None => {
            tracing::error!("usage state {} has no reading", path.display());
            UsageState::Unreadable
        }
    }
}

pub(super) fn write_usage_state(path: &Path, pct: f64, now: i64) {
    if let Some(parent) = path.parent()
        && let Err(e) = crate::paths::create_dir_owner_only(parent)
    {
        tracing::error!(
            "usage delta state dir {} unavailable: {e}",
            parent.display()
        );
        return;
    }
    // Best-effort: a failed write only means the next render's `{delta}`
    // placeholder is empty, not a broken widget — but still worth a trace.
    if let Err(e) = crate::paths::write_owner_only(path, format!("{pct} {now}").as_bytes()) {
        tracing::error!("usage delta state write to {} failed: {e}", path.display());
    }
}

fn format_delta(delta: f64) -> String {
    if delta.abs() < 0.05 {
        String::new()
    } else if delta > 0.0 {
        format!(" (+{delta:.1})")
    } else {
        format!(" ({delta:.1})")
    }
}

/// Directory for usage delta state, alongside the materialized session data
/// (`$CLAUDE_CONFIG_DIR/statusline-state`). `None` when the engine didn't
/// export `CLAUDE_CONFIG_DIR`, which disables delta tracking.
pub(super) fn usage_state_dir() -> Option<PathBuf> {
    // A value that is not UTF-8 turns tracking off, so the log says why (#2607).
    usage_state_dir_with_env(&|name| {
        crate::env_var::utf8_var(name)
            .inspect_err(|e| tracing::warn!("usage state dir: {e:#}"))
            .ok()
            .flatten()
    })
}

/// [`usage_state_dir`] with an injectable env-var provider so tests can
/// exercise the set-but-empty case without mutating real process env vars.
pub(super) fn usage_state_dir_with_env(
    get_env: &impl Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    // A set-but-empty `CLAUDE_CONFIG_DIR=` must disable delta tracking like an
    // unset one, not resolve to the relative path `statusline-state` (#1111).
    get_env("CLAUDE_CONFIG_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("statusline-state"))
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;
    proptest! {
        /// Whatever the state file holds, reading it never panics, and a `Sample` only comes from two
        /// numbers.
        #[test]
        fn usage_state_read_never_panics_on_any_text(text in "\\PC{0,40}") {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("state");
            std::fs::write(&path, &text).unwrap();
            if let UsageState::Sample(_, _) = read_usage_state(&path) {
                let mut words = text.split_whitespace();
                prop_assert!(words.next().and_then(|w| w.parse::<f64>().ok()).is_some());
                prop_assert!(words.next().and_then(|w| w.parse::<i64>().ok()).is_some());
            }
        }

        /// A written reading reads back as the same sample.
        #[test]
        fn usage_state_write_then_read_round_trips(pct in -1.0e6f64..1.0e6, now in 0i64..4_000_000_000) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("state");
            write_usage_state(&path, pct, now);
            match read_usage_state(&path) {
                UsageState::Sample(p, t) => {
                    prop_assert_eq!(p.to_bits(), pct.to_bits());
                    prop_assert_eq!(t, now);
                }
                _ => prop_assert!(false, "a written reading must read back"),
            }
        }
    }
}
