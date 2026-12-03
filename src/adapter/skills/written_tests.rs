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
