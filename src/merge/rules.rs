//! Bundle `rules/` directory ingestion.
//!
//! Each bundle may contain a `rules/` subtree of `.md` files. Files may begin
//! with an optional YAML frontmatter block delimited by `---\n…\n---\n`. The
//! merge stage parses these into [`RuleFile`] values so the per-agent adapter
//! can pick its own strategy:
//!
//! * **Claude Code** and **opencode** copy each rule verbatim to
//!   `<out>/rules/<rel>` — frontmatter preserved — so their own
//!   rules-directory conventions discover them.
//! * **AGENTS.md-only adapters** (**Codex**, #1103 — it has no per-file rule
//!   mechanism with glob frontmatter, `docs/reference/codex/agents-md.md`)
//!   append `body` (frontmatter stripped) into the concatenated instructions
//!   file via [`append_rules`](super::agents_md::append_rules).
//!
//! The split lives in the merge stage (not the adapter) so the cache hash
//! covers a single canonical representation regardless of which adapter
//! renders later.

use std::path::{Path, PathBuf};

/// A single rule file resolved from a bundle's `rules/` subtree.
#[derive(Debug, Clone)]
pub struct RuleFile {
    /// Owning bundle name — used for provenance comments and diagnostics.
    pub(crate) bundle: String,
    /// Path relative to the bundle root (e.g. `rules/rust.md`). Preserves
    /// subdirectory structure under `rules/`.
    pub(crate) rel: PathBuf,
    /// Raw frontmatter text between the `---` fences, exclusive. `None`
    /// when the file has no frontmatter block.
    ///
    /// Read by [`RuleFile::load_mode`] (#2357). The AGENTS.md-only adapters inline rule
    /// bodies themselves, so they do not read it (#1314).
    pub(crate) frontmatter: Option<String>,
    /// File body with the frontmatter block removed. The leading newline
    /// after the closing `---` fence is also stripped so the body starts
    /// at meaningful content.
    pub(crate) body: String,
    /// Raw file contents — frontmatter + body — for adapters that want to
    /// pass the file through verbatim.
    pub(crate) raw: String,
}

/// How Claude Code loads a rule file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadMode {
    /// No `paths:` filter, so the rule is in every session.
    Always,
    /// A non-empty `paths:` list, so the rule loads only when a matching file is open.
    PathFiltered,
    /// The frontmatter is not valid YAML. Claude Code may ignore it, so count the rule as loaded.
    UnparsedFrontmatter,
}

/// The only frontmatter key that decides when Claude Code loads a rule.
#[derive(Debug, Default, serde::Deserialize)]
struct RuleFrontmatter {
    #[serde(default)]
    paths: Option<PathsField>,
}

/// Claude Code accepts `paths:` as one glob or a list of globs.
#[derive(Debug, serde::Deserialize)]
#[serde(untagged)]
enum PathsField {
    One(String),
    Many(Vec<String>),
}

impl PathsField {
    fn is_empty(&self) -> bool {
        match self {
            Self::One(glob) => glob.trim().is_empty(),
            Self::Many(globs) => globs.is_empty(),
        }
    }
}

impl RuleFile {
    /// When Claude Code loads this rule (#2357).
    pub(crate) fn load_mode(&self) -> LoadMode {
        let Some(frontmatter) = self.frontmatter.as_deref().filter(|f| !f.trim().is_empty()) else {
            return LoadMode::Always;
        };
        match serde_yaml::from_str::<RuleFrontmatter>(frontmatter) {
            Ok(parsed) if parsed.paths.as_ref().is_none_or(PathsField::is_empty) => {
                LoadMode::Always
            }
            Ok(_) => LoadMode::PathFiltered,
            Err(_) => LoadMode::UnparsedFrontmatter,
        }
    }
}

/// Walk `<bundle_root>/rules/` and return all `.md` files. Non-`.md` files
/// are ignored; symlinks are skipped (consistent with [`super::merge`]).
/// Missing `rules/` directory yields an empty Vec.
pub(crate) fn collect_from_bundle(
    bundle_root: &Path,
    bundle_name: &str,
) -> anyhow::Result<Vec<RuleFile>> {
    let dir = bundle_root.join("rules");
    let mut out = Vec::new();
    // #918: walk() tolerates a missing `rules/` (NotFound → empty) but
    // propagates other read errors, so an unreadable rules dir surfaces
    // instead of an exists() stat masking it as absent.
    walk(bundle_root, &dir, bundle_name, &mut out, false)?;
    // Sort by relative path so order is deterministic across filesystems.
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

fn walk(
    bundle_root: &Path,
    dir: &Path,
    bundle_name: &str,
    out: &mut Vec<RuleFile>,
    nested: bool,
) -> anyhow::Result<()> {
    let Some(entries) = super::subdir::open_walk_dir(dir, nested)? else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let p = entry.path();
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            walk(bundle_root, &p, bundle_name, out, true)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        if p.extension().is_none_or(|e| e != "md") {
            continue;
        }
        // Bounded like the bundle's AGENTS.md: the rule text goes into every session (#2933).
        let raw = crate::merge::bundle_file::read_bundle_text(&p)
            .map_err(|e| anyhow::anyhow!("reading rule file {}: {e}", p.display()))?
            .unwrap_or_default();
        let (frontmatter, body) = split_frontmatter(&raw);
        let rel = p
            .strip_prefix(bundle_root)
            .map_err(|e| anyhow::anyhow!("path {} not under bundle root: {e}", p.display()))?
            .to_path_buf();
        out.push(RuleFile {
            bundle: bundle_name.to_owned(),
            rel,
            frontmatter,
            body,
            raw,
        });
    }
    Ok(())
}

