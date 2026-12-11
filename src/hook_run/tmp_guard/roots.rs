//! The path roots that the tmp guard denies a write under.

/// The path roots that nothing cleans. A macOS `/tmp` is a link into `/private/tmp`, and
/// `/var/folders` holds the per-user temp folder of macOS. `/var/tmp` and `/dev/shm` are cleaned
/// less often than `/tmp`, or not at all.
const TMP_ROOTS: [&[&str]; 7] = [
    &["tmp"],
    &["private", "tmp"],
    &["var", "folders"],
    &["private", "var", "folders"],
    &["var", "tmp"],
    &["private", "var", "tmp"],
    &["dev", "shm"],
];

/// Whether `path` is under a temp root. The check is on the text of the path, with `.` and `..`
/// resolved, and it ignores the case of a name, because a macOS volume ignores it.
pub(super) fn is_tmp_path(path: &str) -> bool {
    if !path.starts_with('/') {
        return false;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    TMP_ROOTS.iter().any(|root| {
        parts.len() >= root.len()
            && parts
                .iter()
                .zip(root.iter())
                .all(|(part, name)| part.eq_ignore_ascii_case(name))
    })
}
