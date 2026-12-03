//! Tests of the validation of the skills that a render wrote (#4184), split from `skills.rs` for
//! the module budget.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]

use std::path::PathBuf;

use proptest::prelude::*;

use super::*;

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
