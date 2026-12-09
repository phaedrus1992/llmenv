//! Reads every task file in the store. The strict and the lenient listings share this read, so a
//! file that cannot be read is handled the same way on both paths.

use super::{Task, tasks_dir};
use anyhow::Context as _;
use std::path::Path;

/// What [`read_tasks`] does with a task file or directory entry that cannot be read.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UnreadablePolicy {
    /// Log the file and leave it out of the listing.
    Skip,
    /// Fail the whole listing.
    Fail,
}

/// The tasks of a read, with the count of the files that a lenient read left out.
pub struct ReadTasks {
    pub tasks: Vec<Task>,
    /// Files and directory entries that a lenient read skipped.
    skipped: usize,
    /// The first skipped item, with its cause, so a person can start the repair (#3883). It is
    /// `Some` exactly when `skipped` is above 0, and only `skip` sets either.
    first_problem: Option<String>,
}

impl ReadTasks {
    /// The count of the skipped items and the first problem, or `None` when nothing was skipped.
    pub fn skipped(&self) -> Option<(usize, &str)> {
        self.first_problem
            .as_deref()
            .map(|first| (self.skipped, first))
    }

    fn skip(&mut self, problem: String) {
        self.skipped += 1;
        self.first_problem.get_or_insert(problem);
    }
}

pub(super) fn read_tasks(state_dir: &Path, policy: UnreadablePolicy) -> anyhow::Result<Vec<Task>> {
    read_tasks_counted(state_dir, policy).map(|read| read.tasks)
}

/// The lenient read: a read error on the tasks directory is an error, a missing directory is no
/// tasks, and a corrupt task file is logged, noticed, and skipped (#1112). It counts the skipped files. A person at
/// a terminal sees the count, because an agent notice reaches hook output only (#3883).
///
/// # Errors
/// Returns an error if the tasks directory exists but cannot be read.
pub fn try_list_tasks_counted(state_dir: &Path) -> anyhow::Result<ReadTasks> {
    read_tasks_counted(state_dir, UnreadablePolicy::Skip)
}

/// [`read_tasks`] with the count of the skipped files. A strict read never skips, so its count is
/// 0.
fn read_tasks_counted(state_dir: &Path, policy: UnreadablePolicy) -> anyhow::Result<ReadTasks> {
    super::StrictTasks::count_read();
    let dir = tasks_dir(state_dir);
    let mut read = ReadTasks {
        tasks: Vec::new(),
        skipped: 0,
        first_problem: None,
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(read),
        Err(e) => {
            return Err(
                anyhow::Error::new(e).context(format!("reading tasks dir {}", dir.display()))
            );
        }
    };
    // One notice for the read, not one for each file that is skipped (#4226).
    let mut failures = llmenv_util::agent_notice::Batch::new(skipped_notice);
    // A fixed order, so the first problem is the same on every run.
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_key(|e| e.as_ref().ok().map(std::fs::DirEntry::path));
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) if policy == UnreadablePolicy::Fail => {
                return Err(anyhow::Error::new(e)
                    .context(format!("reading an entry of tasks dir {}", dir.display())));
            }
            Err(e) => {
                read.skip(skip_entry(&dir, &e, &mut failures));
                continue;
            }
        };
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        match read_task_file(&path) {
            Ok(task) => read.tasks.push(task),
            // Distinguish a genuine read failure (e.g. permission denied on this
            // one file) from corrupt JSON content: the former is an `io::Error`
            // (from `read_to_string`), the latter a `serde_json::Error` — the
            // wrong diagnosis sends someone chasing data corruption for what's
            // actually a permissions problem (#1112).
            Err(e) if e.downcast_ref::<std::io::Error>().is_some() => {
                if policy == UnreadablePolicy::Fail {
                    return Err(e.context(format!("reading task file {}", path.display())));
                }
                read.skip(skip_unreadable_file(&path, &e, &mut failures));
            }
            // The message names the file, so no more context is added.
            Err(e) if policy == UnreadablePolicy::Fail => return Err(e),
            Err(e) => read.skip(skip_task_file(&path, &e, &mut failures)),
        }
    }
    Ok(read)
}

