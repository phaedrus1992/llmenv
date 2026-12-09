//! Permission rules for what llmenv puts in place: skill scripts, plugin trees, and the rendered
//! config folder (#4258).
//!
//! Claude Code drops a broad allow rule when it enters auto mode, such as `Bash(uv run *)` or a
//! rule that starts with a wildcard, and then asks the classifier about the call. A rule on one
//! script by its absolute path, with a wildcard for the arguments only, stays. A `Read` rule for a
//! tree that llmenv manages spares accept mode its prompt. Neither rule lets a tree be edited.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Value, json};

use crate::merge::MergedManifest;

/// The marker that makes Claude Code keep its built-in `autoMode` rules next to ours. An array
/// without it replaces them.
const DEFAULTS: &str = "$defaults";

/// Every rule for the files and trees that llmenv manages, sorted and without repeats.
///
/// `out` is the rendered config folder. A script is a file at `skills/<skill>/scripts/<file>` of
/// the merged bundles.
pub(super) fn allow_rules(manifest: &MergedManifest, out: &Path) -> Vec<String> {
    let mut rules = BTreeSet::new();
    for (rel, source) in &manifest.files {
        rules.extend(script_rules(rel, source, out));
    }
    for tree in managed_trees(manifest, out) {
        rules.insert(read_rule(&tree));
    }
    rules.extend(llmenv_rules());
    rules.into_iter().collect()
}

/// The `llmenv` subcommands that the bundle skills and hooks call (#4286).
const LLMENV_SUBCOMMANDS: [&str; 4] = ["doctor", "hook-run", "memory", "task"];

/// One rule for each subcommand in [`LLMENV_SUBCOMMANDS`], with a wildcard for the arguments only.
fn llmenv_rules() -> Vec<String> {
    LLMENV_SUBCOMMANDS
        .iter()
        .map(|sub| format!("Bash(llmenv {sub} *)"))
        .collect()
}

/// The `autoMode` object for the user settings: plain-English rules for the classifier, which
/// covers what a rule cannot, such as `Agent`. `classifyAllShell` is never set, because it turns
/// every Bash allow rule off while auto mode is on.
pub(super) fn auto_mode(manifest: &MergedManifest, out: &Path) -> Value {
    let trees: Vec<String> = managed_trees(manifest, out)
        .iter()
        .map(|t| t.display().to_string())
        .collect();
    json!({
        "environment": [
            DEFAULTS,
            format!(
                "Trusted folders: {}. llmenv rendered the skills and scripts there from the user's \
                 own config, and the user installed the plugins there.",
                trees.join(", ")
            ),
        ],
        "allow": [
            DEFAULTS,
            "Spawning a subagent from a plugin or a skill that llmenv installed is allowed.",
            format!(
                "Running a script under {} is allowed, because llmenv rendered it from the \
                 user's own config.",
                out.join("skills").display()
            ),
        ],
    })
}

/// The folders of the rendered config folder that hold llmenv content.
const RENDERED_TREES: [&str; 6] = [
    "skills",
    "rules",
    "hooks",
    "agents",
    "commands",
    "output-styles",
];

/// The trees that the user's config puts in place: the rendered content folders, each synced
/// marketplace, and each external plugin payload. The config folder itself is not a tree,
/// because it also holds the sign-in files of the engine.
fn managed_trees(manifest: &MergedManifest, out: &Path) -> Vec<std::path::PathBuf> {
    let marketplaces = manifest
        .marketplaces
        .iter()
        .filter_map(|m| m.install_location.as_deref());
    let payloads = manifest
        .plugins
        .iter()
        .filter_map(|p| p.install_path.as_deref());
    let mut trees: Vec<std::path::PathBuf> = RENDERED_TREES.iter().map(|d| out.join(d)).collect();
    trees.extend(marketplaces.chain(payloads).map(std::path::PathBuf::from));
    trees.retain(|t| is_plain_tree(t));
    trees.sort();
    trees.dedup();
    trees
}

/// A tree is usable in a rule when its path is absolute, is not the root, and holds no character
/// that the rule syntax reads as a pattern or a group.
fn is_plain_tree(tree: &Path) -> bool {
    let text = tree.to_string_lossy();
    tree.is_absolute()
        && tree.parent().is_some()
        && !text.contains(['*', '?', '[', ']', '(', ')', '{', '}'])
}

