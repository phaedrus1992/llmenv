//! Tests of the empty skill folder cleanup (#4184), split from `skills.rs` for the module budget.

#![expect(
    clippy::unwrap_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]

use proptest::prelude::*;

use super::*;

// #4184: a configured skill whose source folder is empty is an error, not a leftover.
#[test]
fn write_first_class_skills_refuses_an_empty_source_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("src-skill");
    std::fs::create_dir(&src).unwrap();
    let skill = crate::config::SkillSource {
        name: "mine".into(),
        path: src.to_string_lossy().into_owned(),
        when: Vec::new(),
    };
    let err = write_first_class_skills(&tmp.path().join("out"), &[skill]).unwrap_err();
    assert!(err.to_string().contains("is empty"), "got: {err}");
}

// #4184: a link to an empty folder is not a folder that llmenv made, so it stays.
#[cfg(unix)]
#[test]
fn remove_if_empty_leaves_a_symlink_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("target");
    std::fs::create_dir(&target).unwrap();
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert!(!remove_if_empty(&link));
    assert!(link.exists() && target.exists());
}

proptest! {
    // #4184: a folder is removed exactly when it holds no entry.
    #[test]
    fn remove_if_empty_removes_a_folder_exactly_when_it_is_empty(files in 0usize..4) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("skill");
        std::fs::create_dir(&dir).unwrap();
        for i in 0..files {
            std::fs::write(dir.join(format!("f{i}")), "x").unwrap();
        }
        prop_assert_eq!(remove_if_empty(&dir), files == 0);
        prop_assert_eq!(dir.exists(), files != 0);
    }
}

// #4184: a folder that a removed plugin left empty is removed, and validation passes.
#[test]
fn validate_skills_removes_an_empty_skill_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let leftover = tmp.path().join("skills").join("coordinator");
    std::fs::create_dir_all(&leftover).unwrap();
    validate_skills(tmp.path()).unwrap();
    assert!(!leftover.exists(), "the empty folder must be removed");
}

// #4184: a folder that holds a file but no SKILL.md is a broken skill. It is kept, and the
// error stays.
#[test]
fn validate_skills_keeps_a_skill_folder_that_holds_a_file() {
    let tmp = tempfile::tempdir().unwrap();
    let broken = tmp.path().join("skills").join("coordinator");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("notes.txt"), "x").unwrap();
    let err = validate_skills(tmp.path()).unwrap_err();
    assert!(err.to_string().contains("missing SKILL.md"), "got: {err}");
    assert!(broken.exists(), "a folder with a file must not be removed");
}
