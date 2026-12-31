use super::*;
use proptest::strategy::Strategy;
use serde_json::json;

const PROJECT: &str = "proj-x";

/// Two open sessions of two conversations, with one task in each. Returns the slugs, mine first.
fn two_conversations(dir: &Path) -> (String, String) {
    let start = |name: &str, conv: &str| {
        let owner = session::EngineIdentity::from_session_id(Some(conv));
        let request = session::StartRequest {
            name: Some(name),
            description: None,
            project: PROJECT,
            owner: &owner,
            resume: &crate::task::resume::ResumeContext::default(),
        };
        match session::start_session_as(dir, &request, session::StartDecision::New).unwrap() {
            session::StartOutcome::Created(s) => s.id,
            other => panic!("expected Created, got {other:?}"),
        }
    };
    let theirs = start("theirs", "conv-other");
    let mine = start("mine", "conv-me");
    let add = |title: &str, session: &str| {
        task::add_task_for_session(dir, title, task::ParentSpec::Detached, session)
            .unwrap()
            .slug
    };
    (add("my step", &mine), add("their step", &theirs))
}

/// True when the task has no progress note. `Task` keeps its notes private, so the test reads
/// the saved JSON.
fn no_notes(task: &task::Task) -> bool {
    serde_json::to_value(task).unwrap()["notes"]
        .as_array()
        .is_none_or(Vec::is_empty)
}

fn update_as(dir: &Path, conv: &str, input: &Value) -> String {
    let owner = session::EngineIdentity::from_session_id(Some(conv));
    update(Some(input), dir, PROJECT, &owner)
}

#[test]
fn a_start_of_a_task_of_another_conversation_is_refused_and_saves_no_note() {
    let dir = tempfile::tempdir().unwrap();
    let (_, theirs) = two_conversations(dir.path());
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": theirs, "status": "in_progress", "description": "mine now" }),
    );
    assert!(
        out.contains(&format!("couldn't update task '{theirs}'")),
        "{out}"
    );
    assert!(out.contains("belongs to session"), "{out}");
    assert!(out.contains("--other-session"), "{out}");
    assert!(!out.contains("note saved"), "{out}");
    let task = task::load_task(dir.path(), &theirs).unwrap();
    assert_eq!(task.state, task::TaskState::Open);
    assert!(no_notes(&task), "{task:?}");
}

#[test]
fn a_delete_of_a_task_of_another_conversation_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_, theirs) = two_conversations(dir.path());
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": theirs, "status": "deleted" }),
    );
    assert!(out.contains("belongs to session"), "{out}");
    assert!(task::load_task(dir.path(), &theirs).is_ok());
}

#[test]
fn a_status_free_update_of_a_task_of_another_conversation_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_, theirs) = two_conversations(dir.path());
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": theirs, "description": "a note" }),
    );
    assert!(out.contains("belongs to session"), "{out}");
    assert!(no_notes(&task::load_task(dir.path(), &theirs).unwrap()));
}

#[test]
fn the_conversation_that_owns_the_task_can_start_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mine, _) = two_conversations(dir.path());
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": mine, "status": "in_progress", "description": "begun" }),
    );
    assert!(out.contains(&format!("started '{mine}'")), "{out}");
    assert!(out.contains(&format!("note saved to '{mine}'")), "{out}");
    assert_eq!(
        task::load_task(dir.path(), &mine).unwrap().state,
        task::TaskState::Wip
    );
}

#[test]
fn a_task_with_no_session_is_never_refused() {
    let dir = tempfile::tempdir().unwrap();
    two_conversations(dir.path());
    let loose = task::add_task_for_session(dir.path(), "loose", task::ParentSpec::Detached, "gone")
        .unwrap();
    let mut untagged = task::load_task(dir.path(), &loose.slug).unwrap();
    untagged.session = None;
    task::save_task(dir.path(), &untagged).unwrap();
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": loose.slug, "status": "in_progress" }),
    );
    assert!(out.contains(&format!("started '{}'", loose.slug)), "{out}");
}

#[test]
fn a_delete_with_a_description_says_the_description_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let (mine, _) = two_conversations(dir.path());
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": mine, "status": "deleted", "description": "gone now" }),
    );
    assert!(out.contains(&format!("deleted '{mine}'")), "{out}");
    assert!(out.contains("description not saved"), "{out}");
}

#[test]
fn a_failed_change_keeps_its_note_and_names_the_task() {
    let dir = tempfile::tempdir().unwrap();
    let (head, _) = two_conversations(dir.path());
    // A second task queued behind the head cannot start, so a close without force is refused.
    let session = task::load_task(dir.path(), &head).unwrap().session.unwrap();
    let mine = task::add_task_for_session(
        dir.path(),
        "behind step",
        task::ParentSpec::Detached,
        &session,
    )
    .unwrap()
    .slug;
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": mine, "status": "completed", "description": "why" }),
    );
    assert!(
        out.contains(&format!("couldn't update task '{mine}'")),
        "{out}"
    );
    assert!(out.contains(&format!("note saved to '{mine}'")), "{out}");
}

