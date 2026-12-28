//! The parts of the content hash that come from lists and maps of the capabilities.

use llmenv_config::PostMaterialize;
use sha2::{Digest as _, Sha256};

use super::update_len_prefixed;

/// Hash a per-engine YAML map (e.g. `capabilities.native_hooks`) into `h`.
/// Uses the same length-prefix encoding as `m.native` so the two are domain-
/// separated by the call order rather than a prefix byte.
pub(super) fn hash_native_capability_map(
    h: &mut Sha256,
    map: &std::collections::BTreeMap<String, serde_yaml::Value>,
) -> anyhow::Result<()> {
    h.update((map.len() as u64).to_le_bytes());
    for (key, value) in map {
        update_len_prefixed(h, key.as_bytes());
        let serialized = serde_yaml::to_string(value)
            .map_err(|e| anyhow::anyhow!("serializing native capability key '{key}': {e}"))?;
        update_len_prefixed(h, serialized.as_bytes());
    }
    Ok(())
}

/// An empty list adds no bytes, so the hash of a config with no command stays (#4502).
pub(super) fn hash_post_materialize(
    h: &mut Sha256,
    entries: &[PostMaterialize],
) -> anyhow::Result<()> {
    for entry in entries {
        update_len_prefixed(h, serde_yaml::to_string(entry)?.as_bytes());
    }
    Ok(())
}
