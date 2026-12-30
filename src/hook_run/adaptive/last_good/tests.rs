use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;

use super::*;

const NOW: i64 = 1_000_000;
const DAY: i64 = 24 * 3600;

fn open_at(dir: &Path, url: &str, project: &str, tag: &str, now: i64) -> LastGood {
    let queries = vec![tag.to_string()];
    LastGood::open(dir, url, Some(project), &queries, None, now).unwrap()
}

fn open(dir: &Path, now: i64) -> LastGood {
    open_at(dir, "http://a", "p", "q", now)
}

fn served(good: &mut LastGood) -> (Option<String>, String, Vec<String>) {
    let wake = good.wake_or_saved(Err(anyhow::anyhow!("down"))).ok();
    let project = good.project_or_saved(String::new(), Some(false));
    let mut budget = RecallBudget::new(1000, BTreeSet::new());
    let answers = ScopeAnswers {
        answered: Vec::new(),
        missed: vec!["q".to_string()],
    };
    good.scope(answers, &mut budget);
    (wake, project, budget.kept_keys())
}

fn save_scope(good: &mut LastGood, texts: &[&str]) {
    let records = texts.iter().map(|t| Recalled::from_text(t)).collect();
    let answers = ScopeAnswers {
        answered: vec![("q".to_string(), records)],
        missed: Vec::new(),
    };
    good.scope(answers, &mut RecallBudget::new(1000, BTreeSet::new()));
}

fn save_all(dir: &Path, now: i64) {
    let mut good = open(dir, now);
    good.wake_or_saved(Ok("wake".to_string())).unwrap();
    good.project_or_saved("own".to_string(), Some(true));
    save_scope(&mut good, &["[t] one"]);
    good.finish();
}

#[test]
fn a_saved_start_is_served_up_to_the_age_limit_and_no_longer() {
    let dir = tempfile::tempdir().unwrap();
    save_all(dir.path(), NOW);
    let (wake, project, scope) = served(&mut open(dir.path(), NOW + DAY));
    assert_eq!((wake.as_deref(), project.as_str()), (Some("wake"), "own"));
    assert_eq!(scope, vec![Recalled::from_text("[t] one").id]);
    for now in [NOW + DAY + 1, NOW - 1] {
        let got = served(&mut open(dir.path(), now));
        assert_eq!(got, (None, String::new(), Vec::new()), "now {now}");
    }
}

#[test]
fn a_different_server_project_or_scope_set_has_its_own_file() {
    let dir = tempfile::tempdir().unwrap();
    save_all(dir.path(), NOW);
    for (url, project, tag) in [
        ("http://b", "p", "q"),
        ("http://a", "x", "q"),
        ("http://a", "p", "r"),
    ] {
        let mut other = open_at(dir.path(), url, project, tag, NOW);
        assert!(served(&mut other).0.is_none(), "{url} {project} {tag}");
    }
}

#[test]
fn an_age_of_0_turns_the_file_off_and_deletes_its_own_copy_only() {
    let dir = tempfile::tempdir().unwrap();
    save_all(dir.path(), NOW);
    let own = open(dir.path(), NOW).path;
    let other = open_at(dir.path(), "http://b", "p", "q", NOW).path;
    std::fs::write(&other, "{}").unwrap();
    let queries = vec!["q".to_string()];
    let off = LastGood::open(dir.path(), "http://a", Some("p"), &queries, Some(0), NOW);
    assert!(off.is_none());
    assert!(!own.exists() && other.exists());
}

#[test]
fn a_copy_too_large_to_read_again_does_not_replace_the_older_one() {
    let dir = tempfile::tempdir().unwrap();
    save_all(dir.path(), NOW);
    let mut good = open(dir.path(), NOW);
    let large = " ".repeat(usize::try_from(MAX_FILE_BYTES).unwrap());
    good.wake_or_saved(Ok(large)).unwrap();
    good.finish();
    assert_eq!(
        served(&mut open(dir.path(), NOW)).0.as_deref(),
        Some("wake")
    );
}

