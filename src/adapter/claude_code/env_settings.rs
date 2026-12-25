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
        let rendered = settings
            .as_object_mut()
            .map(|settings| take_env(settings, "the rendered settings"))
            .unwrap_or_default();
        let previous = read_names(&out.join(SIDECAR_FILE));
        Self { rendered, previous }
    }

    /// Remove the names of the last render, then set the names of this render.
    pub(super) fn apply(&self, settings: &mut Value) {
        let Some(settings) = settings.as_object_mut() else {
            return;
        };
        let mut env = take_env(settings, "settings.json");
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
            crate::agent_notice::record_logged(format!(
                "llmenv: cannot write the env record {}: {e}. A dropped `env` name may stay in \
                 settings.json. Fix: check the owner and the mode of that folder.",
                path.display()
            ));
        }
    }
}

/// Take the `env` object out of `settings`. A value that is not an object is dropped, and the log
/// names its type only, because an `env` value can hold a secret.
fn take_env(settings: &mut Map<String, Value>, place: &str) -> Map<String, Value> {
    match settings.remove("env") {
        Some(Value::Object(env)) => env,
        Some(other) => {
            let kind = match other {
                Value::String(_) => "a string",
                Value::Array(_) => "an array",
                Value::Number(_) => "a number",
                Value::Bool(_) => "a boolean",
                _ => "not an object",
            };
            tracing::warn!("llmenv: `env` in {place} is {kind}, so llmenv replaces it");
            Map::new()
        }
        None => Map::new(),
    }
}

/// The names of the last render. An absent record is normal. A record that cannot be read is
/// reported, because no dropped name can then be removed.
fn read_names(path: &Path) -> Vec<String> {
    let problem = match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(names) => return names,
            Err(e) => e.to_string(),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => e.to_string(),
    };
    crate::agent_notice::record_logged(format!(
        "llmenv: cannot read the env record {}: {problem}. Fix: remove stale `env` names from \
         settings.json by hand.",
        path.display()
    ));
    Vec::new()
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

    #[test]
    fn a_record_that_cannot_be_read_removes_nothing() {
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join(super::SIDECAR_FILE), "not json").unwrap();
        let mut disk = json!({"env": {"OLD": "1"}});
        render(out.path(), json!({"env": {"A": "a"}}), &mut disk);
        assert_eq!(disk, json!({"env": {"OLD": "1", "A": "a"}}));
    }

    #[test]
    fn a_record_that_cannot_be_written_does_not_stop_the_render() {
        let out = tempfile::tempdir().unwrap();
        std::fs::create_dir(out.path().join(super::SIDECAR_FILE)).unwrap();
        let mut disk = json!({});
        render(out.path(), json!({"env": {"A": "a"}}), &mut disk);
        assert_eq!(disk, json!({"env": {"A": "a"}}));
    }

    proptest! {
        #[test]
        fn only_the_names_of_the_last_render_stay(
            renders in prop::collection::vec(
                prop::collection::btree_map("[A-Z]{1,2}", "[a-z]{0,3}", 0..4),
                1..5,
            ),
        ) {
            let out = tempfile::tempdir().unwrap();
            let mut disk = json!({});
            for rendered in &renders {
                render(out.path(), json!({"env": rendered}), &mut disk);
            }
            let got: BTreeMap<String, String> =
                serde_json::from_value(disk.get("env").cloned().unwrap_or_else(|| json!({}))).unwrap();
            prop_assert_eq!(Some(&got), renders.last());
        }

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
