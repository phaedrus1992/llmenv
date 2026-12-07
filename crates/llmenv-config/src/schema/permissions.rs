use serde::{Deserialize, Serialize};

/// Neutral permission rules over tools and paths. `default_mode` is a scalar
/// (resolved by scope precedence); `allow`/`ask`/`deny` are lists (concatenated).
/// The per-engine raw rule override lives in the sibling `native_permissions`
/// map on [`Capabilities`], not here — matching every other feature's
/// `native_*` override shape.
#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
pub struct Permissions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_mode: Option<PermissionMode>,
    /// Named bundle of `allow` rules to expand at merge time (#975). A scalar
    /// — resolves by scope precedence like `default_mode`. Expansion happens
    /// in `merge_capabilities`, before the `allow` list is deduped, so a
    /// preset rule already present explicitly doesn't produce a duplicate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<PermissionPreset>,
    #[serde(default)]
    pub allow: Vec<PermissionRule>,
    #[serde(default)]
    pub ask: Vec<PermissionRule>,
    #[serde(default)]
    pub deny: Vec<PermissionRule>,
    /// Renders `permissions.denyInsteadOfPrompting`: a tool call that would wait on a prompt is
    /// denied and the turn goes on. A scalar, resolved by scope precedence (#3738).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny_instead_of_prompting: Option<bool>,
    /// Renders `permissions.blockWritesOutsideWorkingDirectories`: Write, Edit and NotebookEdit
    /// refuse a path outside the working directories in every permission mode (#3356).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_writes_outside_working_directories: Option<bool>,
    /// Renders `permissions.blockReadsOutsideWorkingDirectories`, the read-side twin of
    /// `block_writes_outside_working_directories` (#3356).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_reads_outside_working_directories: Option<bool>,
}

impl Permissions {
    pub(super) fn is_empty(&self) -> bool {
        self.default_mode.is_none()
            && self.deny_instead_of_prompting.is_none()
            && self.block_writes_outside_working_directories.is_none()
            && self.block_reads_outside_working_directories.is_none()
            && self.preset.is_none()
            && self.allow.is_empty()
            && self.ask.is_empty()
            && self.deny.is_empty()
    }
}

/// A curated, core-shipped bundle of `allow` rules, expanded at merge time.
///
/// `SafeReadonly` covers the read-only CLI tools this project's own bundled
/// rules (`AGENTS.md`'s "CLI Tools" table) tell the agent to prefer —
/// `rg`, `fd`, `ast-grep`, `shellcheck`, `shfmt` — plus the read-only `git`
/// subcommands and `ls` named directly in #975. See `safe_readonly_rules` in
/// the main crate's `src/merge/capabilities.rs` for the exact list.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionPreset {
    SafeReadonly,
}

/// Per-engine raw permission rule strings, in the engine's own grammar (e.g.
/// Claude's `WebFetch(domain:...)`). Appended verbatim — never translated,
/// except for the Claude Code adapter's `Write` -> `Edit` deprecation rewrite
/// (anthropics/claude-code#78817; see `normalize_deprecated_tool`).
#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
pub struct NativePermissionRules {
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub ask: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
}

/// Neutral default permission mode. Adopts Claude Code's vocabulary as the
/// engine-neutral set (open question O2 resolved in favor of reuse).
///
/// `Auto` — Claude Code only honors this from user-scope settings. With
/// llmenv's single-config model (`CLAUDE_CONFIG_DIR`) it always applies.
/// The restriction only matters for Claude Code's own multi-source config
/// discovery when running without llmenv.
///
/// `Manual` — maps to the string `"manual"`, which Claude Code treats
/// equivalently to `default`. Prefer `Default` unless you specifically need
/// the `manual` identity for Claude Code compatibility.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    AcceptEdits,
    Plan,
    Default,
    BypassPermissions,
    Auto,
    DontAsk,
    Manual,
}

/// A neutral permission rule: a tool plus either a glob `pattern` or a list of
/// path roots. The adapter renders this to the engine's string grammar.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct PermissionRule {
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}
