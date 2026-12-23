//! The summary that `llmenv memory prune` prints. Only the command prints it: the `auto_prune`
//! pass of `llmenv export` must keep stdout for the shell (#2947).

use super::{Expired, PruneResult};
use crate::memory::backup::restore_command;
use crate::memory::prune::rule::WEIGHT_LIMIT;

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
        result.weighty,
        &format!("Kept, ICM weight {WEIGHT_LIMIT} or more"),
    );
    count(result.long_excerpt, "Kept, an excerpt too long to back up");
    count(
        result.deleted.changed,
        "Not deleted, changed during the run or not returned again",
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
        lines.push(format!("  Deleted: {}", result.deleted.forgotten));
        lines.extend(result.deleted.errors.iter().map(|e| format!("  {e}")));
        if result.deleted.failed > 0 {
            lines.push(format!(
                "  No confirmed delete, because a call failed: {}",
                result.deleted.failed
            ));
        }
    }
    if let Some(path) = &result.backup {
        lines.push(format!("  Backup: {}", path.display()));
        lines.push(format!(
            "  To bring the records back: {}",
            restore_command(path)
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
    /// What the user must learn about an automatic pass, one line for each fact.
    pub(crate) fn notices(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(backup) = &self.backup {
            let kept = match self.deleted.changed {
                0 => String::new(),
                n => format!(", and kept {n} that changed or that icm did not return again"),
            };
            lines.push(format!(
                "auto_prune deleted {} old memories{kept}. To bring them back: {}",
                self.deleted.forgotten,
                restore_command(backup)
            ));
            lines.extend(self.unread_note.clone());
        }
        if self.deleted.failed > 0 {
            lines.push(format!(
                "warning: auto_prune has no confirmed delete for {} memories: {}. Fix: check the \
                 memory server with `llmenv doctor`",
                self.deleted.failed,
                self.deleted.errors.first().map_or("", String::as_str)
            ));
        }
        if self.late_topics > 0 || self.deleted.late > 0 {
            lines.push(format!(
                "warning: auto_prune stopped at its time limit, before it read {} topics and \
                 deleted {} memories. Fix: run `llmenv memory prune`, which has no time limit",
                self.late_topics, self.deleted.late
            ));
        }
        let unplaced = self.unknown.saturating_add(self.no_data);
        if unplaced > 0 {
            lines.push(format!(
                "warning: auto_prune kept {unplaced} memories with an importance, a date, or a \
                 weight that it cannot read. Fix: check the icm version, or run `llmenv memory \
                 prune --dry-run` to see the counts"
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::super::Deleted;
    use super::*;
    use crate::memory::recall_json::RecallRecord;

    #[test]
    fn an_automatic_pass_tells_what_it_deleted_and_what_it_cannot_read() {
        assert!(PruneResult::default().notices().is_empty());
        let result = PruneResult {
            unknown: 2,
            no_data: 1,
            deleted: Deleted {
                forgotten: 4,
                changed: 2,
                failed: 1,
                late: 5,
                errors: vec!["icm did not confirm the delete of memory a: down".into()],
            },
            late_topics: 7,
            backup: Some("/s/b.json".into()),
            ..Default::default()
        };
        let lines = result.notices();
        assert_eq!(lines.len(), 4, "{lines:?}");
        let first = "auto_prune deleted 4 old memories, and kept 2 that changed";
        assert!(lines[0].starts_with(first), "{lines:?}");
        assert!(lines[0].ends_with("--restore '/s/b.json'"), "{lines:?}");
        assert!(
            lines[1].contains("no confirmed delete for 1 memories: icm did not"),
            "{lines:?}"
        );
        assert!(
            lines[2].contains("read 7 topics and deleted 5 memories"),
            "{lines:?}"
        );
        assert!(lines[3].contains("kept 3 memories"), "{lines:?}");
    }

    // A timeout can hide a delete that icm completed, so the backup matters with no count too.
    #[test]
    fn a_pass_with_no_confirmed_delete_still_names_the_backup() {
        let result = PruneResult {
            deleted: Deleted {
                failed: 3,
                ..Deleted::default()
            },
            backup: Some("/s/b.json".into()),
            unread_note: Some("5 more memories were not read".into()),
            ..Default::default()
        };
        let lines = result.notices();
        assert_eq!(lines[1], "5 more memories were not read");
        assert!(lines[0].ends_with("--restore '/s/b.json'"), "{lines:?}");
    }

    #[test]
    fn a_dry_run_lists_each_record_on_one_safe_line() {
        let result = PruneResult {
            total: 3,
            weighty: 2,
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
        assert!(text.contains("Kept, ICM weight 0.1 or more: 2"), "{text}");
    }

    #[test]
    fn a_real_run_names_the_failures_and_the_backup() {
        let expired = || Expired {
            record: RecallRecord::default(),
            days: 1,
        };
        let result = PruneResult {
            total: 2,
            deleted: Deleted {
                forgotten: 1,
                failed: 1,
                ..Deleted::default()
            },
            expired: vec![expired(), expired()],
            backup: Some("/s/b.json".into()),
            ..Default::default()
        };
        let text = text(&result);
        assert!(text.contains("Deleted: 1"), "{text}");
        assert!(text.contains("a call failed: 1"), "{text}");
        assert!(text.contains("--restore '/s/b.json'"), "{text}");
    }
}
