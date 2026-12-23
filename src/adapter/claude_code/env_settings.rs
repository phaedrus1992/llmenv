//! The `env` object of `settings.json`. llmenv shares it with the user and with Claude Code, so it
//! merges name by name, and a record of the rendered names lets a dropped one go away (#4260).

use std::path::Path;

use serde_json::{Map, Value};

/// The names that the last render wrote. A dotfile, so it stays out of the way.
const SIDECAR_FILE: &str = ".llmenv-env.json";

/// The rendered `env` entries of one render, held back from the reconcile.
pub(super) struct EnvMerge {
    rendered: Map<String, Value>,
    previous: Vec<String>,
}

impl EnvMerge {
    /// Take `env` out of the fresh `settings`, and read the names of the last render.
    pub(super) fn prepare(out: &Path, settings: &mut Value) -> Self {
        let rendered = match settings.as_object_mut().and_then(|s| s.remove("env")) {
            Some(Value::Object(env)) => env,
            Some(other) => {
                tracing::warn!(
                    "llmenv: the rendered `env` is not an object, so it is left out: {other}"
                );
                Map::new()
            }
            None => Map::new(),
        };
        // An absent or unreadable record removes nothing.
        let previous = std::fs::read(out.join(SIDECAR_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { rendered, previous }
    }

    /// Remove the names of the last render, then set the names of this render.
    pub(super) fn apply(&self, settings: &mut Value) {
        let Some(settings) = settings.as_object_mut() else {
            return;
        };
        let mut env = match settings.remove("env") {
            Some(Value::Object(env)) => env,
            Some(other) => {
                tracing::warn!(
                    "llmenv: `env` in settings.json is not an object, so llmenv replaces it: {other}"
                );
                Map::new()
            }
            None => Map::new(),
        };
        for name in &self.previous {
            env.remove(name);
        }
        env.extend(self.rendered.clone());
        if !env.is_empty() {
            settings.insert("env".into(), Value::Object(env));
        }
    }

    /// Record the rendered names for the next render. A record that cannot be written leaves a
    /// dropped name in the file, and the render does not fail.
    pub(super) fn persist(&self, out: &Path) {
        let path = out.join(SIDECAR_FILE);
        let names: Vec<&String> = self.rendered.keys().collect();
        let written = serde_json::to_vec(&names)
            .map_err(anyhow::Error::from)
            .and_then(|bytes| {
                crate::paths::write_owner_only_atomic(&path, &bytes).map_err(Into::into)
            });
        if let Err(e) = written {
            eprintln!(
                "warning: cannot write the env record {}: {e}. A dropped `env` name may stay in \
                 settings.json.",
                path.display()
            );
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::EnvMerge;
    use proptest::prelude::*;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;

    fn render(out: &std::path::Path, fresh: Value, on_disk: &mut Value) {
        let mut fresh = fresh;
        let merge = EnvMerge::prepare(out, &mut fresh);
        merge.apply(on_disk);
        merge.persist(out);
    }

    #[test]
    fn a_dropped_name_goes_and_a_user_name_stays() {
        let out = tempfile::tempdir().unwrap();
        let mut disk = json!({"env": {"MINE": "1"}});
        render(out.path(), json!({"env": {"A": "a", "B": "b"}}), &mut disk);
        render(out.path(), json!({"env": {"A": "a2"}}), &mut disk);
        assert_eq!(disk, json!({"env": {"MINE": "1", "A": "a2"}}));
    }

    #[test]
    fn an_empty_env_leaves_no_key() {
        let out = tempfile::tempdir().unwrap();
        let mut disk = json!({});
        render(out.path(), json!({"env": {"A": "a"}}), &mut disk);
        render(out.path(), json!({}), &mut disk);
        assert_eq!(disk, json!({}));
    }

    #[test]
    fn an_env_that_is_not_an_object_is_replaced() {
        let out = tempfile::tempdir().unwrap();
        let mut disk = json!({"env": "broken"});
        render(out.path(), json!({"env": {"A": "a"}}), &mut disk);
        assert_eq!(disk, json!({"env": {"A": "a"}}));
    }

    proptest! {
        #[test]
        fn every_user_name_stays_and_every_rendered_name_wins(
            user in prop::collection::btree_map("[A-Z]{1,3}", "[a-z]{0,3}", 0..5),
            rendered in prop::collection::btree_map("[A-Z]{1,3}", "[a-z]{0,3}", 0..5),
        ) {
            let out = tempfile::tempdir().unwrap();
            let mut disk = json!({"env": user});
            render(out.path(), json!({"env": rendered}), &mut disk);
            let mut expected: BTreeMap<String, String> = user.clone();
            expected.extend(rendered.clone());
            let got: BTreeMap<String, String> =
                serde_json::from_value(disk.get("env").cloned().unwrap_or_else(|| json!({}))).unwrap();
            prop_assert_eq!(got, expected);
        }
    }
}
