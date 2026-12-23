//! Tests of a whole prune pass against a fake icm server.

use super::*;
use crate::config::PruneAfter;
use crate::memory::test_server::{FakeIcm, record};

struct Case {
    icm: FakeIcm,
    state: tempfile::TempDir,
}

impl Case {
    async fn new(records: Vec<serde_json::Value>) -> Self {
        Self {
            icm: FakeIcm::start(records).await,
            state: tempfile::tempdir().unwrap(),
        }
    }

    async fn prune(&self, project: &str, dry_run: bool) -> anyhow::Result<PruneResult> {
        let never = (StopTime::never(), StopTime::never());
        self.prune_until(project, dry_run, never).await
    }

    async fn prune_until(
        &self,
        project: &str,
        dry_run: bool,
        stop: (StopTime, StopTime),
    ) -> anyhow::Result<PruneResult> {
        let global = ["team-p".to_string()];
        let pass = Pass {
            project,
            global_topics: &global,
            rule: Rule {
                ages: PruneAfter::default().ages()?,
                now: jiff::Timestamp::now(),
            },
            dry_run,
            state_dir: self.state.path(),
            stop_reads: stop.0,
            stop: stop.1,
        };
        prune(&self.icm.client(), &pass).await
    }

    fn backups(&self) -> usize {
        crate::memory::backup::usage(self.state.path()).unwrap().0
    }
}

fn records() -> Vec<serde_json::Value> {
    let mut used = record("used", "context-p", "low", 400);
    used["weight"] = serde_json::json!(0.4);
    vec![
        record("old-low", "context-p", "low", 31),
        record("new-low", "context-p", "low", 29),
        record("old-medium", "decisions-p", "medium", 91),
        record("mid-medium", "decisions-p", "medium", 60),
        record("old-high", "decisions-p", "high", 400),
        used,
        record("other", "context-q", "low", 400),
        record("shared", "preferences", "low", 400),
        record("global", "team-p", "low", 400),
    ]
}

#[tokio::test]
async fn only_old_unused_records_of_the_project_are_deleted() {
    let case = Case::new(records()).await;
    let result = case.prune("p", false).await.unwrap();
    assert_eq!(result.deleted.forgotten, 2);
    assert_eq!(result.total, 6);
    assert_eq!(result.protected_topics, 2);
    assert_eq!((result.young, result.weighty, result.important), (2, 1, 1));
    assert_eq!(
        case.icm.ids(),
        [
            "new-low",
            "mid-medium",
            "old-high",
            "used",
            "other",
            "shared",
            "global"
        ]
    );
    let backup = Backup::read(&result.backup.unwrap()).unwrap();
    assert_eq!(backup.server, Some(case.icm.client().display_url()));
    let saved: Vec<&str> = backup.records.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(saved, ["old-low", "old-medium"]);
}

#[tokio::test]
async fn all_projects_reads_every_topic_that_is_not_shared() {
    let case = Case::new(records()).await;
    case.prune("", false).await.unwrap();
    assert!(!case.icm.ids().contains(&"other".to_string()));
    assert!(case.icm.ids().contains(&"shared".to_string()));
    assert!(case.icm.ids().contains(&"global".to_string()));
}

#[tokio::test]
async fn a_dry_run_changes_nothing_and_writes_no_backup() {
    let case = Case::new(records()).await;
    let result = case.prune("p", true).await.unwrap();
    assert!(result.dry_run);
    assert_eq!(result.expired.len(), 2);
    assert_eq!(result.deleted.forgotten, 0);
    assert_eq!(case.icm.ids().len(), 9);
    assert!(case.icm.calls("icm_memory_forget").is_empty());
    assert_eq!(case.backups(), 0);
}

#[tokio::test]
async fn nothing_to_delete_writes_no_backup() {
    let case = Case::new(vec![record("a", "context-p", "low", 1)]).await;
    let result = case.prune("p", false).await.unwrap();
    assert_eq!(result.deleted.forgotten, 0);
    assert_eq!(case.backups(), 0);
}

