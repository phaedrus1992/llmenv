use super::*;
use crate::memory::test_server::{FakeIcm, record};

fn parsed(value: serde_json::Value) -> RecallRecord {
    serde_json::from_value(value).unwrap()
}

fn merge(summary_id: Option<&str>) -> Merge {
    Merge {
        ids: vec!["a".into()],
        summary: "merged".into(),
        summary_id: summary_id.map(str::to_string),
    }
}

/// A store that holds one record `s` with the text `summary`.
async fn store_with(summary: &str) -> FakeIcm {
    let mut s = record("s", "t", "high", 0);
    s["summary"] = serde_json::json!(summary);
    FakeIcm::start(vec![s]).await
}

async fn run(icm: &FakeIcm, backup: &Backup) -> Restored {
    let state = tempfile::tempdir().unwrap();
    let out = restore(&icm.client(), backup, state.path()).await;
    out.unwrap()
}

fn backup(records: Vec<RecallRecord>, merges: Vec<Merge>) -> Backup {
    Backup::new("http://icm/".into(), records, merges)
}

fn backup_of_a(merges: Vec<Merge>) -> Backup {
    self::backup(vec![parsed(record("a", "t", "low", 100))], merges)
}

#[test]
fn a_join_is_seen_in_both_reply_forms() {
    let known: Excerpts = [("01A".to_string(), None)].into();
    for (reply, expected) in [
        ("Stored memory: 01B (+2 links)", false),
        ("ok:01B (+1 link)\nmore", false),
        ("ok:01A", true),
        ("Updated existing memory (similarity 0.97): 01Z", true),
        ("done", false),
    ] {
        assert_eq!(joined(reply, &known), expected, "{reply}");
    }
}

#[tokio::test]
async fn records_that_were_deleted_are_stored_again() {
    let mut full = record("a", "t", "low", 100);
    full["raw_excerpt"] = serde_json::json!("raw");
    let still = record("b", "t", "medium", 100);
    let icm = FakeIcm::start(vec![still.clone()]).await;
    let backup = self::backup(vec![parsed(full), parsed(still)], Vec::new());
    let out = run(&icm, &backup).await;
    assert_eq!((out.stored, out.failed), (1, 0));
    assert_eq!(out.lines.len(), 2, "{:?}", out.lines);
    assert!(out.lines[0].starts_with("[t] saved the present memories"));
    assert_eq!(out.lines[1], "[t] b: still in the store");
    let calls = icm.calls("icm_memory_store");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["content"], "text of a");
    assert_eq!(calls[0]["importance"], "low");
    assert_eq!(calls[0]["keywords"], serde_json::json!(["k"]));
    assert_eq!(calls[0]["raw_excerpt"], "raw");
}

#[tokio::test]
async fn a_summary_is_removed_only_when_its_id_and_its_text_match() {
    for (stored, id, removed) in [
        ("merged", Some("s"), true),
        ("merged, then edited", Some("s"), false),
        // Another memory with the same text as the summary.
        ("merged", Some("other"), false),
        ("merged", None, false),
    ] {
        let icm = store_with(stored).await;
        let out = run(&icm, &backup_of_a(vec![merge(id)])).await;
        assert_eq!(
            !icm.ids().contains(&"s".to_string()),
            removed,
            "{stored} {id:?}"
        );
        assert_eq!(out.stored, 1);
        let named = out.lines.iter().any(|l| l.contains("the summary stays"));
        assert_eq!(named, !removed && id.is_some(), "{:?}", out.lines);
        let possible = "[t] s: possibly the summary of this merge";
        let named = out.lines.iter().any(|l| l.starts_with(possible));
        assert_eq!(named, id.is_none(), "{:?}", out.lines);
    }
}

#[tokio::test]
async fn a_summary_that_cannot_be_removed_is_counted() {
    let icm = store_with("merged").await;
    icm.fail("icm_memory_forget");
    let out = run(&icm, &backup_of_a(vec![merge(Some("s"))])).await;
    assert_eq!((out.stored, out.failed), (1, 1));
    let named = "did not confirm the delete of the summary";
    assert!(out.lines.iter().any(|l| l.contains(named)), "{out:?}");
}

