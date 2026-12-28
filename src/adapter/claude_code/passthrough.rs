//! The keys of `settings.json` that llmenv writes but does not model, such as a `native` fragment.
//! A record of the rendered keys lets a dropped one go away (#4700).

use std::path::Path;

use serde_json::{Map, Value};

use super::LLMENV_OWNED_SETTINGS_KEYS;

/// The keys that the last render wrote. A dotfile, so it stays out of the way.
const SIDECAR_FILE: &str = ".llmenv-native-keys.json";

/// The unmodeled keys of one render and of the render before it.
pub(super) struct Passthrough {
    rendered: Vec<String>,
    previous: Vec<String>,
}

impl Passthrough {
    /// Read the unmodeled keys of the fresh `settings`, and those of the last render. Call it
    /// after the `env` and `modelSettings` merges took their keys out.
    pub(super) fn prepare(out: &Path, settings: &Value) -> Self {
        let rendered = settings.as_object().map(unmodeled).unwrap_or_default();
        let previous = read_keys(&out.join(SIDECAR_FILE));
        Self { rendered, previous }
    }

    /// Remove each key that the last render wrote and this render does not.
    pub(super) fn apply(&self, settings: &mut Value) {
        let Some(settings) = settings.as_object_mut() else {
            return;
        };
        for key in self.previous.iter().filter(|k| !self.rendered.contains(k)) {
            settings.remove(key);
        }
    }

    /// Record the rendered keys for the next render. A record that cannot be written leaves a
    /// dropped key in the file, and the render does not fail.
    pub(super) fn persist(&self, out: &Path) {
        let path = out.join(SIDECAR_FILE);
        let written = serde_json::to_vec(&self.rendered)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| {
                crate::paths::write_owner_only_atomic(&path, &bytes).map_err(Into::into)
            });
        if let Err(e) = written {
            crate::agent_notice::record_logged(format!(
                "llmenv: cannot write the native key record {}: {e}. A dropped `native` key may \
                 stay in settings.json. Fix: check the owner and the mode of that folder.",
                path.display()
            ));
        }
    }
}

fn unmodeled(settings: &Map<String, Value>) -> Vec<String> {
    settings
        .keys()
        .filter(|k| !LLMENV_OWNED_SETTINGS_KEYS.contains(&k.as_str()))
        .cloned()
        .collect()
}

/// The keys of the last render. An absent record is normal. A record that cannot be read is
/// reported, because no dropped key can then be removed.
fn read_keys(path: &Path) -> Vec<String> {
    let problem = match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(keys) => return keys,
            Err(e) => e.to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => e.to_string(),
    };
    crate::agent_notice::record_logged(format!(
        "llmenv: cannot read the native key record {}: {problem}. Fix: remove stale `native` keys \
         from settings.json by hand.",
        path.display()
    ));
    Vec::new()
}

/// Write the unmodeled keys of the render into the on-disk settings.
pub(super) fn write_through(merged: &mut Map<String, Value>, fresh: &Map<String, Value>) {
    for key in unmodeled(fresh) {
        if let Some(value) = fresh.get(&key) {
            merged.insert(key, value.clone());
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use serde_json::json;

    use super::*;

    fn render(out: &Path, fresh: Value, on_disk: &mut Value) {
        let keys = Passthrough::prepare(out, &fresh);
        write_through(on_disk.as_object_mut().unwrap(), fresh.as_object().unwrap());
        keys.apply(on_disk);
        keys.persist(out);
    }

    #[test]
    fn a_dropped_native_key_goes_and_a_key_of_another_writer_stays() {
        let out = tempfile::tempdir().unwrap();
        let mut disk = json!({"mine": 1});
        let weak = json!({"sandbox": {"credentials": {"preset": "none"}}, "kept": 2});
        render(out.path(), weak, &mut disk);
        render(out.path(), json!({"kept": 2}), &mut disk);
        assert_eq!(disk, json!({"mine": 1, "kept": 2}));
    }

    #[test]
    fn a_record_that_cannot_be_read_removes_nothing() {
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join(SIDECAR_FILE), "not json").unwrap();
        let mut disk = json!({"old": 1});
        render(out.path(), json!({}), &mut disk);
        assert_eq!(disk, json!({"old": 1}));
    }
}
