//! Finds keys inside a config section that the section does not read (#4228).
//!
//! `unknown_keys` names top-level keys. A typo inside a struct, such as `mcp[0].timeoutt`, is
//! dropped by serde the same way, and no struct denies unknown fields. This module parses the file
//! into `Config`, writes the value back out, and names each key of the file that the written value
//! lacks. A key that holds a value of no weight is skipped, because serde leaves such a field out
//! of its output: a `null`, `false`, an empty list, or an empty map. A typo with such a value is
//! not found, and a real key with one never gives a false report.

use std::path::Path;

use serde_yaml::Value;

use crate::Config;

/// The paths of the keys in the config file at `path` that the section holding them does not
/// read, such as `mcp[0].timeoutt`. A top-level key is not listed here: `unknown_top_level_keys`
/// names it.
///
/// A file that does not parse as a `Config` returns an empty list, because `Config::load` reports
/// that case.
///
/// # Errors
/// Returns an error if the file cannot be read or is not valid YAML.
pub fn unknown_nested_keys(path: &Path) -> anyhow::Result<Vec<String>> {
    let text = crate::read_config_text(path)?;
    let doc: Value = serde_yaml::from_str(&text)
        .map_err(|e| anyhow::anyhow!("failed to parse config file {}: {e}", path.display()))?;
    let Ok(config) = serde_yaml::from_value::<Config>(doc.clone()) else {
        return Ok(Vec::new());
    };
    let Ok(shape) = serde_yaml::to_value(&config) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    walk(&doc, &shape, "", true, &mut found);
    Ok(found)
}

/// The advisory text for one unknown nested key.
#[must_use]
pub fn unknown_nested_key_message(path: &str) -> String {
    format!("config key `{path}` is ignored; llmenv does not read it there")
}

/// Fields that serde reads and never writes back, so the written value never holds them.
const READ_ONLY_FIELDS: [&str; 1] = ["capabilities.advisor_size"];

/// A value that serde leaves out of its output when a field holds it.
fn has_no_weight(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::Sequence(items) => items.is_empty(),
        Value::Mapping(map) => map.is_empty(),
        _ => false,
    }
}

fn join(parent: &str, key: &str) -> String {
    if parent.is_empty() {
        key.to_owned()
    } else {
        format!("{parent}.{key}")
    }
}

/// Compare the file value `doc` with the written value `shape`, and push the path of each key
/// that only the file has. `top` is true for the top-level mapping, whose keys the other check
/// reports.
fn walk(doc: &Value, shape: &Value, path: &str, top: bool, found: &mut Vec<String>) {
    match (doc, shape) {
        (Value::Mapping(d), Value::Mapping(s)) => {
            for (key, value) in d {
                let Some(name) = key.as_str() else { continue };
                match s.get(key) {
                    Some(inner) => walk(value, inner, &join(path, name), false, found),
                    None if top || has_no_weight(value) => {}
                    None if READ_ONLY_FIELDS.contains(&join(path, name).as_str()) => {}
                    None => found.push(join(path, name)),
                }
            }
        }
        (Value::Sequence(d), Value::Sequence(s)) if d.len() == s.len() => {
            for (index, (value, inner)) in d.iter().zip(s).enumerate() {
                walk(value, inner, &format!("{path}[{index}]"), false, found);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "tests")]
mod tests;