#[tokio::test]
async fn a_failed_backup_stops_the_pass_before_the_first_delete() {
    let case = Case::new(records()).await;
    std::fs::write(case.state.path().join("memory-backups"), "").unwrap();
    let err = format!("{:#}", case.prune("p", false).await.unwrap_err());
    assert!(err.contains("Nothing was changed"), "{err}");
    assert!(case.icm.calls("icm_memory_forget").is_empty());
}

#[tokio::test]
async fn a_failed_read_deletes_nothing() {
    let case = Case::new(records()).await;
    case.icm.fail("icm_memory_recall");
    let err = case.prune("p", false).await.unwrap_err().to_string();
    assert!(err.contains("Nothing was deleted"), "{err}");
    assert!(case.icm.calls("icm_memory_forget").is_empty());
}

#[tokio::test]
async fn a_failed_delete_is_counted() {
    let case = Case::new(records()).await;
    case.icm.fail("icm_memory_forget");
    let result = case.prune("p", false).await.unwrap();
    assert_eq!((result.expired.len(), result.deleted.forgotten), (2, 0));
    assert_eq!((result.deleted.failed, result.deleted.errors.len()), (2, 2));
}

// Each failed call can take the whole timeout while the shell prompt waits.
#[tokio::test]
async fn repeated_failures_end_the_pass() {
    let many = (0..10).map(|n| record(&format!("r{n}"), "context-p", "low", 40));
    let case = Case::new(many.collect()).await;
    case.icm.fail("icm_memory_forget");
    let result = case.prune("p", false).await.unwrap();
    assert_eq!(case.icm.calls("icm_memory_forget").len(), 3);
    assert_eq!(result.deleted.failed, 10);
}

#[tokio::test]
async fn a_pass_after_its_stop_time_reads_and_deletes_nothing() {
    let over = || StopTime::after(std::time::Duration::ZERO);
    let case = Case::new(records()).await;
    let stop = (over(), over());
    let result = case.prune_until("p", false, stop).await.unwrap();
    assert_eq!((result.late_topics, result.total), (2, 0));

    // The reads took the whole time, so a backup file would hold no deleted record.
    let stop = (StopTime::never(), over());
    let result = case.prune_until("p", false, stop).await.unwrap();
    assert_eq!((result.expired.len(), result.deleted.late), (2, 2));
    assert_eq!((result.backup, case.backups()), (None, 0));

    let read = crate::memory::read::read_topic(&case.icm.client(), "context-p").await;
    let old: Vec<Expired> = read
        .unwrap()
        .into_iter()
        .map(|record| Expired { record, days: 40 })
        .collect();
    let deleted = delete::delete(&case.icm.client(), &old, over()).await;
    assert_eq!((deleted.late, deleted.failed), (old.len(), 0));
    assert!(case.icm.calls("icm_memory_forget").is_empty());
}

// icm joins a new memory with one that is almost the same, and keeps the old id.
#[tokio::test]
async fn a_record_that_changed_after_the_first_read_is_kept() {
    let case = Case::new(records()).await;
    let old: Vec<Expired> = crate::memory::read::read_topic(&case.icm.client(), "context-p")
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.id == "old-low" || r.id == "used")
        .map(|record| Expired { record, days: 40 })
        .collect();
    case.icm
        .set("old-low", "summary", serde_json::json!("joined text"));
    let deleted = delete::delete(&case.icm.client(), &old, StopTime::never()).await;
    assert_eq!(
        (deleted.forgotten, deleted.changed, deleted.failed),
        (1, 1, 0)
    );
    assert_eq!(deleted.late, 0);
    assert!(case.icm.ids().contains(&"old-low".to_string()));
}

