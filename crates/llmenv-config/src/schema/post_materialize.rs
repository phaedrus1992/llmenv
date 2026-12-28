use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A command that llmenv runs after it writes an engine config folder (#4502).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PostMaterialize {
    /// The name that errors use.
    pub name: String,
    /// Tags that turn the entry on, in config.yaml only. Empty means always.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<String>,
    /// Engine ids that run the command. Empty means every engine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub engines: Vec<String>,
    /// The program and its arguments. No shell reads them.
    pub command: Vec<String>,
    /// The time limit, 1 to 300 seconds. The default is 30.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    /// The bundle that declares the entry, for a program path relative to it.
    #[serde(skip)]
    pub bundle_origin: Option<PathBuf>,
}