/// The one notice for the entries of the tasks folder that a read skipped (#4226). The example is
/// a path, never an error chain: the log lists each entry with its cause (#3507).
fn skipped_notice(count: usize, example: &str) -> String {
    let (entries, are) = if count == 1 {
        ("entry", "is")
    } else {
        ("entries", "are")
    };
    format!(
        "llmenv skipped {count} {entries} of the tasks folder that cannot be read, so those tasks \
         {are} missing from task lists and resume. The first is {example}, and the llmenv log \
         lists each one. Fix: check the permissions of the folder and the files, or remove a file \
         that llmenv did not write."
    )
}

/// Count a directory entry that cannot be read. Returns the problem for the count.
fn skip_entry(
    dir: &Path,
    e: &std::io::Error,
    failures: &mut llmenv_util::agent_notice::Batch,
) -> String {
    failures.add(
        format!("skipping an unreadable entry in {}: {e}", dir.display()),
        format!("an entry in {}", dir.display()),
    );
    format!("an unreadable entry in {}: {e}", dir.display())
}

/// Count a task file that cannot be read from disk. Returns the problem for the count.
fn skip_unreadable_file(
    path: &Path,
    e: &anyhow::Error,
    failures: &mut llmenv_util::agent_notice::Batch,
) -> String {
    // A refused read (a FIFO, a file past the cap, or not UTF-8) is not a permission problem, so
    // the class in the example differs (#1112).
    let class = if matches!(
        e.downcast_ref::<std::io::Error>(),
        Some(io) if io.kind() == std::io::ErrorKind::InvalidData
    ) {
        "a file that is not a task file"
    } else {
        "a file that cannot be opened"
    };
    failures.add(
        format!(
            "skipping the unreadable task file {}: {}",
            path.display(),
            llmenv_util::strip_unsafe_chars(&format!("{e:#}"))
        ),
        format!("{} ({class})", path.display()),
    );
    format!("{}: {e}", path.display())
}

/// Count a task file that read but did not parse or validate. Returns the problem for the count.
fn skip_task_file(
    path: &Path,
    e: &anyhow::Error,
    failures: &mut llmenv_util::agent_notice::Batch,
) -> String {
    // The full chain names the cause, such as an unreadable created_at and its fix.
    let cause = llmenv_util::strip_unsafe_chars(&format!("{e:#}"));
    failures.add(
        format!("skipping the task file {}: {cause}", path.display()),
        format!("{} (a file that is not valid task JSON)", path.display()),
    );
    format!("{}: {cause}", path.display())
}

/// Heal the `created_at` and `updated_at` of a task that was read from `path`. A value that is not
/// RFC 3339 reads as the time of the file, with one notice, and the next write of the task saves
/// it. Each reader of a task file calls this, so every reader agrees on the value (#3882, #3910).
pub(crate) fn heal_task_times(task: &mut Task, path: &Path) {
    let record = format!("task '{}'", task.slug);
    llmenv_util::time::heal_stored_field(&mut task.created_at, "created_at", &record, path);
    llmenv_util::time::heal_stored_field(&mut task.updated_at, "updated_at", &record, path);
}

/// Read one task file, then heal its `created_at` and `updated_at`. The queue sorts on the first,
/// and the current-task pick uses the second, so a value that does not parse must not win or lose
/// with no cue (#3856, #3882, #3910).
fn read_task_file(path: &Path) -> anyhow::Result<Task> {
    let content = crate::session::read_state_text(path).map_err(anyhow::Error::from)?;
    let mut task: Task = serde_json::from_str(&content).with_context(|| {
        format!(
            "task file {} is not valid task JSON. Fix: repair or delete the file.",
            path.display()
        )
    })?;
    heal_task_times(&mut task, path);
    Ok(task)
}

#[cfg(test)]
#[expect(
    clippy::expect_used,
    reason = "a test fails loudly when its fixture is wrong"
)]
mod tests {
    use super::{UnreadablePolicy, read_tasks, try_list_tasks_counted};

    /// Every part is in the notices of this process, and the notices name a fix.
    fn assert_noticed(parts: &[&str]) {
        let notices = llmenv_util::agent_notice::current().unwrap_or_default();
        for part in parts.iter().chain(&["Fix:"]) {
            assert!(notices.contains(part), "{part:?} is missing from {notices}");
        }
    }
    use crate::tasks_dir;
    use proptest::prelude::*;
    use std::path::Path;
    use tempfile::TempDir;

    const VALID_AT: &str = "2026-01-01T00:00:00Z";

