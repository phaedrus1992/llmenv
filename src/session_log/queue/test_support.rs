//! Helpers that more than one test module of the queue uses.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

/// Set the permission bits of a file or a folder.
pub(super) fn mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits))
        .expect("set the permission bits");
}
