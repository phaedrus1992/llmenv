//! Tests of the validation of the skills that a render wrote (#4184), split from `skills.rs` for
//! the module budget.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]

use std::path::PathBuf;

use proptest::prelude::*;

use super::*;

/// Validates every skill folder under `out`, as if a render had written each one.
pub(crate) fn validate_skills(out: &Path) -> anyhow::Result<()> {
    let names = crate::paths::read_dir_optional(&out.join("skills"))?
        .into_iter()
        .flatten()
        .map(|entry| entry.map(|e| PathBuf::from("skills").join(e.file_name())))
        .collect::<Result<Vec<_>, _>>()?;
    validate_written_skills(out, &names)
}

fn owned(paths: &[&str]) -> Vec<PathBuf> {
    paths.iter().map(PathBuf::from).collect()
}

/// A `skills/<name>` folder with generated files and no `SKILL.md`, as a reused cache folder keeps
/// after the bundle that wrote it is no longer active.
fn leftover(out: &Path, name: &str) -> PathBuf {
    let folder = out.join("skills").join(name);
    std::fs::create_dir_all(folder.join("scripts").join("__pycache__")).unwrap();
    std::fs::write(folder.join("scripts").join(".coverage"), "x").unwrap();
    folder
}

// #4184: the reported failure. A folder this render did not write must not stop the adapters.
#[test]
fn a_folder_that_this_render_did_not_write_is_not_validated() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = leftover(tmp.path(), "coordinator");
    validate_written_skills(tmp.path(), &owned(&[])).unwrap();
    assert!(folder.exists(), "validation never deletes");
}

// A folder that this render wrote, with no SKILL.md, is still an error.
#[test]
fn a_folder_that_this_render_wrote_without_a_skill_md_is_an_error() {
    let tmp = tempfile::tempdir().unwrap();
    leftover(tmp.path(), "mine");
    let err = validate_written_skills(tmp.path(), &owned(&["skills/mine/scripts/x"])).unwrap_err();
    assert!(err.to_string().contains("missing SKILL.md"), "got: {err}");
}

// The folder entry alone also counts as written, as `write_first_class_skills` records it.
#[test]
fn the_folder_entry_alone_names_a_written_skill() {
    let tmp = tempfile::tempdir().unwrap();
    leftover(tmp.path(), "mine");
    let err = validate_written_skills(tmp.path(), &owned(&["skills/mine"])).unwrap_err();
    assert!(err.to_string().contains("missing SKILL.md"), "got: {err}");
}

// A configured skill whose source folder is empty is written as a folder with no SKILL.md. The
// render must fail and name the skill.
#[test]
fn a_configured_skill_with_an_empty_source_is_an_error_that_names_it() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src-skill");
    std::fs::create_dir(&src).unwrap();
    let skill = crate::config::SkillSource {
        name: "mine".into(),
        path: src.to_string_lossy().into_owned(),
        when: Vec::new(),
    };
    let out = tmp.path().join("out");
    let owned = write_first_class_skills(&out, &[skill]).unwrap();
    let err = validate_written_skills(&out, &owned)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("missing SKILL.md") && err.contains("mine"),
        "got: {err}"
    );
}

/// A written skill folder named `name`, with `body` as its `SKILL.md` text. Returns the written
/// path of `SKILL.md`.
fn written_skill(out: &Path, name: &str, body: &str) -> PathBuf {
    let folder = out.join("skills").join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("SKILL.md"), body).unwrap();
    PathBuf::from("skills").join(name).join("SKILL.md")
}

/// The error text of validating the one written skill in `tmp`, with `body` as its `SKILL.md`.
fn skill_error(body: &str) -> String {
    let tmp = tempfile::tempdir().unwrap();
    let written = written_skill(tmp.path(), "bad", body);
    validate_written_skills(tmp.path(), &[written])
        .unwrap_err()
        .to_string()
}

#[test]
fn a_written_skill_without_frontmatter_markers_is_an_error() {
    let err = skill_error("name: bad\ndescription: no markers\n");
    assert!(err.contains("missing YAML frontmatter"), "got: {err}");
}

#[test]
fn a_written_skill_with_invalid_yaml_frontmatter_is_an_error() {
    let err = skill_error("---\ninvalid: yaml: syntax: here\n---\n");
    assert!(err.contains("invalid YAML frontmatter"), "got: {err}");
}

#[test]
fn a_written_skill_without_a_name_is_an_error() {
    let err = skill_error("---\ndescription: no name field\n---\n");
    assert!(
        err.contains("missing required frontmatter fields"),
        "got: {err}"
    );
}

#[test]
fn a_written_skill_without_a_description_is_an_error() {
    let err = skill_error("---\nname: bad\n---\n");
    assert!(
        err.contains("missing required frontmatter fields"),
        "got: {err}"
    );
}

// #568: a description with a colon is valid intent, not a nested mapping.
#[test]
fn a_description_with_a_colon_is_valid() {
    let tmp = tempfile::tempdir().unwrap();
    let written = written_skill(
        tmp.path(),
        "good",
        "---\nname: good\ndescription: Do the thing. Triggers on: foo, bar, baz.\n---\nbody\n",
    );
    validate_written_skills(tmp.path(), &[written]).unwrap();
}

#[test]
fn only_paths_under_skills_name_a_skill() {
    let names = written_skill_names(&owned(&[
        "skills/a/SKILL.md",
        "skills/b",
        "hooks/c/x.py",
        "skills",
        "CLAUDE.md",
    ]));
    let names: Vec<_> = names
        .iter()
        .map(|n| n.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["a", "b"]);
}

proptest! {
    // The set holds the second component of exactly the paths that start with `skills/`.
    #[test]
    fn the_names_are_the_second_components_of_skills_paths(
        paths in proptest::collection::vec("[a-z]{1,4}(/[a-z]{1,4}){0,3}", 0..8),
    ) {
        let owned: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
        let expected: std::collections::BTreeSet<std::ffi::OsString> = paths
            .iter()
            .filter_map(|p| {
                let mut parts = p.split('/');
                (parts.next()? == "skills").then(|| parts.next().map(Into::into))?
            })
            .collect();
        prop_assert_eq!(written_skill_names(&owned), expected);
    }
}

// #4198: a cache that an older llmenv wrote can hold tool output with a hardcoded path in it. The
// scan leaves that output out, and still reads the real files of the skill.
#[test]
fn the_hardcoded_path_scan_leaves_tool_output_out_and_reads_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let skill = tmp.path().join("skills").join("mine");
    std::fs::create_dir_all(skill.join(".tmp")).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: mine\ndescription: d\n---\n",
    )
    .unwrap();
    std::fs::write(skill.join(".tmp").join("note.md"), "see ~/.claude/x\n").unwrap();
    validate_written_skills(tmp.path(), &owned(&["skills/mine/SKILL.md"])).unwrap();

    std::fs::write(skill.join("notes.md"), "see ~/.claude/x\n").unwrap();
    let err = validate_written_skills(tmp.path(), &owned(&["skills/mine/SKILL.md"])).unwrap_err();
    assert!(err.to_string().contains("notes.md"), "{err}");
}