    fn write_task(state_dir: &Path, slug: &str, created_at: &str) -> std::path::PathBuf {
        write_task_at(state_dir, slug, created_at, VALID_AT)
    }

    fn write_task_at(
        state_dir: &Path,
        slug: &str,
        created_at: &str,
        updated_at: &str,
    ) -> std::path::PathBuf {
        let dir = tasks_dir(state_dir);
        std::fs::create_dir_all(&dir).expect("test");
        let body = serde_json::json!({
            "slug": slug,
            "title": slug,
            "created_at": created_at,
            "updated_at": updated_at,
        });
        let path = dir.join(format!("{slug}.json"));
        std::fs::write(&path, body.to_string()).expect("test");
        path
    }

    /// A reader takes the file time for a bad value, so the strict and the lenient read both keep
    /// the task (#3910).
    #[test]
    fn every_read_keeps_a_task_with_an_unreadable_created_at_and_heals_it() {
        let dir = TempDir::new().expect("test");
        write_task(dir.path(), "heal-created", "yesterday");
        write_task(dir.path(), "good", VALID_AT);
        for policy in [UnreadablePolicy::Fail, UnreadablePolicy::Skip] {
            let tasks = read_tasks(dir.path(), policy).expect("the read keeps the task");
            assert_eq!(tasks.len(), 2);
            let healed = tasks
                .iter()
                .find(|t| t.slug == "heal-created")
                .expect("kept");
            assert!(llmenv_util::time::validate_stored(&healed.created_at).is_ok());
            assert_ne!(healed.created_at, "yesterday");
        }
    }

    /// A read does not write: the bad value stays in the file until the next save (#3910).
    #[test]
    fn a_read_heals_in_memory_and_leaves_the_file_as_it_is() {
        let dir = TempDir::new().expect("test");
        let path = write_task(dir.path(), "heal-no-write", "yesterday");
        let before = std::fs::read_to_string(&path).expect("test");
        read_tasks(dir.path(), UnreadablePolicy::Fail).expect("read");
        assert_eq!(std::fs::read_to_string(&path).expect("test"), before);
    }

    #[test]
    fn a_strict_read_accepts_a_valid_created_at() {
        let dir = TempDir::new().expect("test");
        write_task(dir.path(), "good", "2026-01-01T00:00:00Z");
        let tasks = read_tasks(dir.path(), UnreadablePolicy::Fail).expect("valid read");
        assert_eq!(tasks.len(), 1);
    }

    #[test]
    fn a_read_notices_the_healed_created_at_with_the_file_the_value_and_the_new_value() {
        let dir = TempDir::new().expect("test");
        let path = write_task(dir.path(), "store-read-3856", "yesterday");
        let tasks = read_tasks(dir.path(), UnreadablePolicy::Skip).expect("lenient read");
        assert_noticed(&[
            "store-read-3856",
            "created_at",
            "\"yesterday\"",
            &path.display().to_string(),
            &tasks[0].created_at,
        ]);
    }

    #[test]
    fn the_counted_read_counts_each_skipped_file_and_keeps_the_first_cause() {
        let dir = TempDir::new().expect("test");
        write_task(dir.path(), "good", VALID_AT);
        let first = tasks_dir(dir.path()).join("first-bad.json");
        std::fs::write(&first, "{ not json").expect("test");
        std::fs::write(tasks_dir(dir.path()).join("junk.json"), "{ not json").expect("test");

        let read = try_list_tasks_counted(dir.path()).expect("lenient read");
        assert_eq!(read.tasks.len(), 1);
        assert_eq!(read.skipped, 2);
        let problem = read.first_problem.expect("a first problem");
        assert!(problem.contains(&first.display().to_string()), "{problem}");
    }

    /// #4226: several task files that cannot be read give one notice with the count. The log
    /// keeps each file, and the notice holds no error text.
    #[test]
    fn several_skipped_task_files_give_one_notice_with_the_count() {
        let dir = TempDir::new().expect("test");
        std::fs::create_dir_all(tasks_dir(dir.path())).expect("test");
        for n in 0..4 {
            let file = tasks_dir(dir.path()).join(format!("job-4226-{n}.json"));
            std::fs::write(file, "{ not json cause-4226").expect("test");
        }
        let read = try_list_tasks_counted(dir.path()).expect("lenient read");
        assert_eq!(read.skipped, 4);
        let notices = llmenv_util::agent_notice::current().unwrap_or_default();
        let ours: Vec<&str> = notices
            .lines()
            .filter(|line| line.contains("job-4226-"))
            .collect();
        assert_eq!(ours.len(), 1, "{notices}");
        assert!(ours[0].contains("skipped 4 entries"), "{}", ours[0]);
        assert!(ours[0].contains("Fix:"), "{}", ours[0]);
        assert!(
            !ours[0].contains("cause-4226"),
            "no error text: {}",
            ours[0]
        );
    }

