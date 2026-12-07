//! The newest mtime under a cache folder, for the cache GC age check.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context as _;

use super::{Heal, skip_vanished};

/// Which timestamp judges the age of a file under a GC candidate.
///
/// On a platform without a status-change time in `std`, `MtimeOrCtime` reads as `MtimeOnly`.
///
/// `MtimeOnly` trusts the modification time alone. A tree unpacked with its old mtimes kept
/// (`tar -x`, `cp -p`) then looks old at once. `MtimeOrCtime` also counts the status-change time,
/// which an unpack sets to now, so the tree reads as used (#3195). Production code builds its
/// rule with `AgeRule::new`, which picks `MtimeOrCtime`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgeSource {
    /// Tests age a tree with `set_modified`, which cannot move the change time back, so only they
    /// can name this rule: a release build has no such variant (#3432).
    #[cfg(any(test, feature = "test-support"))]
    MtimeOnly,
    MtimeOrCtime,
}

/// The newest file mtime under `p`, as the `state/tmp` sweep judges age: a folder mtime changes
/// when a child is removed, so a partial delete would reset the age (#3184). On failure, the
/// error is logged with its path, `p` is recorded in `failed`, and `None` is returned, so one
/// unreadable folder does not stop the rest of the pass (#2859). An entry that another process
/// removes during the walk is gone, not a failure, so it is not recorded (#3423).
pub(crate) fn newest_file_mtime_or_record(
    p: &Path,
    source: AgeSource,
    heal: Heal,
    record: impl FnOnce(PathBuf, String),
) -> Option<SystemTime> {
    match newest_file_mtime(p, source, heal) {
        Ok(m) => Some(m),
        Err(e) if super::is_vanished(&e) && super::is_gone(p) => {
            tracing::debug!(path = %p.display(), "cache gc: entry removed during the walk");
            None
        }
        Err(e) => {
            tracing::error!(
                "cache gc cannot scan the mtimes under {}, so it is kept: {e:#}. Fix: check \
                 the permissions of that folder, or remove it by hand.",
                p.display()
            );
            record(p.to_path_buf(), format!("{e:#}"));
            None
        }
    }
}

/// The newest mtimes under one folder: of any entry, and of entries that are not folders. Stamps
/// that are more than [`FAR_FUTURE`](crate::materialize::expiry) ahead of the clock are left out
/// and counted, so one file from the year 2096 cannot keep a tree alive (#4132).
struct Newest {
    any: SystemTime,
    non_dir: Option<SystemTime>,
    far_future: usize,
    first_far: Option<(PathBuf, std::time::Duration)>,
}

impl Newest {
    /// Count `stamp` of `path` for the tree, or leave it out when it is far in the future.
    fn see(&mut self, path: &Path, stamp: SystemTime, is_dir: bool) {
        if crate::materialize::expiry::is_far_future(stamp) {
            self.far_future += 1;
            self.first_far.get_or_insert_with(|| {
                let ahead = stamp
                    .duration_since(SystemTime::now())
                    .unwrap_or(std::time::Duration::ZERO);
                (path.to_path_buf(), ahead)
            });
            return;
        }
        self.any = self.any.max(stamp);
        if !is_dir {
            self.non_dir = Some(self.non_dir.map_or(stamp, |n| n.max(stamp)));
        }
    }
}

/// Newest age stamp of an entry under `dir` that is not a folder. A folder mtime changes when a
/// child is added or removed, so a partial delete or an unrelated tool would make an old tree look
/// fresh (#3184). A tree that holds no file falls back to its newest folder mtime.
///
/// The cost of `MtimeOnly`: a folder that only gains new empty folders does not look used, and a
/// tree unpacked with its old file mtimes kept looks old. `MtimeOrCtime` removes the second cost.
/// A chmod or chown also sets a new ctime, which only delays removal.
///
/// Under `MtimeOrCtime` a folder also counts its change time, so an unpacked tree of only folders
/// reads as used. A child add or remove already moves the folder mtime, so the change time adds no
/// new reset for a partial delete (#3184).
pub(crate) fn newest_file_mtime(
    dir: &Path,
    age: AgeSource,
    heal: Heal,
) -> anyhow::Result<SystemTime> {
    let newest = walk_from(dir, age, heal)?;
    if let Some((first, ahead)) = &newest.first_far {
        crate::materialize::expiry::report_far_future(dir, newest.far_future, first, *ahead);
    }
    Ok(newest.non_dir.unwrap_or(newest.any))
}