#[test]
fn the_file_is_owner_only_and_an_answer_replaces_its_own_part_only() {
    let dir = tempfile::tempdir().unwrap();
    save_all(dir.path(), NOW);
    let mut good = open(dir.path(), NOW + 60);
    good.project_or_saved(String::new(), Some(true));
    let path = good.path.clone();
    good.finish();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let mut after = open(dir.path(), NOW + 60);
    let (wake, project, _) = served(&mut after);
    assert_eq!(project, "", "an empty answer is an answer");
    assert_eq!(wake.as_deref(), Some("wake"));
}

#[test]
fn a_record_that_icm_cut_short_is_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut good = open(dir.path(), NOW);
    let cut = format!("[t] half {CUT_MARKER}");
    save_scope(&mut good, &[&cut, "[t] whole"]);
    good.finish();
    let (_, _, scope) = served(&mut open(dir.path(), NOW));
    assert_eq!(scope, vec![Recalled::from_text("[t] whole").id]);
}

#[test]
fn a_corrupt_a_large_and_a_wrong_version_file_count_as_no_file() {
    let dir = tempfile::tempdir().unwrap();
    save_all(dir.path(), NOW);
    let path = open(dir.path(), NOW).path;
    let large = " ".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() + 1);
    let old = r#"{"version":0,"wake":{"at":1000000,"text":"x"},"project":null,"scope":{}}"#;
    for body in ["not json", &large, old] {
        std::fs::write(&path, body).unwrap();
        let got = served(&mut open(dir.path(), NOW));
        assert!(got.0.is_none(), "{}", body.len());
    }
}

#[test]
fn a_save_deletes_old_copies_and_keeps_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let past = SystemTime::now() - Duration::from_secs(8 * DAY.unsigned_abs());
    let old = dir.path().join(format!("{PREFIX}dead.json"));
    let other = dir.path().join("ledger.json");
    let recent = dir.path().join(format!("{PREFIX}beef.json"));
    std::fs::write(&recent, "{}").unwrap();
    let file = std::fs::File::options().write(true).open(&recent).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(2 * DAY.unsigned_abs()))
        .unwrap();
    for path in [&old, &other] {
        std::fs::write(path, "{}").unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(past).unwrap();
    }
    save_all(dir.path(), NOW);
    assert!(!old.exists() && other.exists() && recent.exists());
}

#[test]
fn the_notice_counts_minutes_below_2_hours_and_hours_from_there() {
    assert!(notice(60).contains("is 1 minute old"));
    assert!(notice(2 * HOUR_SECS - 1).contains("is 119 minutes old"));
    assert!(notice(2 * HOUR_SECS).contains("is 2 hours old"));
    assert!(notice(14 * HOUR_SECS).contains("is 14 hours old"));
}

#[test]
fn a_copy_of_a_few_thousand_bytes_is_saved_and_served() {
    let dir = tempfile::tempdir().unwrap();
    let text = "x".repeat(10_000);
    let mut good = open(dir.path(), NOW);
    good.wake_or_saved(Ok(text.clone())).unwrap();
    good.finish();
    assert_eq!(served(&mut open(dir.path(), NOW)).0, Some(text));
}

#[test]
fn a_copy_of_exactly_the_size_limit_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("copy.json");
    let file = |len: usize| File {
        version: VERSION,
        wake: Some(Text {
            at: NOW,
            text: "x".repeat(len),
        }),
        ..File::default()
    };
    let empty = serde_json::to_vec(&file(0)).unwrap().len();
    let room = usize::try_from(MAX_FILE_BYTES).unwrap() - empty;
    write(&path, &file(room)).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_FILE_BYTES);
    assert!(write(&path, &file(room + 1)).is_err());
}

#[test]
fn a_saved_scope_set_counts_as_served_only_when_it_adds_a_record() {
    let dir = tempfile::tempdir().unwrap();
    let mut good = open(dir.path(), NOW);
    save_scope(&mut good, &["[t] one"]);
    good.finish();
    let mut after = open(dir.path(), NOW);
    let missed = || ScopeAnswers {
        answered: Vec::new(),
        missed: vec!["q".to_string()],
    };
    let sent = BTreeSet::from([Recalled::from_text("[t] one").id]);
    after.scope(missed(), &mut RecallBudget::new(1000, sent));
    assert_eq!(after.oldest_served, None);
    after.scope(missed(), &mut RecallBudget::new(1000, BTreeSet::new()));
    assert_eq!(after.oldest_served, Some(NOW));
}