/// Split a file into (frontmatter, body). Frontmatter must start at byte 0
/// with `---\n` and be closed by a line containing only `---`. Any other
/// shape (no leading fence, missing closer, etc.) yields `(None, raw)`.
fn split_frontmatter(raw: &str) -> (Option<String>, String) {
    let Some(rest) = raw.strip_prefix("---\n") else {
        return (None, raw.to_owned());
    };
    // An empty block puts the closer right after the opener.
    if let Some(body) = rest.strip_prefix("---\n") {
        return (Some(String::new()), body.to_owned());
    }
    if rest == "---" {
        return (Some(String::new()), String::new());
    }
    // Look for a `---` line. Accept either `\n---\n` (closer with content
    // following) or trailing `\n---` at EOF (closer with nothing after).
    if let Some(end) = rest.find("\n---\n") {
        let fm = rest[..end].to_owned();
        let body = rest[end + "\n---\n".len()..].to_owned();
        return (Some(fm), body);
    }
    if let Some(stripped) = rest.strip_suffix("\n---") {
        return (Some(stripped.to_owned()), String::new());
    }
    // Unterminated frontmatter — treat as plain body so we don't lose data.
    (None, raw.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    proptest::proptest! {
        #[test]
        fn a_closed_block_splits_into_its_frontmatter_and_body(
            fm in "([a-z: ]{0,8}\n){0,3}[a-z: ]{0,8}",
            body in "[a-z#\n ]{0,20}",
        ) {
            let (got_fm, got_body) = split_frontmatter(&format!("---\n{fm}\n---\n{body}"));
            proptest::prop_assert_eq!(got_fm.as_deref(), Some(fm.as_str()));
            proptest::prop_assert_eq!(got_body, body);
        }
    }

    #[test]
    fn an_empty_block_is_empty_frontmatter() {
        assert_eq!(
            split_frontmatter("---\n---\nbody"),
            (Some(String::new()), "body".to_string())
        );
        assert_eq!(
            split_frontmatter("---\n---"),
            (Some(String::new()), String::new())
        );
    }

    #[test]
    fn no_frontmatter_passes_through() {
        let (fm, body) = split_frontmatter("# Title\nstuff\n");
        assert!(fm.is_none());
        assert_eq!(body, "# Title\nstuff\n");
    }

    #[test]
    fn frontmatter_with_body() {
        let raw = "---\nscope: rust\ntags: [a, b]\n---\n# Body\ntext\n";
        let (fm, body) = split_frontmatter(raw);
        assert_eq!(fm.as_deref(), Some("scope: rust\ntags: [a, b]"));
        assert_eq!(body, "# Body\ntext\n");
    }

    #[test]
    fn frontmatter_at_eof() {
        let raw = "---\nscope: rust\n---";
        let (fm, body) = split_frontmatter(raw);
        assert_eq!(fm.as_deref(), Some("scope: rust"));
        assert_eq!(body, "");
    }

    #[test]
    fn unterminated_frontmatter_falls_back_to_plain() {
        let raw = "---\nscope: rust\nno closer here\n";
        let (fm, body) = split_frontmatter(raw);
        assert!(fm.is_none());
        assert_eq!(body, raw);
    }

    #[test]
    fn empty_file_has_no_frontmatter() {
        let (fm, body) = split_frontmatter("");
        assert!(fm.is_none());
        assert_eq!(body, "");
    }

    #[test]
    fn collect_skips_missing_rules_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let rules = collect_from_bundle(tmp.path(), "x").unwrap();
        assert!(rules.is_empty());
    }

    #[test]
    fn collect_finds_and_parses_md_files() {
        let tmp = tempfile::tempdir().unwrap();
        let rules_dir = tmp.path().join("rules");
        std::fs::create_dir_all(rules_dir.join("nested")).unwrap();
        std::fs::write(rules_dir.join("a.md"), "---\nscope: rust\n---\n# A\n").unwrap();
        std::fs::write(rules_dir.join("b.md"), "# B no fm\n").unwrap();
        std::fs::write(rules_dir.join("nested/c.md"), "# C\n").unwrap();
        std::fs::write(rules_dir.join("ignored.txt"), "skipped\n").unwrap();

        let rules = collect_from_bundle(tmp.path(), "pkg").unwrap();
        assert_eq!(rules.len(), 3);
        // Sorted by rel path.
        assert_eq!(rules[0].rel, Path::new("rules/a.md"));
        assert_eq!(rules[1].rel, Path::new("rules/b.md"));
        assert_eq!(rules[2].rel, Path::new("rules/nested/c.md"));
        assert_eq!(rules[0].frontmatter.as_deref(), Some("scope: rust"));
        assert_eq!(rules[0].body, "# A\n");
        assert!(rules[1].frontmatter.is_none());
        assert_eq!(rules[0].bundle, "pkg");
    }
}
