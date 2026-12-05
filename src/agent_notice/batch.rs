//! One notice for a pass whose items fail in the same way (#4197).
//!
//! A pass that works many items, such as the jobs of a resume or the files of a copy, can fail
//! for each of them when the cause is shared. A notice for each item prints a line for each item
//! at every start. A [`Batch`] counts the failures and records one notice when the pass ends, with
//! the count and an example of the first item. The detail of each item goes to the log.

/// Builds the notice text from the number of failed items and the example of the first item.
pub(crate) type NoticeText = fn(count: usize, example: &str) -> String;

/// The failed items of one pass. The notice is recorded when the batch is dropped, so a normal
/// return, an early `return`, and a `?` all report the failures that were counted. A process that
/// is killed, or that aborts on a panic, runs no destructor, so the log is the only record then.
pub(crate) struct Batch {
    example: Option<String>,
    count: usize,
    text: NoticeText,
}

impl Batch {
    /// An empty batch. `text` builds the one notice, and it ends with a `Fix:` sentence.
    pub(crate) fn new(text: NoticeText) -> Self {
        Self {
            example: None,
            count: 0,
            text,
        }
    }

    /// Count one failed item. `log_detail` goes to the log at error level, so the log keeps every
    /// item. `example` is the part of the first item that the notice shows. It is a path or a
    /// fixed reason and never an error chain, because the notice spools to whichever project runs
    /// the next hook (#3507).
    pub(crate) fn add(&mut self, log_detail: impl AsRef<str>, example: impl Into<String>) {
        tracing::error!("{}", log_detail.as_ref());
        self.count += 1;
        self.example.get_or_insert_with(|| example.into());
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        if let Some(example) = &self.example {
            super::record_logged((self.text)(self.count, example));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Batch;

    fn text(count: usize, example: &str) -> String {
        format!("llmenv: batch-test {count} items failed, first: {example}. Fix: none.")
    }

    #[test]
    fn many_failures_make_one_notice_with_the_count_and_the_first_example() {
        crate::agent_notice::forget_containing("batch-test");
        {
            let mut batch = Batch::new(text);
            batch.add("item a: denied with a long cause", "item a");
            batch.add("item b: denied", "item b");
            batch.add("item c: full", "item c");
        }
        let notices = crate::agent_notice::current().unwrap_or_default();
        let ours: Vec<&str> = notices
            .lines()
            .filter(|l| l.contains("batch-test"))
            .collect();
        assert_eq!(ours.len(), 1, "{notices}");
        assert!(ours[0].contains("3 items failed"), "{}", ours[0]);
        assert!(ours[0].contains("first: item a."), "{}", ours[0]);
        // The cause and the other items stay in the log, not in the spooled notice.
        assert!(!ours[0].contains("long cause"), "{}", ours[0]);
        assert!(!ours[0].contains("item b"), "{}", ours[0]);
    }

    /// An early return still reports the failures counted before it.
    #[test]
    fn an_early_return_still_records_the_notice() {
        crate::agent_notice::forget_containing("batch-early");
        fn pass() -> Result<(), String> {
            let mut batch = Batch::new(|count, example| {
                format!("llmenv: batch-early {count} {example}. Fix: none.")
            });
            batch.add("first failed", "one");
            Err("stop".to_string())?;
            batch.add("never reached", "two");
            Ok(())
        }
        assert!(pass().is_err());
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(notices.contains("batch-early 1 one"), "{notices}");
    }

    #[test]
    fn a_batch_with_no_failure_records_nothing() {
        crate::agent_notice::forget_containing("batch-empty");
        drop(Batch::new(|count, example| {
            format!("llmenv: batch-empty {count} {example}. Fix: none.")
        }));
        let notices = crate::agent_notice::current().unwrap_or_default();
        assert!(!notices.contains("batch-empty"), "{notices}");
    }
}
