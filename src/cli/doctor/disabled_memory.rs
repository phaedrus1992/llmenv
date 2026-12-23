//! The doctor check for memory that a disabled bundle supplied.

use crate::config::{Capabilities, Config};
use std::path::Path;

/// Returns the bundles that declare `features.memory` but that the active
/// scopes suppress via `disable_bundles`, when nothing else supplies a backend.
///
/// Every other memory check builds from the post-disable firing set, so the
/// entry is already gone before doctor looks: memory works in `~/` and silently
/// stops inside the project, with a green doctor (#1131).
pub(super) fn memory_orphaned_by_disable_bundles(
    config: &Config,
    config_dir: &Path,
    active: &crate::scope::ActiveScopes,
    bundle_caps: &Capabilities,
) -> Vec<String> {
    // Tag-active, not merely present (#1140): a `features.memory` entry gated
    // on a `when` tag that isn't active right now supplies nothing, so its
    // mere existence must not mask the disabled bundle actually being the
    // only supplier the active scope has.
    if declares_active_memory(config.features.as_ref(), active)
        || declares_active_memory(bundle_caps.features.as_ref(), active)
    {
        return Vec::new();
    }
    crate::hook_run::suppressed_memory_bundles(config, config_dir, active)
}

/// Whether `features` names a memory backend whose `when` tags are all active (#1140).
fn declares_active_memory(
    features: Option<&crate::config::Features>,
    active: &crate::scope::ActiveScopes,
) -> bool {
    let Some(f) = features else {
        return false;
    };
    f.memory
        .iter()
        .any(|m| crate::mcp::resolve::memory_is_tag_active(m, &active.tags))
}