    #[test]
    fn the_counted_read_of_a_clean_store_skips_nothing() {
        let dir = TempDir::new().expect("test");
        write_task(dir.path(), "good", VALID_AT);
        let read = try_list_tasks_counted(dir.path()).expect("read");
        assert_eq!((read.tasks.len(), read.skipped), (1, 0));
        assert!(read.first_problem.is_none());
    }

    #[test]
    fn a_read_heals_an_unreadable_updated_at_and_notices_it() {
        let dir = TempDir::new().expect("test");
        write_task_at(dir.path(), "store-read-3882", VALID_AT, "later");
        let tasks = read_tasks(dir.path(), UnreadablePolicy::Fail).expect("read");
        assert_eq!(tasks[0].created_at, VALID_AT);
        assert!(llmenv_util::time::validate_stored(&tasks[0].updated_at).is_ok());
        assert_noticed(&["store-read-3882", "updated_at", "\"later\""]);
    }

    fn created_at_text() -> impl Strategy<Value = String> {
        prop_oneof![
            (0i64..4_000_000_000).prop_map(|s| {
                jiff::Timestamp::from_second(s)
                    .expect("in range")
                    .to_string()
            }),
            "\\PC{0,30}",
        ]
    }

    proptest! {
        // A read always keeps the task, and the value it returns is RFC 3339 and not in the
        // future. A value that was already good stays as it is (#3856, #3882, #3910).
        #[test]
        fn a_read_always_returns_a_readable_time_and_keeps_a_good_one(
            created_at in created_at_text(),
            updated_at in created_at_text(),
        ) {
            let dir = TempDir::new().expect("test");
            write_task_at(dir.path(), "p", &created_at, &updated_at);
            let tasks = read_tasks(dir.path(), UnreadablePolicy::Fail).expect("read");
            prop_assert_eq!(tasks.len(), 1);
            for (read, stored) in [(&tasks[0].created_at, &created_at), (&tasks[0].updated_at, &updated_at)] {
                prop_assert!(llmenv_util::time::validate_stored(read).is_ok());
                let past = stored
                    .parse::<jiff::Timestamp>()
                    .is_ok_and(|ts| ts <= jiff::Timestamp::now());
                if past {
                    prop_assert_eq!(read, stored);
                }
            }
        }

        // Every `.json` file is kept or skipped, so the two counts add up, and the first problem
        // exists exactly when a file was skipped (#3883).
        #[test]
        fn the_counted_read_keeps_or_skips_every_file(kinds in proptest::collection::vec(0u8..4, 0..8)) {
            let dir = TempDir::new().expect("test");
            for (i, kind) in kinds.iter().enumerate() {
                let slug = format!("t{i}");
                match kind {
                    0 => { write_task(dir.path(), &slug, VALID_AT); }
                    1 => { write_task(dir.path(), &slug, "bad"); }
                    2 => { write_task_at(dir.path(), &slug, VALID_AT, "bad"); }
                    _ => {
                        std::fs::create_dir_all(tasks_dir(dir.path())).expect("test");
                        std::fs::write(tasks_dir(dir.path()).join(format!("{slug}.json")), "{ x")
                            .expect("test");
                    }
                }
            }
            let read = try_list_tasks_counted(dir.path()).expect("lenient read");
            let kept = kinds.iter().filter(|k| **k != 3).count();
            prop_assert_eq!(read.tasks.len(), kept);
            prop_assert_eq!(read.tasks.len() + read.skipped, kinds.len());
            prop_assert_eq!(read.first_problem.is_none(), read.skipped == 0);
            prop_assert_eq!(read.skipped, kinds.iter().filter(|k| **k == 3).count());
            let strict = read_tasks(dir.path(), UnreadablePolicy::Fail);
            prop_assert_eq!(strict.is_ok(), read.skipped == 0);
        }
    }
}