#[tokio::test]
async fn a_topic_that_cannot_be_read_again_loses_no_record() {
    let topics = ["a", "b", "c", "d"].map(|t| record(t, &format!("context-{t}"), "low", 40));
    let case = Case::new(topics.to_vec()).await;
    let client = case.icm.client();
    let mut old = Vec::new();
    for t in ["a", "b", "c", "d"] {
        let read = crate::memory::read::read_topic(&client, &format!("context-{t}")).await;
        old.extend(read.unwrap());
    }
    let old: Vec<Expired> = old
        .into_iter()
        .map(|record| Expired { record, days: 40 })
        .collect();
    case.icm.fail("icm_memory_recall");
    // One failed read does not end the pass.
    let deleted = delete::delete(&client, &old[..2], StopTime::never()).await;
    assert_eq!((deleted.failed, deleted.errors.len()), (2, 2));
    // The third one does, so the fourth topic is not tried.
    let deleted = delete::delete(&client, &old, StopTime::never()).await;
    assert_eq!((deleted.failed, deleted.errors.len()), (4, 3));
    assert_eq!(case.icm.ids().len(), 4);
}

#[tokio::test]
async fn records_that_prune_cannot_place_are_kept_and_counted() {
    let mut no_weight = record("no-weight", "context-p", "low", 400);
    no_weight["weight"] = serde_json::Value::Null;
    let odd = record("odd", "context-p", "urgent", 400);
    let case = Case::new(vec![no_weight, odd]).await;
    let result = case.prune("p", false).await.unwrap();
    assert_eq!((result.no_data, result.unknown), (1, 1));
    assert_eq!(case.icm.ids(), ["no-weight", "odd"]);
}

#[tokio::test]
async fn a_record_that_the_backup_cannot_hold_is_kept() {
    let mut long = record("long", "context-p", "low", 400);
    long["raw_excerpt"] = serde_json::json!("x".repeat(2048));
    long["raw_excerpt_bytes"] = serde_json::json!(6000);
    let case = Case::new(vec![long]).await;
    let result = case.prune("p", false).await.unwrap();
    assert_eq!(result.long_excerpt, 1);
    assert_eq!(case.icm.ids(), ["long"]);
}

#[tokio::test]
async fn the_topics_of_a_project_with_a_longer_name_are_kept() {
    let case = Case::new(vec![
        record("own", "context-p", "low", 400),
        record("theirs", "context-my-p", "low", 400),
        record("also-theirs", "web-fetch-my-p", "low", 400),
    ])
    .await;
    case.prune("p", false).await.unwrap();
    assert_eq!(case.icm.ids(), ["theirs", "also-theirs"]);
}

#[tokio::test]
async fn a_partial_read_is_named_and_the_rest_is_still_judged() {
    let case = Case::new(records()).await;
    case.icm.hide("new-low");
    let result = case.prune("p", false).await.unwrap();
    assert_eq!(result.deleted.forgotten, 2);
    let note = result.unread_note.unwrap();
    assert!(note.starts_with("1 more memories in 1 topic(s)"), "{note}");
}

#[test]
fn retention_blocks_the_prune_and_names_the_new_key() {
    let entry: crate::config::Memory =
        serde_yaml::from_str("{server_host: h, port: 1, retention: {episodic: 1d}}").unwrap();
    let err = ensure_retention_unset(Some(&entry))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Nothing was deleted"), "{err}");
    assert!(
        err.contains("prune_after: { low: 30d, medium: 90d }"),
        "{err}"
    );
    let plain: crate::config::Memory = serde_yaml::from_str("{server_host: h, port: 1}").unwrap();
    ensure_retention_unset(Some(&plain)).unwrap();
    ensure_retention_unset(None).unwrap();
}

#[test]
fn a_folder_without_a_project_name_is_refused_unless_all_projects_is_given() {
    let one = PruneMode::default();
    let all = PruneMode {
        all_projects: true,
        ..one
    };
    let root = Path::new("/");
    assert!(pass_project(one, root).is_err());
    assert_eq!(pass_project(all, root).unwrap(), "");
    let tmp = tempfile::tempdir().unwrap();
    let odd = tmp.path().join("--");
    std::fs::create_dir(&odd).unwrap();
    let err = pass_project(one, &odd).unwrap_err().to_string();
    assert!(err.contains("give --all-projects"), "{err}");
}
