//! The backup files that `memory prune` and `memory consolidate` write before they change the
//! memory store. `memory consolidate --restore` reads them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::memory::recall_json::RecallRecord;

/// The folder of the backup files, in the state folder.
const DIR: &str = "memory-backups";
/// The version of the file format that this llmenv reads and writes.
const VERSION: u32 = 1;
/// The longest part of a topic name in a file name.
const LABEL_MAX: usize = 80;

/// The records of a chunk, and the summary that replaces them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Merge {
    pub ids: Vec<String>,
    pub summary: String,
    /// The id of the stored summary. It is absent until icm confirms the merge.
    #[serde(default)]
    pub summary_id: Option<String>,
}

/// The content of one backup file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Backup {
    version: u32,
    /// The address of the memory server that held the records, without credentials. The scope
    /// picks the server, so a restore from another folder can reach another one.
    #[serde(default)]
    pub server: Option<String>,
    pub records: Vec<RecallRecord>,
    /// The planned merges. Empty for a prune, which replaces nothing.
    #[serde(default)]
    pub merges: Vec<Merge>,
}

impl Backup {
    pub(crate) fn new(server: String, records: Vec<RecallRecord>, merges: Vec<Merge>) -> Self {
        Self {
            version: VERSION,
            server: Some(server),
            records,
            merges,
        }
    }

    /// Write the backup to a new owner-only file, and give its path. `label` names the topic or
    /// the command in the file name.
    ///
    /// # Errors
    /// The folder or the file cannot be written.
    pub(crate) fn write(&self, state_dir: &Path, label: &str) -> anyhow::Result<PathBuf> {
        let dir = state_dir.join(DIR);
        // Two shells can prune at the same moment, and a second file must not replace the first.
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let unique = (std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let path = dir.join(file_name(label, jiff::Timestamp::now(), unique));
        crate::paths::create_dir_owner_only(&dir)
            .map_err(anyhow::Error::new)
            .and_then(|()| self.save(&path))
            .with_context(|| {
                format!(
                    "cannot write the memory backup {}. Nothing was changed. Fix: make the folder \
                     writable, then run the command again",
                    path.display()
                )
            })?;
        Ok(path)
    }

    /// Write the backup to `path`, and replace the file when it exists.
    ///
    /// # Errors
    /// The file cannot be written.
    pub(crate) fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = serde_json::to_vec_pretty(self)?;
        crate::paths::write_owner_only_atomic(path, &text)?;
        Ok(())
    }

    /// Read a backup file.
    ///
    /// # Errors
    /// The file cannot be read, or it is not a backup of a version that this llmenv knows.
    pub(crate) fn read(path: &Path) -> anyhow::Result<Self> {
        let bytes = crate::paths::bounded::large_bytes_io(path)
            .with_context(|| format!("cannot read the memory backup {}", path.display()))?;
        let backup: Self = serde_json::from_slice(&bytes).with_context(|| {
            format!(
                "{} is not a memory backup. Give a file from the {DIR} folder",
                path.display()
            )
        })?;
        anyhow::ensure!(
            backup.version == VERSION,
            "{} has the backup version {}, but this llmenv reads version {VERSION}. Fix: use the \
             llmenv version that wrote it",
            path.display(),
            backup.version
        );
        Ok(backup)
    }
}

/// The command that brings the records of the backup file `path` back.
pub(crate) fn restore_command(path: &Path) -> String {
    let quoted = path.display().to_string().replace('\'', r"'\''");
    format!("llmenv memory consolidate --restore '{quoted}'")
}

fn file_name(label: &str, now: jiff::Timestamp, (process, count): (u32, u32)) -> String {
    let label: String = label
        .chars()
        .take(LABEL_MAX)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{label}-{}-{process}-{count}.json",
        now.strftime("%Y%m%dT%H%M%S%3fZ")
    )
}

/// The number of backup files and their total size in bytes.
///
/// # Errors
/// The folder exists and cannot be read.
pub(crate) fn usage(state_dir: &Path) -> std::io::Result<(usize, u64)> {
    let entries = match std::fs::read_dir(state_dir.join(DIR)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((0, 0)),
        Err(e) => return Err(e),
    };
    let mut total = (0usize, 0u64);
    for entry in entries {
        let meta = entry?.metadata()?;
        if meta.is_file() {
            total = (total.0 + 1, total.1.saturating_add(meta.len()));
        }
    }
    Ok(total)
}

