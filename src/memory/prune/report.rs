//! The summary that `llmenv memory prune` prints. Only the command prints it: the `auto_prune`
//! pass of `llmenv export` must keep stdout for the shell (#2947).

use super::{Expired, PruneResult};
use crate::memory::prune::rule::UNUSED_WEIGHT;

/// The characters of a record that the dry run shows.
const SHOWN_CHARS: usize = 80;

/// The summary of one prune pass.
pub(super) fn text(result: &PruneResult) -> String {
    let title = if result.dry_run {
        "Prune dry-run — no changes made."
    } else {
        "Prune complete."
    };
    let mut lines = vec![
        title.to_string(),
        format!("  Records read: {}", result.total),
    ];
    let mut count = |n: usize, what: &str| {
        if n > 0 {
            lines.push(format!("  {what}: {n}"));
        }
    };
    count(result.protected_topics, "Shared topics, not read");
    count(result.important, "Kept, high or critical importance");
    count(result.young, "Kept, newer than the prune_after age");
    count(
        result.used,
        &format!("Kept, still in use (weight {UNUSED_WEIGHT} or more)"),
    );
    count(
        result.unknown,
        "Kept, an importance that prune does not know",
    );
    count(result.no_data, "Kept, no valid date or weight");
    if let Some(note) = &result.unread_note {
        lines.push(format!("  {note}"));
    }
    if result.dry_run {
        lines.push(format!("  Would delete: {}", result.expired.len()));
        lines.extend(result.expired.iter().map(expired_line));
    } else {
        lines.push(format!("  Deleted: {}", result.forgotten));
        let failed = result.expired.len().saturating_sub(result.forgotten);
        if failed > 0 {
            lines.push(format!("  Not deleted, the call failed: {failed}"));
        }
    }
    if let Some(path) = &result.backup {
        lines.push(format!("  Backup: {}", path.display()));
        lines.push(format!(
            "  To bring the records back: llmenv memory consolidate --restore '{}'",
            path.display()
        ));
    }
    lines.join("\n")
}

/// One record that a real run deletes. A stored memory cannot put a control character on the
/// terminal.
fn expired_line(expired: &Expired) -> String {
    use crate::util::strip_unsafe_chars;
    let r = &expired.record;
    let summary = strip_unsafe_chars(&r.summary);
    format!(
        "    [{}] {}, {} days, weight {:.3}: {}",
        strip_unsafe_chars(&r.topic),
        strip_unsafe_chars(&r.importance),
        expired.days,
        r.weight.unwrap_or_default(),
        summary.chars().take(SHOWN_CHARS).collect::<String>()
    )
}

impl PruneResult {
    /// The records that prune kept because it cannot place them, as a sentence, or `None`.
    pub(crate) fn kept_unplaced(&self) -> Option<String> {
        (self.unknown > 0).then(|| {
            format!(
                "{} record(s) that prune cannot place, with an importance it does not know. Fix: \
                 check the icm version, or run `llmenv memory prune --dry-run` to see the counts",
                self.unknown
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::recall_json::RecallRecord;

    #[test]
    fn records_that_prune_cannot_place_are_named() {
        assert_eq!(PruneResult::default().kept_unplaced(), None);
        let result = PruneResult {
            unknown: 2,
            ..Default::default()
        };
        let text = result.kept_unplaced().unwrap_or_default();
        assert!(
            text.starts_with("2 record(s) that prune cannot place"),
            "{text}"
        );
    }

    #[test]
    fn a_dry_run_lists_each_record_on_one_safe_line() {
        let result = PruneResult {
            total: 3,
            used: 2,
            dry_run: true,
            expired: vec![Expired {
                record: RecallRecord {
                    topic: "context-p".into(),
                    importance: "low".into(),
                    summary: format!("a\n\u{1b}[2J{}", "x".repeat(100)),
                    weight: Some(0.0321),
                    ..RecallRecord::default()
                },
                days: 45,
            }],
            ..Default::default()
        };
        let text = text(&result);
        let line = text.lines().last().unwrap_or_default();
        assert!(
            line.starts_with("    [context-p] low, 45 days, weight 0.032: a"),
            "{text}"
        );
        assert!(!line.contains('\u{1b}'), "{text}");
        assert!(line.len() < 130, "{text}");
        assert!(text.contains("Would delete: 1"), "{text}");
        assert!(
            text.contains("Kept, still in use (weight 0.1 or more): 2"),
            "{text}"
        );
    }

    #[test]
    fn a_real_run_names_the_failures_and_the_backup() {
        let expired = || Expired {
            record: RecallRecord::default(),
            days: 1,
        };
        let result = PruneResult {
            total: 2,
            forgotten: 1,
            expired: vec![expired(), expired()],
            backup: Some("/s/b.json".into()),
            ..Default::default()
        };
        let text = text(&result);
        assert!(text.contains("Deleted: 1"), "{text}");
        assert!(text.contains("the call failed: 1"), "{text}");
        assert!(text.contains("--restore '/s/b.json'"), "{text}");
    }
}
