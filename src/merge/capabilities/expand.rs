//! Values that are expanded one time, at merge.

use crate::config::CodebaseMemory;

/// Expand a leading `~` in a `codebase_memory` `index_path` once, at merge time.
///
/// A raw `~` reaches the indexer and the server as a relative directory name,
/// so every consumer needs the expanded form (#2651).
pub(super) fn expand_codebase_memory(cm: &CodebaseMemory) -> anyhow::Result<CodebaseMemory> {
    let mut out = cm.clone();
    out.expand_index_path()?;
    Ok(out)
}