proptest::proptest! {
    // Each case writes session and task files, so the case count stays low.
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(24))]

    // An unknown status never changes the task, and the deny names the status. A padded id
    // reaches the same task as the bare id.
    #[test]
    fn an_unknown_status_changes_nothing(
        status in "[a-z_]{1,12}".prop_filter("a known status", |s| {
            !["in_progress", "completed", "deleted"].contains(&s.as_str())
        }),
        pad in "[ \t]{0,3}",
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (mine, _) = two_conversations(dir.path());
        let before = std::fs::read(crate::task::tasks_dir(dir.path()).join(format!("{mine}.json")))
            .unwrap();
        let out = update_as(
            dir.path(),
            "conv-me",
            &json!({ "taskId": format!("{pad}{mine}{pad}"), "status": status }),
        );
        let expected = format!("left '{mine}' unchanged (status '{status}' not recognized)");
        proptest::prop_assert!(out.contains(&expected), "{}", out);
        let after = std::fs::read(crate::task::tasks_dir(dir.path()).join(format!("{mine}.json")))
            .unwrap();
        proptest::prop_assert_eq!(before, after);
    }

    // A refused update leaves the task file as it was and saves no note, for every status.
    #[test]
    fn a_refused_update_changes_no_file_for_any_status(
        status in proptest::option::of(proptest::prop_oneof![
            proptest::strategy::Just("in_progress".to_string()),
            proptest::strategy::Just("completed".to_string()),
            proptest::strategy::Just("deleted".to_string()),
            "[a-z_]{1,12}",
        ]),
        note in proptest::option::of("[a-z ]{1,20}"),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let (_, theirs) = two_conversations(dir.path());
        let path = crate::task::tasks_dir(dir.path()).join(format!("{theirs}.json"));
        let before = std::fs::read(&path).unwrap();
        let mut input = json!({ "taskId": theirs });
        if let Some(status) = &status {
            input["status"] = json!(status);
        }
        if let Some(note) = &note {
            input["description"] = json!(note);
        }
        let out = update_as(dir.path(), "conv-me", &input);
        proptest::prop_assert!(out.contains("belongs to session"), "{}", out);
        proptest::prop_assert!(!out.contains("note saved"), "{}", out);
        proptest::prop_assert_eq!(before, std::fs::read(&path).unwrap());
    }
}

#[test]
fn an_unusable_task_store_gets_the_store_deny_and_not_the_id_hint() {
    let dir = tempfile::tempdir().unwrap();
    // A state folder that is a file cannot hold the task store.
    let state = dir.path().join("state");
    std::fs::write(&state, b"x").unwrap();
    let out = update_as(
        &state,
        "conv-me",
        &json!({ "taskId": "any", "status": "in_progress" }),
    );
    assert!(out.starts_with("__DENY__:"), "{out}");
    assert!(out.contains("couldn't update task 'any'"), "{out}");
    assert!(out.contains("the task store is unavailable"), "{out}");
    assert!(!out.contains("If the id is wrong"), "{out}");
}

#[test]
fn only_a_delete_with_a_description_says_that_the_description_is_not_saved() {
    let said = "description not saved: the task is deleted";
    let run = |status: Option<&str>, description: Option<&str>| {
        let dir = tempfile::tempdir().unwrap();
        let (mine, _) = two_conversations(dir.path());
        let mut input = json!({ "taskId": mine });
        if let Some(status) = status {
            input["status"] = json!(status);
        }
        if let Some(description) = description {
            input["description"] = json!(description);
        }
        update_as(dir.path(), "conv-me", &input)
    };
    assert!(run(Some("deleted"), Some("why")).contains(said));
    assert!(!run(Some("deleted"), None).contains(said));
    assert!(!run(Some("in_progress"), Some("why")).contains(said));
    assert!(!run(None, Some("why")).contains(said));
}

/// The task store is read once for the check and the change (#3485).
#[test]
fn a_status_change_reads_the_task_store_once() {
    for status in ["in_progress", "completed"] {
        let dir = tempfile::tempdir().unwrap();
        let (mine, _) = two_conversations(dir.path());
        let before = task::StrictTasks::reads_on_this_thread();
        let out = update_as(
            dir.path(),
            "conv-me",
            &json!({ "taskId": mine, "status": status }),
        );
        assert!(out.contains(&format!("'{mine}'")), "{out}");
        assert_eq!(
            task::StrictTasks::reads_on_this_thread() - before,
            1,
            "{status}"
        );
    }
}

#[test]
fn a_description_and_a_delete_keep_the_one_read() {
    for input in [
        |slug: &str| json!({ "taskId": slug, "status": "in_progress", "description": "begun" }),
        |slug: &str| json!({ "taskId": slug, "status": "deleted" }),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (mine, _) = two_conversations(dir.path());
        let before = task::StrictTasks::reads_on_this_thread();
        update_as(dir.path(), "conv-me", &input(&mine));
        // A delete reads one more time, to move the sub-tasks of the task to the queue.
        let wanted = if input(&mine)["status"] == "deleted" {
            2
        } else {
            1
        };
        assert_eq!(task::StrictTasks::reads_on_this_thread() - before, wanted);
    }
}

#[test]
fn a_bad_id_gets_the_id_deny_even_when_the_store_cannot_be_read() {
    let dir = tempfile::tempdir().unwrap();
    two_conversations(dir.path());
    std::fs::write(dir.path().join("tasks").join("broken.json"), "{not json").unwrap();
    let out = update_as(
        dir.path(),
        "conv-me",
        &json!({ "taskId": "../escape", "status": "completed" }),
    );
    assert!(out.contains("not a valid task identifier"), "{out}");
    assert!(!out.contains("task store is unavailable"), "{out}");
}
