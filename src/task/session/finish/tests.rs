use proptest::prelude::*;
use tempfile::TempDir;

use crate::task::session::{StartDecision, StartOutcome, start_session};
use crate::task::{ParentSpec, Task, TaskState, add_task_for_session, load_task, save_task};

const PROJECT_A: &str = "finish-a";
const PROJECT_B: &str = "finish-b";

fn state() -> impl Strategy<Value = TaskState> {
    prop_oneof![
        Just(TaskState::Open),
        Just(TaskState::Wip),
        Just(TaskState::Waiting),
        Just(TaskState::Done),
    ]
}

fn start(dir: &std::path::Path, project: &str, decision: StartDecision) -> String {
    match start_session(dir, None, None, project, decision).unwrap() {
        StartOutcome::Created(s) => s.id,
        other => panic!("expected Created, got {other:?}"),
    }
}

/// Add a task to `session` and set its state directly, so any mix of states is possible.
fn add_in(dir: &std::path::Path, n: usize, session: &str, state: TaskState) -> Task {
    let mut task =
        add_task_for_session(dir, &format!("step {n}"), ParentSpec::Detached, session).unwrap();
    task.state = state;
    save_task(dir, &task).unwrap();
    task
}

proptest! {
    // Each case writes session and task files, so the case count stays low.
    #![proptest_config(ProptestConfig::with_cases(24))]

    // A finish with --abandon-open untags exactly the tasks that are not done, gives each one
    // note, and keeps the tag and the notes of a done task. The counts add up.
    #[test]
    fn finish_untags_exactly_the_unfinished_tasks(states in proptest::collection::vec(state(), 0..6)) {
        let dir = TempDir::new().unwrap();
        let id = start(dir.path(), PROJECT_A, StartDecision::Auto);
        let tasks: Vec<Task> =
            states.iter().enumerate().map(|(n, s)| add_in(dir.path(), n, &id, *s)).collect();
        let outcome = super::finish_session(dir.path(), &id, true).unwrap();
        let mut abandoned: Vec<&str> = outcome.abandoned.iter().map(|t| t.slug.as_str()).collect();
        abandoned.sort_unstable();
        let mut unfinished: Vec<&str> = tasks
            .iter()
            .filter(|t| t.state != TaskState::Done)
            .map(|t| t.slug.as_str())
            .collect();
        unfinished.sort_unstable();
        prop_assert_eq!(&abandoned, &unfinished);
        prop_assert_eq!(outcome.total, tasks.len() as u64);
        prop_assert_eq!(outcome.done + abandoned.len() as u64, outcome.total);
        for task in &tasks {
            let now = load_task(dir.path(), &task.slug).unwrap();
            if task.state == TaskState::Done {
                prop_assert_eq!(now.session.as_deref(), Some(id.as_str()));
                prop_assert!(now.notes.is_empty());
            } else {
                prop_assert!(now.abandoned_at.is_some());
                prop_assert_eq!(now.session.as_deref(), Some(id.as_str()));
                prop_assert_eq!(now.notes.len(), 1);
            }
        }
    }

    // `session start --replace` reads the task store once for every session it abandons (#3479).
    // Whatever the mix, a task is untagged iff its session is an abandoned session of the project
    // and it is not done; every other task keeps its tag and gets no note.
    #[test]
    fn replace_untags_only_the_unfinished_tasks_of_abandoned_sessions(
        open in 1usize..=3,
        tasks in proptest::collection::vec((0usize..4, state()), 0..8),
    ) {
        let dir = TempDir::new().unwrap();
        let mut sessions = vec![start(dir.path(), PROJECT_A, StartDecision::Auto)];
        for _ in 1..open {
            sessions.push(start(dir.path(), PROJECT_A, StartDecision::New));
        }
        let other = start(dir.path(), PROJECT_B, StartDecision::Auto);
        let added: Vec<(Task, bool)> = tasks
            .iter()
            .enumerate()
            .map(|(n, (pick, s))| {
                let (session, abandoned) = sessions
                    .get(*pick)
                    .map_or((other.as_str(), false), |id| (id.as_str(), true));
                (add_in(dir.path(), n, session, *s), abandoned)
            })
            .collect();
        start_session(dir.path(), None, None, PROJECT_A, StartDecision::Replace(Vec::new())).unwrap();
        for (task, in_abandoned) in &added {
            let now = load_task(dir.path(), &task.slug).unwrap();
            if *in_abandoned && task.state != TaskState::Done {
                prop_assert!(now.abandoned_at.is_some(), "{} was not abandoned", task.slug);
                prop_assert_eq!(&now.session, &task.session);
                prop_assert_eq!(now.notes.len(), 1);
            } else {
                prop_assert_eq!(&now.session, &task.session);
                prop_assert!(now.notes.is_empty());
            }
        }
    }
}

