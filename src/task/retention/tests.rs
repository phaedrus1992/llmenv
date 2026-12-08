use std::time::{Duration, SystemTime};

use super::*;
use crate::task::{Relation, Task, TaskState};
use llmenv_config::TaskRetention;

const HOUR: Duration = Duration::from_secs(3600);

/// A task of session `s1`, last updated at the epoch, so the age is the clock of the test.
fn task(slug: &str, state: TaskState, session: Option<&str>) -> Task {
    Task {
        slug: slug.to_owned(),
        title: slug.to_owned(),
        state,
        parent: None,
        relation: Relation::Queued,
        parallel: false,
        blocked_on: Vec::new(),
        notes: Vec::new(),
        detail: None,
        session: session.map(str::to_owned),
        created_at: "1970-01-01T00:00:00.000000000Z".to_owned(),
        updated_at: "1970-01-01T00:00:00.000000000Z".to_owned(),
        abandoned_at: None,
    }
}

fn limits(wip: u64, waiting: u64, open: u64) -> Limits {
    Limits::from_config(&TaskRetention {
        wip_hours: Some(wip),
        waiting_hours: Some(waiting),
        open_hours: Some(open),
        session_hours: None,
    })
}

fn at(hours: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + HOUR * u32::try_from(hours).unwrap()
}

fn slugs(stale: &[Stale]) -> Vec<&str> {
    stale
        .iter()
        .filter_map(|s| match s {
            Stale::Task { slug, .. } => Some(slug.as_str()),
            Stale::Session { .. } => None,
        })
        .collect()
}

fn three_tasks() -> Vec<Task> {
    vec![
        task("w", TaskState::Wip, Some("s1")),
        task("q", TaskState::Waiting, Some("s1")),
        task("o", TaskState::Open, Some("s1")),
    ]
}

/// Each limit applies to its own state, and only the items past it are stale.
#[test]
fn only_the_items_past_their_own_limit_are_stale() {
    let limits = limits(10, 20, 30);
    let tasks = three_tasks();
    assert!(plan(&tasks, &[], &limits, at(9)).is_empty());
    assert_eq!(slugs(&plan(&tasks, &[], &limits, at(15))), ["w"]);
    assert_eq!(slugs(&plan(&tasks, &[], &limits, at(25))), ["w", "q"]);
    assert_eq!(slugs(&plan(&tasks, &[], &limits, at(35))), ["w", "q", "o"]);
}

#[test]
fn the_rule_names_the_state_and_the_idle_time() {
    let stale = plan(&three_tasks(), &[], &limits(10, 20, 30), at(15));
    assert_eq!(stale.len(), 1);
    assert!(
        stale[0].rule().starts_with("wip with no update for "),
        "{stale:?}"
    );
    assert_eq!(stale[0].label(), "task w");
}

/// A `null` limit turns that limit off, whatever the age.
#[test]
fn a_limit_that_is_off_never_makes_a_task_stale() {
    let off = Limits::from_config(&TaskRetention {
        wip_hours: None,
        waiting_hours: None,
        open_hours: None,
        session_hours: None,
    });
    assert!(plan(&three_tasks(), &[], &off, at(100_000)).is_empty());
}

/// A task with no session is stale at once, because nothing tracks it.
#[test]
fn a_task_with_no_session_is_stale_at_once() {
    let tasks = [task("lost", TaskState::Open, None)];
    let stale = plan(&tasks, &[], &limits(10, 20, 30), at(0));
    assert_eq!(slugs(&stale), ["lost"]);
    assert_eq!(stale[0].rule(), "belongs to no session");
}

#[test]
fn a_settled_task_is_never_stale() {
    let mut abandoned = task("a", TaskState::Open, Some("s1"));
    abandoned.abandoned_at = Some("1970-01-01T00:00:00.000000000Z".to_owned());
    let tasks = [task("d", TaskState::Done, None), abandoned];
    assert!(plan(&tasks, &[], &limits(1, 1, 1), at(1000)).is_empty());
}

/// A stamp in the future gives no age, so the task stays.
#[test]
fn a_task_stamped_in_the_future_stays() {
    let mut future = task("f", TaskState::Wip, Some("s1"));
    future.updated_at = "2999-01-01T00:00:00.000000000Z".to_owned();
    assert!(plan(&[future], &[], &limits(1, 1, 1), at(1000)).is_empty());
}

#[test]
fn a_stamp_that_does_not_parse_leaves_the_task_alone() {
    let mut bad = task("b", TaskState::Wip, Some("s1"));
    bad.updated_at = "yesterday".to_owned();
    assert!(plan(&[bad], &[], &limits(1, 1, 1), at(1000)).is_empty());
}