#[tokio::test]
async fn a_summary_that_somebody_made_critical_stays() {
    let icm = store_with("merged").await;
    icm.set("s", "importance", serde_json::json!("critical"));
    let backup = backup_of_a(vec![merge(Some("s"))]);
    run(&icm, &backup).await;
    assert!(icm.calls("icm_memory_forget").is_empty());
}

#[tokio::test]
async fn a_joined_record_and_a_failed_store_are_named() {
    let icm = store_with("text of a").await;
    icm.hide("s");
    let out = run(&icm, &backup_of_a(Vec::new())).await;
    assert_eq!(out.stored, 0);
    assert!(
        out.lines[0].contains("icm returned 0 of 1 memories"),
        "{:?}",
        out.lines
    );
    assert!(out.lines[1].contains("icm joined it"), "{:?}", out.lines);
    icm.fail("icm_memory_store");
    let out = run(&icm, &backup_of_a(Vec::new())).await;
    assert_eq!((out.stored, out.failed), (0, 1));
    assert!(
        out.lines[1].contains("did not confirm the store"),
        "{:?}",
        out.lines
    );
}

// The error text comes from the server, so it must not reach the terminal as it is.
#[tokio::test]
async fn a_topic_that_cannot_be_read_is_named_and_the_run_goes_on() {
    let icm = store_with("x").await;
    icm.fail("icm_memory_recall");
    let out = run(&icm, &backup_of_a(Vec::new())).await;
    assert_eq!((out.stored, out.failed), (0, 1));
    assert!(
        out.lines[0].starts_with("[t] cannot read or save the topic"),
        "{:?}",
        out.lines
    );
    assert!(!out.lines[0].contains('\u{1b}'), "{:?}", out.lines);
}

#[tokio::test]
async fn a_memory_with_the_same_text_is_named_and_nothing_is_stored() {
    let icm = store_with("text of a").await;
    let out = run(&icm, &backup_of_a(Vec::new())).await;
    assert_eq!((out.stored, out.failed), (0, 0));
    assert!(
        out.lines[0].ends_with("because memory s has the same text"),
        "{:?}",
        out.lines
    );
    assert!(icm.calls("icm_memory_store").is_empty());
}

// icm gives the newer memory the excerpt of the restored one.
#[tokio::test]
async fn an_excerpt_that_a_join_replaces_is_saved_first() {
    let mut a = record("a", "t", "low", 100);
    a["raw_excerpt"] = serde_json::json!("old");
    let backup = self::backup(vec![parsed(a)], Vec::new());
    // The store holds the text that the join gives, and the read before it saw other text.
    let mut newer = record("n", "t", "high", 0);
    newer["raw_excerpt"] = serde_json::json!("new");
    let before = Before {
        records: vec![parsed(newer.clone())],
        saved: Some("/s/before.json".into()),
    };
    newer["summary"] = serde_json::json!("text of a");
    let icm = FakeIcm::start(vec![newer]).await;
    let mut out = Restored::default();
    let records: Vec<&RecallRecord> = backup.records.iter().collect();
    restore_topic(&icm.client(), &[], &records, &before, &mut out).await;
    assert_eq!(out.stored, 0);
    assert!(
        out.lines[0].contains("joined it with memory n")
            && out.lines[0].ends_with("The old one is in /s/before.json"),
        "{:?}",
        out.lines
    );
}

#[tokio::test]
async fn the_present_memories_are_in_the_saved_file() {
    let icm = store_with("other text").await;
    let state = tempfile::tempdir().unwrap();
    let backup = backup_of_a(Vec::new());
    restore(&icm.client(), &backup, state.path()).await.unwrap();
    let dir = state.path().join("memory-backups");
    let file = std::fs::read_dir(dir).unwrap().next().unwrap().unwrap();
    let saved = Backup::read(&file.path()).unwrap();
    assert_eq!(saved.records.len(), 1);
    assert_eq!(saved.records[0].summary, "other text");
}

#[tokio::test]
async fn a_topic_that_cannot_be_saved_is_not_changed() {
    let icm = store_with("merged").await;
    let state = tempfile::tempdir().unwrap();
    std::fs::write(state.path().join("memory-backups"), "a file").unwrap();
    let backup = backup_of_a(vec![merge(Some("s"))]);
    let out = restore(&icm.client(), &backup, state.path()).await.unwrap();
    assert_eq!((out.stored, out.failed), (0, 1));
    assert_eq!(icm.ids(), ["s"]);
}