/// `Read(//abs/**)`. A single leading slash would mean a path below the project root, so an
/// absolute path takes two.
fn read_rule(tree: &Path) -> String {
    format!("Read(/{}/**)", tree.display())
}

/// The rules for one bundle file, or none when it is no script under `skills/<skill>/scripts/`.
///
/// The path has no wildcard. The call matches with an interpreter in front, as skills run it, and
/// a script with the execute bit also matches by its own path.
fn script_rules(rel: &Path, source: &Path, out: &Path) -> Vec<String> {
    let parts: Vec<&str> = rel.iter().filter_map(|p| p.to_str()).collect();
    let [skills, _skill, scripts, .., file] = parts.as_slice() else {
        return Vec::new();
    };
    if (*skills, *scripts) != ("skills", "scripts") || file.is_empty() {
        return Vec::new();
    }
    let path = out.join(rel).display().to_string();
    let mut rules = Vec::new();
    match rel.extension().and_then(|e| e.to_str()) {
        Some("sh") => rules.push(format!("Bash(bash {path} *)")),
        Some("py") => {
            rules.push(format!("Bash(python3 {path} *)"));
            rules.push(format!("Bash(uv run python3 {path} *)"));
        }
        _ => {}
    }
    if is_executable(source) {
        rules.push(format!("Bash({path} *)"));
    }
    rules
}