/// The line that `llmenv clean` prints about the backup files, or `None` without any.
pub(crate) fn usage_line(state_dir: &Path) -> Option<String> {
    let dir = state_dir.join(DIR);
    match usage(state_dir) {
        Ok((0, _)) => None,
        Ok((files, bytes)) => Some(format!(
            "memory backups: {files} file(s), {:.1} MiB in {}. llmenv never removes them; delete \
             the ones that you do not need.",
            bytes as f64 / 1_048_576.0,
            dir.display()
        )),
        Err(e) => Some(format!(
            "memory backups: cannot read {}: {e}. Fix: check the permissions of the folder.",
            dir.display()
        )),
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn backup() -> Backup {
        let record = RecallRecord {
            id: "a".into(),
            topic: "t".into(),
            summary: "s".into(),
            importance: "low".into(),
            weight: Some(0.05),
            created_at: Some("2026-10-15T21:25:15Z".into()),
            raw_excerpt: Some("raw".into()),
            ..RecallRecord::default()
        };
        Backup::new(
            "http://icm/".into(),
            vec![record],
            vec![Merge {
                ids: vec!["a".into()],
                summary: "m".into(),
                summary_id: Some("s".into()),
            }],
        )
    }

    #[test]
    fn a_backup_reads_back_as_written_and_only_the_owner_can_read_it() {
        let state = tempfile::tempdir().unwrap();
        let path = backup().write(state.path(), "llmenv-tag:home/x").unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("llmenv-tag_home_x-2"), "{name}");
        assert_eq!(Backup::read(&path).unwrap(), backup());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "{mode:o}");
        }
    }

    fn arb_record() -> impl Strategy<Value = RecallRecord> {
        (
            "[a-zA-Z0-9]{1,12}",
            "(?s).{0,12}",
            "(?s).{0,40}",
            "[a-z]{0,8}",
            prop::collection::vec("(?s).{0,8}", 0..3),
            prop::option::of("(?s).{0,40}"),
            prop::option::of(any::<u64>()),
        )
            .prop_map(
                |(id, topic, summary, importance, keywords, raw_excerpt, bytes)| RecallRecord {
                    id,
                    topic,
                    summary,
                    importance,
                    keywords,
                    raw_excerpt,
                    raw_excerpt_bytes: bytes,
                    ..RecallRecord::default()
                },
            )
    }

    proptest! {
        // The backup is the only copy of a deleted record, so each field must read back.
        #[test]
        fn any_backup_reads_back_as_written(
            records in prop::collection::vec(arb_record(), 0..5),
            merges in prop::collection::vec(
                (
                    prop::collection::vec("[A-Z0-9]{1,6}", 0..4),
                    "(?s).{0,40}",
                    prop::option::of("[A-Z0-9]{1,6}"),
                ),
                0..3,
            ),
            label in "(?s).{0,100}",
        ) {
            let merges = merges
                .into_iter()
                .map(|(ids, summary, summary_id)| Merge { ids, summary, summary_id })
                .collect();
            let backup = Backup::new("http://icm/".into(), records, merges);
            let state = tempfile::tempdir().unwrap();
            let path = backup.write(state.path(), &label).unwrap();
            let dir = state.path().join(DIR);
            prop_assert_eq!(path.parent(), Some(dir.as_path()));
            prop_assert_eq!(Backup::read(&path).unwrap(), backup);
        }
    }

    #[test]
    fn a_backup_that_cannot_be_written_says_that_nothing_changed() {
        let state = tempfile::tempdir().unwrap();
        std::fs::write(state.path().join(DIR), "a file, not a folder").unwrap();
        let err = format!("{:#}", backup().write(state.path(), "t").unwrap_err());
        assert!(err.contains("Nothing was changed"), "{err}");
    }

    #[test]
    fn another_file_or_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        assert!(Backup::read(&path).is_err());
        std::fs::write(&path, "[]").unwrap();
        let err = format!("{:#}", Backup::read(&path).unwrap_err());
        assert!(err.contains("is not a memory backup"), "{err}");
        std::fs::write(&path, r#"{"version":2,"records":[]}"#).unwrap();
        let err = format!("{:#}", Backup::read(&path).unwrap_err());
        assert!(err.contains("backup version 2"), "{err}");
    }

    #[test]
    fn the_usage_line_counts_the_files() {
        let state = tempfile::tempdir().unwrap();
        assert_eq!(usage_line(state.path()), None);
        backup().write(state.path(), "one").unwrap();
        backup().write(state.path(), "two").unwrap();
        let line = usage_line(state.path()).unwrap();
        assert!(
            line.starts_with("memory backups: 2 file(s), 0.0 MiB"),
            "{line}"
        );
    }
}