fn walk_from(dir: &Path, age: AgeSource, heal: Heal) -> anyhow::Result<Newest> {
    let meta = dir
        .metadata()
        .with_context(|| format!("stat {}", dir.display()))?;
    let root = file_stamp(&meta, age).with_context(|| format!("stat {}", dir.display()))?;
    // The root stamp starts the walk like any other, and a far-future one is left out, so the
    // verdict never rests on it alone (#4132).
    let mut newest = Newest {
        any: SystemTime::UNIX_EPOCH,
        non_dir: None,
        far_future: 0,
        first_far: None,
    };
    newest.see(dir, root, true);
    walk_mtime(dir, &mut newest, age, heal)?;
    Ok(newest)
}

/// A child that another tool removes during the walk is skipped, not an error (#2835).
///
/// With [`Heal::Fix`], a folder that llmenv owns and cannot read or search is healed before it is
/// listed (#4200). With [`Heal::Report`], it is reported and its mode stays (#4238). The
/// walk starts at a GC candidate under the cache or state root, so every folder it reaches is
/// llmenv's own, and a link is never descended or changed.
fn walk_mtime(dir: &Path, newest: &mut Newest, age: AgeSource, heal: Heal) -> anyhow::Result<()> {
    let Some(entries) = super::write_bits::read_dir_healing(dir, heal)
        .with_context(|| format!("reading {}", dir.display()))?
    else {
        return Ok(());
    };
    let mut healed_for_search = false;
    for entry in entries {
        let entry = entry.with_context(|| format!("reading entry under {}", dir.display()))?;
        let p = entry.path();
        // `DirEntry::metadata` does not follow a symlink, so one stat gives both the type and
        // the mtime. A symlink counts by its own mtime and is never descended, the same as the
        // other GC sweeps (#3076).
        let stat = match skip_vanished(entry.metadata()) {
            // A folder with the read bit and no search bit lists, and then every stat in it is
            // refused. It is healed once and the stat is tried again.
            Err(e)
                if heal == Heal::Fix
                    && e.kind() == std::io::ErrorKind::PermissionDenied
                    && !healed_for_search =>
            {
                healed_for_search = true;
                super::write_bits::heal_mode(dir)
                    .with_context(|| format!("stat {}: {e}; the heal failed", p.display()))?;
                skip_vanished(entry.metadata())
            }
            other => other,
        };
        let Some(meta) = stat.with_context(|| format!("stat {}", p.display()))? else {
            continue;
        };
        let stamp = file_stamp(&meta, age).with_context(|| format!("mtime {}", p.display()))?;
        newest.see(&p, stamp, meta.is_dir());
        if meta.is_dir() {
            walk_mtime(&p, newest, age, heal)?;
        }
    }
    Ok(())
}

/// The time that judges one entry that is not a folder, under `age`.
pub(crate) fn file_stamp(meta: &std::fs::Metadata, age: AgeSource) -> std::io::Result<SystemTime> {
    let modified = meta.modified()?;
    Ok(match age {
        #[cfg(any(test, feature = "test-support"))]
        AgeSource::MtimeOnly => modified,
        AgeSource::MtimeOrCtime => modified.max(change_time(meta)),
    })
}

/// [`file_stamp`] for a file that is judged without a tree around it, where no other file can
/// outvote a stamp that was set far into the future. A modification time more than the far-future
/// limit ahead of `now` is replaced by the change time, which the kernel sets from its own clock
/// when the stamp is set, so the file ages from the day it was stamped and does not stay for ever
/// (#4227). The mtime stays when there is no usable change time: the `MtimeOnly` rule, a platform
/// with no change time, or a change time that is far in the future too, as after a clock that was
/// set ahead and then corrected. A removal on a bad clock cannot be undone, so such a file is kept.
pub(crate) fn file_stamp_trusted(
    meta: &std::fs::Metadata,
    age: AgeSource,
    now: SystemTime,
) -> std::io::Result<SystemTime> {
    let modified = meta.modified()?;
    if matches!(age, AgeSource::MtimeOrCtime) && cfg!(unix) {
        return Ok(trusted_stamp(modified, change_time(meta), now));
    }
    file_stamp(meta, age)
}