/// Whether `path` has an execute bit. A path that cannot be read counts as not executable.
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::path::PathBuf;

    fn manifest_with(files: &[(&str, &Path)]) -> MergedManifest {
        let mut manifest = MergedManifest::default();
        for (rel, source) in files {
            manifest
                .files
                .insert(PathBuf::from(rel), source.to_path_buf());
        }
        manifest
    }

    #[test]
    fn a_shell_script_gets_one_rule_by_absolute_path() {
        let out = Path::new("/cfg");
        let rules = script_rules(
            Path::new("skills/dev-sprint/scripts/create-issue.sh"),
            Path::new("/nonexistent/source"),
            out,
        );
        assert_eq!(
            rules,
            ["Bash(bash /cfg/skills/dev-sprint/scripts/create-issue.sh *)"]
        );
    }

    #[test]
    fn a_python_script_gets_the_two_interpreter_forms() {
        let rules = script_rules(
            Path::new("skills/s/scripts/run.py"),
            Path::new("/nonexistent/source"),
            Path::new("/cfg"),
        );
        assert_eq!(
            rules,
            [
                "Bash(python3 /cfg/skills/s/scripts/run.py *)",
                "Bash(uv run python3 /cfg/skills/s/scripts/run.py *)"
            ]
        );
    }

    #[test]
    fn an_executable_script_also_gets_a_rule_by_its_own_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("tool");
        std::fs::write(&source, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o755)).unwrap();
        let rules = script_rules(
            Path::new("skills/s/scripts/tool"),
            &source,
            Path::new("/cfg"),
        );
        assert_eq!(rules, ["Bash(/cfg/skills/s/scripts/tool *)"]);
    }

    #[test]
    fn a_file_outside_a_scripts_folder_gets_no_rule() {
        for rel in [
            "skills/s/references/guide.md",
            "skills/s/SKILL.md",
            "hooks/guard.sh",
            "scripts/top.sh",
            "skills/scripts/x.sh",
        ] {
            let rules = script_rules(Path::new(rel), Path::new("/x"), Path::new("/cfg"));
            assert!(rules.is_empty(), "{rel}: {rules:?}");
        }
    }

    #[test]
    fn the_rendered_config_folder_and_each_plugin_tree_get_a_read_rule() {
        let mut manifest = manifest_with(&[]);
        manifest
            .marketplaces
            .push(crate::plugins::resolve::ResolvedMarketplace {
                name: "m".into(),
                source: "s".into(),
                install_location: Some("/cache/marketplaces/m".into()),
                head: None,
            });
        manifest
            .plugins
            .push(crate::plugins::resolve::ResolvedPlugin {
                marketplace: "m".into(),
                plugin: "p".into(),
                collection: "c".into(),
                install_path: Some("/cache/plugin-payloads/m/p".into()),
                git_commit_sha: None,
            });
        let rules = allow_rules(&manifest, Path::new("/cfg"));
        assert_eq!(
            rules,
            [
                "Bash(llmenv doctor *)",
                "Bash(llmenv hook-run *)",
                "Bash(llmenv memory *)",
                "Bash(llmenv task *)",
                "Read(//cache/marketplaces/m/**)",
                "Read(//cache/plugin-payloads/m/p/**)",
                "Read(//cfg/agents/**)",
                "Read(//cfg/commands/**)",
                "Read(//cfg/hooks/**)",
                "Read(//cfg/output-styles/**)",
                "Read(//cfg/rules/**)",
                "Read(//cfg/skills/**)",
            ]
        );
    }

    /// The config folder holds the sign-in files of the engine, so no rule covers the folder.
    #[test]
    fn no_rule_covers_the_config_folder_itself() {
        let rules = allow_rules(&manifest_with(&[]), Path::new("/cfg"));
        assert!(!rules.is_empty());
        assert!(rules.iter().all(|r| r != "Read(//cfg/**)"), "{rules:?}");
        let reads: Vec<&String> = rules.iter().filter(|r| r.starts_with("Read(")).collect();
        assert!(
            reads.iter().all(|r| r.starts_with("Read(//cfg/")),
            "{rules:?}"
        );
    }

    #[test]
    fn a_tree_with_a_pattern_character_or_a_relative_path_gets_no_rule() {
        assert!(!is_plain_tree(Path::new("/a/b*c")));
        assert!(!is_plain_tree(Path::new("/a/(b)")));
        assert!(!is_plain_tree(Path::new("relative/dir")));
        assert!(!is_plain_tree(Path::new("/")));
        assert!(is_plain_tree(Path::new("/a/b c")));
    }

    /// One rule per subcommand. A rule for `llmenv *` would also allow the commands that change
    /// the config, so each subcommand that a skill calls gets its own rule.
    #[test]
    fn llmenv_rules_name_one_known_subcommand_each() {
        let rules = llmenv_rules();
        assert_eq!(rules.len(), LLMENV_SUBCOMMANDS.len());
        for rule in &rules {
            let inner = rule
                .strip_prefix("Bash(llmenv ")
                .and_then(|r| r.strip_suffix(" *)"));
            assert!(
                inner.is_some_and(|s| LLMENV_SUBCOMMANDS.contains(&s)),
                "unexpected llmenv rule: {rule}"
            );
        }
        assert!(!rules.iter().any(|r| r == "Bash(llmenv *)"));
    }

    #[test]
    fn the_auto_mode_object_keeps_the_defaults_and_never_sets_classify_all_shell() {
        let value = auto_mode(&manifest_with(&[]), Path::new("/cfg"));
        for key in ["environment", "allow"] {
            assert_eq!(value[key][0], DEFAULTS, "{key}");
        }
        assert!(value.get("classifyAllShell").is_none());
        assert!(value["allow"].to_string().contains("/cfg/skills"));
    }

    proptest! {
        // No rule that llmenv renders is on the list that auto mode drops: a bare `Bash(*)`, a
        // rule that starts with a wildcard, `Agent`, `Monitor`, or an interpreter with a wildcard
        // in place of the path.
        #[test]
        fn no_rendered_rule_is_dropped_in_auto_mode(
            skill in "[a-z][a-z0-9-]{0,10}",
            file in "[a-z][a-z0-9_-]{0,10}",
            ext in prop_oneof![Just("sh"), Just("py"), Just("rb")],
        ) {
            let rel = format!("skills/{skill}/scripts/{file}.{ext}");
            let manifest = manifest_with(&[(rel.as_str(), Path::new("/nonexistent"))]);
            for rule in allow_rules(&manifest, Path::new("/cfg")) {
                prop_assert!(!rule.starts_with("Bash(*"), "{}", rule);
                prop_assert!(!rule.starts_with("Bash(bash *"), "{}", rule);
                prop_assert!(!rule.starts_with("Bash(python*"), "{}", rule);
                prop_assert!(!rule.starts_with("Bash(uv run *"), "{}", rule);
                prop_assert!(rule != "Agent" && rule != "Monitor", "{}", rule);
                // A wildcard may close a Bash rule as the argument list, and nowhere else.
                if let Some(inner) = rule.strip_prefix("Bash(").and_then(|r| r.strip_suffix(" *)")) {
                    prop_assert!(!inner.contains('*'), "{}", rule);
                }
            }
        }
    }
}