mod store {
    use super::*;
    use crate::task::{self, ParentSpec};
    use tempfile::TempDir;

    fn start(dir: &std::path::Path) -> String {
        let owner = crate::task::session::EngineIdentity::from_session_id(Some("conv"));
        let request = crate::task::session::StartRequest {
            name: Some("work"),
            description: None,
            project: "proj",
            owner: &owner,
            resume: &crate::task::resume::ResumeContext::default(),
        };
        match crate::task::session::start_session_as(
            dir,
            &request,
            crate::task::session::StartDecision::New,
        )
        .unwrap()
        {
            crate::task::session::StartOutcome::Created(s) => s.id,
            other => panic!("expected Created, got {other:?}"),
        }
    }

    /// A stale session is finished, and its unfinished tasks are abandoned and not listed twice.
    #[test]
    fn a_stale_session_is_finished_with_its_tasks_abandoned() {
        let dir = TempDir::new().unwrap();
        let id = start(dir.path());
        let t = task::add_task_for_session(dir.path(), "step", ParentSpec::Detached, &id).unwrap();
        let sessions = task::session::list_sessions_strict(dir.path()).unwrap();
        let tasks = task::list_tasks_strict(dir.path()).unwrap().into_vec();
        let limits = Limits::from_config(&TaskRetention {
            session_hours: Some(24),
            ..TaskRetention::default()
        });
        let later = SystemTime::now() + HOUR * 48;

        let stale = plan(&tasks, &sessions, &limits, later);

        assert_eq!(stale.len(), 1, "{stale:?}");
        assert!(matches!(&stale[0], Stale::Session { id: sid, .. } if *sid == id));
        let swept = apply(dir.path(), &stale, &limits, later);
        assert_eq!(swept.closed, 1, "{swept:?}");
        let after = task::load_task(dir.path(), &t.slug).unwrap();
        assert!(after.abandoned_at.is_some());
        assert_eq!(after.state, TaskState::Open, "the state is not changed");
        assert!(
            !task::session::load_existing_session(dir.path(), &id)
                .unwrap()
                .is_open()
        );
    }

    /// An abandoned task is kept with a note that names the rule, and is not deleted.
    #[test]
    fn an_abandoned_task_keeps_its_file_and_gets_a_note() {
        let dir = TempDir::new().unwrap();
        let id = start(dir.path());
        let t = task::add_task_for_session(dir.path(), "step", ParentSpec::Detached, &id).unwrap();
        let rule = "r".to_owned();
        let swept = apply(
            dir.path(),
            &[Stale::Task {
                slug: t.slug.clone(),
                rule,
            }],
            &limits(1, 1, 1),
            SystemTime::now() + HOUR * 48,
        );
        assert_eq!(swept.closed, 1);
        let after = task::load_task(dir.path(), &t.slug).unwrap();
        assert!(after.abandoned_at.is_some());
        assert!(after.notes.iter().any(|n| {
            n.text
                .contains("Abandoned by `llmenv clean`: open with no update for 2d")
        }));
    }

    /// A task that an agent updated after the plan is no longer stale, so the sweep leaves it.
    #[test]
    fn a_task_updated_after_the_plan_is_skipped() {
        let dir = TempDir::new().unwrap();
        let id = start(dir.path());
        let t = task::add_task_for_session(dir.path(), "step", ParentSpec::Detached, &id).unwrap();
        let stale = [Stale::Task {
            slug: t.slug.clone(),
            rule: "r".into(),
        }];
        let swept = apply(dir.path(), &stale, &limits(1, 1, 1), SystemTime::now());
        assert_eq!((swept.closed, swept.skipped), (0, 1), "{swept:?}");
        assert!(
            task::load_task(dir.path(), &t.slug)
                .unwrap()
                .abandoned_at
                .is_none()
        );
    }

    #[test]
    fn a_task_that_cannot_be_loaded_is_a_failure_and_the_sweep_goes_on() {
        let dir = TempDir::new().unwrap();
        let id = start(dir.path());
        let t = task::add_task_for_session(dir.path(), "step", ParentSpec::Detached, &id).unwrap();
        let swept = apply(
            dir.path(),
            &[
                Stale::Task {
                    slug: "missing".into(),
                    rule: "r".into(),
                },
                Stale::Task {
                    slug: t.slug.clone(),
                    rule: "r".into(),
                },
            ],
            &limits(1, 1, 1),
            SystemTime::now() + HOUR * 48,
        );
        assert_eq!(swept.closed, 1);
        assert_eq!(swept.failed.len(), 1);
        assert_eq!(swept.failed[0].0, "task missing");
    }
}