// #3749: a failed second save returns the first untagged task, and the task that failed stays
// tagged on disk.
#[test]
fn a_failed_second_untag_returns_the_task_already_untagged() {
    use crate::task::partial::changed_before_failure;
    let dir = TempDir::new().unwrap();
    let session = start(dir.path(), PROJECT_A, StartDecision::Auto);
    let first = add_in(dir.path(), 1, &session, TaskState::Open);
    let second = add_in(dir.path(), 2, &session, TaskState::Open);
    let tasks = vec![first.clone(), second.clone()];
    let mut saves = 0;
    let err = super::abandon_with(&session, tasks, "2026-01-01T00:00:00Z", "dropped", |task| {
        saves += 1;
        if saves == 2 {
            anyhow::bail!("disk full")
        }
        save_task(dir.path(), task)
    })
    .unwrap_err();
    let changed = changed_before_failure(&err);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].slug, first.slug);
    assert!(format!("{err:#}").contains("disk full"));
    assert!(
        load_task(dir.path(), &first.slug)
            .unwrap()
            .abandoned_at
            .is_some()
    );
    assert_eq!(
        load_task(dir.path(), &second.slug)
            .unwrap()
            .session
            .as_deref(),
        Some(session.as_str())
    );
}

fn json_task(slug: &str, state: &str) -> Task {
    serde_json::from_value(serde_json::json!({
        "slug": slug,
        "title": slug,
        "state": state,
        "session": "s",
        "created_at": "2026-01-01T00:00:00Z",
        "updated_at": "2026-01-01T00:00:00Z",
    }))
    .unwrap()
}

proptest! {
    // With a save that fails at the k-th unfinished task, the error holds exactly the k tasks
    // before it, and no save runs after the failure (#3749).
    #[test]
    fn a_failed_save_returns_exactly_the_tasks_before_it(
        states in proptest::collection::vec(
            prop_oneof![Just("open"), Just("wip"), Just("waiting"), Just("done")],
            0..8,
        ),
        fail_at in 0usize..8,
    ) {
        use crate::task::partial::changed_before_failure;
        let tasks: Vec<Task> = states
            .iter()
            .enumerate()
            .map(|(n, st)| json_task(&format!("t{n}"), st))
            .collect();
        let unfinished: Vec<String> = tasks
            .iter()
            .filter(|t| t.state != TaskState::Done)
            .map(|t| t.slug.clone())
            .collect();
        let mut saves = 0usize;
        let result = super::abandon_with("s", tasks, "now", "note", |_| {
            saves += 1;
            if saves == fail_at + 1 { anyhow::bail!("disk full") }
            Ok(())
        });
        if fail_at >= unfinished.len() {
            prop_assert_eq!(result.unwrap().len(), unfinished.len());
        } else {
            let err = result.unwrap_err();
            let got: Vec<String> =
                changed_before_failure(&err).iter().map(|t| t.slug.clone()).collect();
            prop_assert_eq!(got, unfinished[..fail_at].to_vec());
            prop_assert_eq!(saves, fail_at + 1);
            let text = format!("{err:#}");
            prop_assert!(text.contains("Fix: run"), "{}", text);
        }
    }
}