// With its automatic roll-up on, icm replaces the records of a topic after a store.
#[tokio::test]
async fn a_server_that_rolls_up_the_topic_stops_the_restore() {
    for note in [
        "Auto-consolidated topic 't' (exceeded 10 entries).",
        "Topic 't' queued for consolidation (exceeded 10 entries).",
    ] {
        let icm = store_with("other").await;
        icm.note_each_store(note);
        let records = ["a", "b", "c"].map(|id| parsed(record(id, "t", "low", 100)));
        let backup = self::backup(records.to_vec(), Vec::new());
        let out = run(&icm, &backup).await;
        assert_eq!((out.stored, out.failed), (0, 3), "{note}");
        assert_eq!(icm.calls("icm_memory_store").len(), 1);
        let last = out.lines.last().unwrap();
        assert!(
            last.contains("`auto_consolidate_enabled` to false"),
            "{last}"
        );
    }
}

// A model can answer with the text of one record, and icm then holds that text as the summary.
#[tokio::test]
async fn a_record_comes_back_when_its_text_is_the_removed_summary() {
    let icm = store_with("text of a").await;
    let mut merge = merge(Some("s"));
    merge.summary = "text of a".into();
    let state = tempfile::tempdir().unwrap();
    let backup = backup_of_a(vec![merge]);
    let out = restore(&icm.client(), &backup, state.path()).await;
    assert_eq!(out.unwrap().stored, 1);
    assert_eq!(icm.summaries(), ["text of a"]);
    assert!(!icm.ids().contains(&"s".to_string()));
    assert!(state.path().join("memory-backups").exists());
}

fn with_excerpt(id: &str, excerpt: Option<&str>) -> RecallRecord {
    RecallRecord {
        raw_excerpt: excerpt.map(str::to_string),
        ..parsed(record(id, "t", "low", 100))
    }
}

#[test]
fn a_same_text_with_another_excerpt_is_named() {
    let line = |now: Option<&str>| {
        same_text_line(&with_excerpt("a", Some("old")), &with_excerpt("b", now))
    };
    assert!(line(None).contains("only in the backup file"));
    assert!(line(Some("new")).contains("only in the backup file"));
    assert!(!line(Some("old")).contains("backup file"));
}

#[test]
fn a_join_says_where_the_old_excerpt_is() {
    let line = |record: Option<&str>, now: Option<RecallRecord>, had: Option<&str>| {
        let before = Before {
            records: now.into_iter().collect(),
            saved: Some("/s.json".into()),
        };
        let known: Excerpts = [("n".to_string(), had.map(str::to_string))].into();
        let reply = "Updated existing memory (similarity 0.97): n";
        joined_line(&with_excerpt("a", record), reply, &before, &known)
    };
    let present = |e: &str| Some(with_excerpt("n", Some(e)));
    let long = "x".repeat(2048);
    assert!(line(Some("a"), present("b"), Some("b")).ends_with("The old one is in /s.json"));
    assert!(line(Some("a"), present(&long), Some(&long)).ends_with("first part is in /s.json"));
    // The other memory came from the same restore.
    assert!(line(Some("a"), None, Some("b")).ends_with("backup file that you restore"));
    for same in [
        line(Some("b"), present("b"), Some("b")),
        line(None, present("b"), Some("b")),
        line(Some("a"), None, None),
    ] {
        assert!(!same.contains("replaced"), "{same}");
    }
}

proptest::proptest! {
    #[test]
    fn each_stored_id_reads_back(id in "[A-Za-z0-9-]{1,40}", links in 0usize..30) {
        for reply in [
            format!("Stored memory: {id} (+{links} links)\nNote: x: y"),
            format!("Stored memory: {id}"),
            format!("ok:{id}"),
            format!("Updated existing memory (similarity 0.97): {id}"),
        ] {
            proptest::prop_assert_eq!(stored_id(&reply), Some(id.clone()));
        }
    }

    #[test]
    fn any_store_reply_gives_one_word_or_none(reply in "\\PC{0,300}") {
        if let Some(id) = stored_id(&reply) {
            proptest::prop_assert!(!id.is_empty() && !id.contains(char::is_whitespace));
        }
    }
}
