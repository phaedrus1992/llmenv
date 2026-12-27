//! The age limit of the queue. It needs no config and no memory server, so it also runs when
//! transcripts are off or no sender can start.

use std::path::Path;
use std::time::{Duration, SystemTime};

use super::append::lock_folder;
use super::cursor;
use super::{CURSOR_EXTENSION, QUEUE_EXTENSION, folder};

/// An unsent event is kept this long.
pub(crate) const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// Delete each queue file with no new line for [`KEEP`], each position with no queue file, and
/// each old notice marker.
pub(crate) fn run(state_dir: &Path) {
    for path in entries(&folder(state_dir)) {
        let extension = path.extension().and_then(|x| x.to_str());
        let orphan =
            extension == Some(CURSOR_EXTENSION) && !path.with_extension(QUEUE_EXTENSION).exists();
        let old = extension == Some(QUEUE_EXTENSION) && is_old(&path);
        if !orphan && !old {
            continue;
        }
        let Ok(_lock) = lock_folder(state_dir, LOCK_WAIT) else {
            return;
        };
        // A hook can append between the first check and the lock.
        if old && is_old(&path) {
            remove(&path);
        } else if orphan && !path.with_extension(QUEUE_EXTENSION).exists() {
            delete(&path);
        }
    }
    for path in entries(state_dir) {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let ours = name.starts_with("transcript-queue-") || name.starts_with("spool-unwritable-");
        if ours && name.ends_with(".notice") && is_old(&path) {
            delete(&path);
        }
    }
}

/// The queue file first, then its position: a position with no file is ignored.
pub(crate) fn remove(queue: &Path) {
    delete(queue);
    delete(&cursor::path_of(queue));
}

fn delete(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::error!("cannot delete {}: {e}", path.display());
    }
}

fn entries(dir: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries.flatten().map(|e| e.path()).collect()
}

fn is_old(path: &Path) -> bool {
    let written = std::fs::symlink_metadata(path).and_then(|m| m.modified());
    written.is_ok_and(|at| {
        SystemTime::now()
            .duration_since(at)
            .is_ok_and(|age| age > KEEP)
    })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    #[test]
    fn old_files_and_orphan_positions_are_deleted_and_new_ones_stay() {
        let state = tempfile::tempdir().unwrap();
        let dir = folder(state.path());
        std::fs::create_dir_all(&dir).unwrap();
        let marker = state.path().join("transcript-queue-full-x.notice");
        let files = ["old-k.jsonl", "old-k.pos", "new-k.jsonl", "gone-k.pos"].map(|n| dir.join(n));
        let long_ago = SystemTime::now() - KEEP - Duration::from_secs(60);
        for path in files.iter().chain([&marker]) {
            std::fs::write(path, "x").unwrap();
        }
        for path in [&files[0], &marker] {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(long_ago).unwrap();
        }
        run(state.path());
        let left: Vec<bool> = files.iter().map(|p| p.exists()).collect();
        assert_eq!(left, [false, false, true, false]);
        assert!(!marker.exists());
    }
}