/// The stamp that judges a file with the modification time `modified` and the change time
/// `changed` under `MtimeOrCtime`. A far-future `modified` gives way to a `changed` that is not
/// far in the future too.
fn trusted_stamp(modified: SystemTime, changed: SystemTime, now: SystemTime) -> SystemTime {
    use crate::materialize::expiry::is_far_future_at;
    if is_far_future_at(now, modified) && !is_far_future_at(now, changed) {
        changed
    } else {
        modified.max(changed)
    }
}

#[cfg(unix)]
fn change_time(meta: &std::fs::Metadata) -> SystemTime {
    use std::os::unix::fs::MetadataExt as _;
    ctime_to_system_time(meta.ctime(), meta.ctime_nsec())
}

/// The change time in `secs` and `nanos`, as the file system reports it.
///
/// The kernel sets the change time from its clock, so a pre-1970 value is not a real case. It
/// maps to the epoch, the oldest value, so it never keeps a tree alive by accident. A nanosecond
/// part outside one second is read as zero.
#[cfg(unix)]
fn ctime_to_system_time(secs: i64, nanos: i64) -> SystemTime {
    use crate::paths::dirfd::stat_time;
    stat_time(secs, nanos)
        .or_else(|| stat_time(secs, 0))
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Windows has no status-change time in `std`. The epoch is the oldest value, so the `max` in
/// `file_stamp` then gives the mtime.
#[cfg(not(unix))]
fn change_time(_meta: &std::fs::Metadata) -> SystemTime {
    SystemTime::UNIX_EPOCH
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::fs::File;
    use std::time::{Duration, UNIX_EPOCH};

    use proptest::prelude::*;

    use super::*;

    fn set(path: &Path, secs: u64) -> SystemTime {
        let when = UNIX_EPOCH + Duration::from_secs(secs);
        File::open(path).unwrap().set_modified(when).unwrap();
        when
    }

    // The documented cost of the rule (#3195): a new empty folder does not make an old tree new.
    #[test]
    fn a_fresh_empty_folder_in_a_tree_with_old_files_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        let old = set(&file, 1_000_000);
        std::fs::create_dir(dir.path().join("lock")).unwrap();
        assert_eq!(
            newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap(),
            old
        );
    }

    // An unpack keeps the old mtime, but the change time is now. The tree must read as used.
    #[test]
    fn an_unpacked_tree_with_old_mtimes_is_fresh_by_its_change_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        set(&file, 1_000_000);
        let got = newest_file_mtime(dir.path(), AgeSource::MtimeOrCtime, Heal::Fix).unwrap();
        assert!(
            got > SystemTime::now() - Duration::from_secs(60),
            "got {got:?}"
        );
    }

    // An unpack of a tree with only folders keeps the old folder mtimes, but the change time is now.
    #[test]
    fn an_unpacked_folder_only_tree_is_fresh_by_its_change_time() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("a");
        std::fs::create_dir(&sub).unwrap();
        let old = set(&sub, 1_000_000);
        set(dir.path(), 1_000_000);
        assert_eq!(
            newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap(),
            old
        );
        let got = newest_file_mtime(dir.path(), AgeSource::MtimeOrCtime, Heal::Fix).unwrap();
        assert!(
            got > SystemTime::now() - Duration::from_secs(60),
            "got {got:?}"
        );
    }

    // An entry listed by the gc and removed before its walk is gone, not a failure (#3423).
    #[test]
    fn an_entry_removed_before_its_walk_is_not_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("removed-after-listing");
        let mut recorded = Vec::new();
        let got = newest_file_mtime_or_record(
            &gone,
            AgeSource::MtimeOrCtime,
            Heal::Fix,
            |path, cause| {
                recorded.push((path, cause));
            },
        );
        assert_eq!(got, None);
        assert!(recorded.is_empty(), "{recorded:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_ctime_out_of_range_is_the_epoch() {
        assert_eq!(ctime_to_system_time(-1, 5), UNIX_EPOCH);
        assert_eq!(
            ctime_to_system_time(10, 999_999_999),
            UNIX_EPOCH + Duration::new(10, 999_999_999)
        );
        assert_eq!(
            ctime_to_system_time(10, 1_000_000_000),
            UNIX_EPOCH + Duration::from_secs(10)
        );
        assert_eq!(
            ctime_to_system_time(10, 2_000_000_000),
            UNIX_EPOCH + Duration::from_secs(10)
        );
    }

    proptest! {
        /// Any ctime maps to a time, never a panic (#3280). A negative ctime is the epoch, and a
        /// nanosecond part outside one second is read as zero.
        #[cfg(unix)]
        #[test]
        fn a_ctime_never_panics_and_maps_by_its_parts(
            // Mix the full range with values near the one-second edge, which a uniform i64 misses.
            secs in prop_oneof![any::<i64>(), -10i64..4_000_000_000],
            nanos in prop_oneof![any::<i64>(), -10i64..1_000_000_010, 999_999_990i64..1_000_000_010],
        ) {
            let got = ctime_to_system_time(secs, nanos);
            prop_assert!(got >= UNIX_EPOCH);
            if secs < 0 {
                prop_assert_eq!(got, UNIX_EPOCH);
            } else if (0..1_000_000_000).contains(&nanos) {
                prop_assert_eq!(i64::from(got.duration_since(UNIX_EPOCH).unwrap().subsec_nanos()), nanos);
                prop_assert_eq!(i64::try_from(got.duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap(), secs);
            } else {
                prop_assert_eq!(got, ctime_to_system_time(secs, 0));
            }
        }

        /// With any file in the tree, the answer is the newest file mtime, whatever the folder
        /// mtimes are. With no file, it is the newest folder mtime.
        #[test]
        fn the_newest_file_wins_over_every_folder(
            entries in proptest::collection::vec((0usize..3, any::<bool>(), 1u64..1_000_000), 0..8),
        ) {
            let dir = tempfile::tempdir().unwrap();
            let folders = [dir.path().to_path_buf(), dir.path().join("a"), dir.path().join("a/b")];
            std::fs::create_dir_all(&folders[2]).unwrap();
            let mut newest_file = None;
            for (i, (depth, is_file, secs)) in entries.iter().enumerate() {
                let path = folders[*depth].join(format!("e{i}"));
                if *is_file {
                    std::fs::write(&path, b"x").unwrap();
                    let when = set(&path, *secs);
                    newest_file = newest_file.max(Some(when));
                } else {
                    std::fs::create_dir(&path).unwrap();
                }
            }
            // Folder times are set last: creating a child changes its parent's mtime.
            let mut newest_folder = UNIX_EPOCH;
            for (i, folder) in folders.iter().rev().enumerate() {
                newest_folder = newest_folder.max(set(folder, 2_000_000 + i as u64));
            }
            for entry in std::fs::read_dir(&folders[0]).unwrap().chain(std::fs::read_dir(&folders[1]).unwrap()).chain(std::fs::read_dir(&folders[2]).unwrap()) {
                let path = entry.unwrap().path();
                if path.is_dir() && !folders.contains(&path) {
                    newest_folder = newest_folder.max(set(&path, 3_000_000));
                }
            }
            let got = newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap();
            prop_assert_eq!(got, newest_file.unwrap_or(newest_folder));
        }

        /// The change-time rule only adds to the mtime rule: it never reads a tree as older than
        /// the mtime-only rule does, whatever the mtimes are (#3195).
        #[test]
        fn the_change_time_rule_never_reads_a_tree_as_older(
            secs in proptest::collection::vec(1u64..1_000_000, 1..6),
        ) {
            let dir = tempfile::tempdir().unwrap();
            for (i, s) in secs.iter().enumerate() {
                let path = dir.path().join(format!("f{i}"));
                std::fs::write(&path, b"x").unwrap();
                set(&path, *s);
            }
            let only = newest_file_mtime(dir.path(), AgeSource::MtimeOnly, Heal::Fix).unwrap();
            let both = newest_file_mtime(dir.path(), AgeSource::MtimeOrCtime, Heal::Fix).unwrap();
            prop_assert!(both >= only, "ctime rule {both:?} is older than mtime rule {only:?}");
        }

        /// A symlink counts by its own mtime and is never descended. A target's mtime, and any file
        /// under a linked folder, never moves the result (#3076).
        #[test]
        fn a_symlink_counts_by_its_own_mtime_never_its_target(
            links in proptest::collection::vec((1u64..1_000_000, 1u64..2_000_000_000), 1..6),
        ) {
            let root = tempfile::tempdir().unwrap();
            let tree = root.path().join("tree");
            let outside = root.path().join("outside");
            std::fs::create_dir_all(&tree).unwrap();
            std::fs::create_dir_all(&outside).unwrap();
            let far = outside.join("far.txt");
            std::fs::write(&far, b"x").unwrap();
            set(&far, 2_000_000_000);
            let folder_link = tree.join("linked-folder");
            std::os::unix::fs::symlink(&outside, &folder_link).unwrap();
            let epoch = filetime::FileTime::from_unix_time(0, 0);
            filetime::set_symlink_file_times(&folder_link, epoch, epoch).unwrap();
            let mut expected = 0;
            for (i, (own, target)) in links.iter().enumerate() {
                let target_path = outside.join(format!("t{i}"));
                std::fs::write(&target_path, b"x").unwrap();
                set(&target_path, *target);
                let link = tree.join(format!("l{i}"));
                std::os::unix::fs::symlink(&target_path, &link).unwrap();
                let at = filetime::FileTime::from_unix_time(i64::try_from(*own).unwrap(), 0);
                filetime::set_symlink_file_times(&link, at, at).unwrap();
                expected = expected.max(*own);
            }

            let got = newest_file_mtime(&tree, AgeSource::MtimeOnly, Heal::Fix).unwrap();

            prop_assert_eq!(got, std::time::UNIX_EPOCH + std::time::Duration::from_secs(expected));
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod heal_tests;

#[cfg(test)]
mod trusted_stamp_props;

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod trusted_stamp_tests {
    use super::*;
    use std::time::Duration;

    const DAY: Duration = Duration::from_secs(86_400);

    fn at(now: SystemTime, ahead_days: u64) -> SystemTime {
        now + DAY * u32::try_from(ahead_days).unwrap_or(0)
    }

    /// #4227: a stamp years ahead gives way to the change time, which is the day it was set.
    #[test]
    fn a_far_future_mtime_gives_way_to_the_change_time() {
        let now = SystemTime::now();
        let changed = now - 3 * DAY;
        assert_eq!(trusted_stamp(at(now, 90), changed, now), changed);
    }

    /// After a clock that was set ahead and corrected, both stamps are far ahead. The file is
    /// kept, so a removal on a bad clock never happens.
    #[test]
    fn a_far_future_change_time_keeps_the_far_mtime() {
        let now = SystemTime::now();
        let (modified, changed) = (at(now, 90), at(now, 60));
        assert_eq!(trusted_stamp(modified, changed, now), modified);
    }

    /// A stamp a few days ahead is a small skew, and it is kept as the newest.
    #[test]
    fn a_near_future_mtime_is_kept() {
        let now = SystemTime::now();
        let modified = at(now, 5);
        assert_eq!(trusted_stamp(modified, now - DAY, now), modified);
    }

    #[test]
    fn a_past_mtime_with_a_newer_change_time_gives_the_change_time() {
        let now = SystemTime::now();
        assert_eq!(trusted_stamp(now - 9 * DAY, now - DAY, now), now - DAY);
    }

    #[test]
    fn the_mtime_only_rule_keeps_the_far_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        let far = SystemTime::now() + 60 * DAY;
        std::fs::File::open(&file)
            .unwrap()
            .set_modified(far)
            .unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        let stamp = file_stamp_trusted(&meta, AgeSource::MtimeOnly, SystemTime::now()).unwrap();
        assert!(stamp > SystemTime::now() + 50 * DAY);
    }

    /// On a real file: the far mtime gives way to the change time, which is now.
    #[cfg(unix)]
    #[test]
    fn a_real_file_with_a_far_mtime_ages_from_its_change_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f");
        std::fs::write(&file, b"x").unwrap();
        let now = SystemTime::now();
        std::fs::File::open(&file)
            .unwrap()
            .set_modified(now + 60 * DAY)
            .unwrap();
        let meta = std::fs::metadata(&file).unwrap();
        let stamp = file_stamp_trusted(&meta, AgeSource::MtimeOrCtime, now).unwrap();
        assert!(stamp <= now + Duration::from_secs(5));
    }
}
