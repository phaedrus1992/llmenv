#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test fails loudly when its fixture cannot be set up"
)]

use super::*;
use proptest::prelude::*;
use std::io::Cursor;

fn record(tool: &str, outcome: &str, target: &str) -> String {
    serde_json::json!({
        "kind": "notification",
        "tool_name": tool,
        "fields": {"permission": {"mode": "auto", "outcome": outcome, "target": target}},
    })
    .to_string()
}

fn summary_of(lines: &[String]) -> Summary {
    summarize(Cursor::new(lines.join("\n"))).expect("a cursor read cannot fail")
}

#[test]
fn equal_events_are_counted_together_and_other_lines_are_ignored() {
    let lines = [
        record("Bash", "prompted", "git status"),
        record("Bash", "prompted", "git status"),
        record("Bash", "denied", "git status"),
        r#"{"kind":"tool_use","tool_name":"Bash","fields":{}}"#.to_owned(),
    ];
    let summary = summary_of(&lines);
    assert_eq!(summary.groups.len(), 2);
    let prompted = Group {
        outcome: "prompted".into(),
        tool: "Bash".into(),
        target: "git status".into(),
    };
    assert_eq!(summary.groups[&prompted], 2);
    assert_eq!(summary.unreadable, 0);
}

#[test]
fn a_line_with_the_mark_and_broken_json_is_counted_not_dropped() {
    let summary = summary_of(&["{\"permission\": ".to_owned()]);
    assert!(summary.groups.is_empty());
    assert_eq!(summary.unreadable, 1);
}

#[test]
fn a_bash_shape_gets_a_narrow_rule() {
    assert_eq!(
        propose_rule("Bash", "git status").unwrap(),
        "Bash(git status *)"
    );
    assert_eq!(
        propose_rule("Bash", "bash /cfg/skills/s/scripts/x.sh").unwrap(),
        "Bash(bash /cfg/skills/s/scripts/x.sh *)"
    );
}

#[test]
fn a_shape_that_auto_mode_drops_gets_no_rule() {
    for shape in ["", "bash", "python3", "uv run"] {
        assert!(propose_rule("Bash", shape).is_err(), "{shape:?}");
    }
    for tool in ["Agent", "Monitor", "Edit", "Write", "mcp__x__y"] {
        assert!(propose_rule(tool, "x").is_err(), "{tool}");
    }
}

#[test]
fn a_read_proposal_needs_an_absolute_plain_path() {
    assert_eq!(propose_rule("Read", "/a/b.md").unwrap(), "Read(//a/b.md)");
    assert!(propose_rule("Read", "a/b.md").is_err());
    assert!(propose_rule("Read", "/a/*.md").is_err());
}

#[test]
fn the_report_lists_the_most_frequent_group_first_and_ends_with_the_notice() {
    let mut lines = vec![record("Bash", "denied", "gh pr")];
    lines.extend((0..3).map(|_| record("Bash", "prompted", "git status")));
    let text = render(&summary_of(&lines), Path::new("/log"));
    let first = text.find("git status").expect("git status is listed");
    let second = text.find("gh pr").expect("gh pr is listed");
    assert!(first < second, "{text}");
    assert!(text.contains("proposed: Bash(git status *)"), "{text}");
    assert!(text.ends_with("from this report."), "{text}");
}

#[test]
fn an_empty_log_says_why_it_holds_no_events() {
    let text = render(&Summary::default(), Path::new("/log"));
    assert!(text.contains("No permission events in /log"), "{text}");
}

#[test]
fn a_target_with_control_characters_is_printed_without_them() {
    let lines = [record("Bash", "denied", "git\u{1b}[31m status")];
    let text = render(&summary_of(&lines), Path::new("/log"));
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

#[test]
fn a_one_word_shape_gets_no_proposal_because_it_covers_every_use_of_the_program() {
    for shape in ["curl", "rm", "git"] {
        let reason = propose_rule("Bash", shape).unwrap_err();
        assert!(reason.contains("one word"), "{shape}: {reason}");
    }
}

#[test]
fn a_record_with_no_target_says_so_and_prints_a_marker() {
    assert!(
        propose_rule("Bash", "")
            .unwrap_err()
            .contains("no command or path")
    );
    assert!(
        propose_rule("Read", "")
            .unwrap_err()
            .contains("no command or path")
    );
    let lines = [record("Read", "prompted", "")];
    let text = render(&summary_of(&lines), Path::new("/log"));
    assert!(text.contains(MISSING), "{text}");
}

#[test]
fn a_permission_record_with_a_bad_shape_is_counted_with_its_line_number() {
    let no_outcome = serde_json::json!({
        "tool_name": "Bash", "fields": {"permission": {"target": "git status"}},
    })
    .to_string();
    let no_tool = serde_json::json!({
        "fields": {"permission": {"outcome": "denied", "target": "git status"}},
    })
    .to_string();
    let summary = summary_of(&[record("Bash", "denied", "git status"), no_outcome, no_tool]);
    assert_eq!(summary.groups.len(), 1);
    assert_eq!(summary.unreadable, 2);
    assert_eq!(summary.first_unreadable.as_ref().map(|(n, _)| *n), Some(2));
}

#[test]
fn a_line_that_is_not_utf8_does_not_end_the_report() {
    let mut bytes = record("Bash", "denied", "git status").into_bytes();
    bytes.extend_from_slice(b"\n{\"permission\": \xff\xfe\n");
    bytes.extend_from_slice(record("Bash", "denied", "git status").as_bytes());
    let summary = summarize(Cursor::new(bytes)).unwrap();
    assert_eq!(summary.groups.values().sum::<u64>(), 2);
    assert_eq!(summary.unreadable, 1);
}

#[test]
fn the_skipped_notice_shows_even_when_no_valid_event_remains() {
    let summary = summary_of(&["{\"permission\": ".to_owned()]);
    let text = render(&summary, Path::new("/log"));
    assert!(text.contains("No permission events in /log"), "{text}");
    assert!(text.contains("Skipped 1 line(s)"), "{text}");
    assert!(text.contains("first is line 1"), "{text}");
}

/// The line that the session log holds for a permission event, built by the real writer.
fn written_line(event: crate::hook_run::HookEvent, tool: &str, command: &str) -> String {
    let payload = serde_json::json!({
        "tool_name": tool,
        "permission_mode": "auto",
        "tool_input": {"command": command},
    });
    let fields = crate::hook_run::log_content::event_fields(event, &payload);
    serde_json::json!({"tool_name": tool, "fields": fields}).to_string()
}

#[test]
fn a_record_that_the_hook_writes_is_read_back_by_the_report() {
    use crate::hook_run::HookEvent;
    let denied = written_line(
        HookEvent::PermissionDenied,
        "Bash",
        "gh pr merge 9 --repo a/b",
    );
    let group = classify(&denied).unwrap().unwrap();
    assert_eq!(
        (
            group.outcome.as_str(),
            group.tool.as_str(),
            group.target.as_str()
        ),
        ("denied", "Bash", "gh pr")
    );
    let prompted = written_line(HookEvent::PermissionRequest, "Bash", "git status");
    assert_eq!(classify(&prompted).unwrap().unwrap().outcome, "prompted");
    assert_eq!(propose_rule("Bash", "gh pr").unwrap(), "Bash(gh pr *)");
}

#[test]
fn a_wrapper_an_executing_subcommand_and_a_glob_path_get_no_proposal() {
    for shape in [
        "sudo bash",
        "env python3",
        "npm run",
        "cargo run",
        "docker exec",
        "bash /cfg/*.sh",
        "curl https://u:p@h",
        "python3 relative.py",
    ] {
        assert!(propose_rule("Bash", shape).is_err(), "{shape}");
    }
}

#[test]
fn the_outcome_of_a_record_is_never_printed_raw() {
    let line = serde_json::json!({
        "tool_name": "Bash",
        "fields": {"permission": {"outcome": "denied\u{1b}[31m", "target": "git status"}},
    })
    .to_string();
    assert!(classify(&line).is_err());
}

#[test]
fn suggest_report_reads_a_log_file_and_names_a_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("session-log.jsonl");
    std::fs::write(&log, record("Bash", "prompted", "git status")).unwrap();
    let text = suggest_report(Some(&log)).unwrap();
    assert!(text.contains("git status"), "{text}");
    let err = suggest_report(Some(&dir.path().join("nope.jsonl"))).unwrap_err();
    assert!(format!("{err:#}").contains("no session log"), "{err:#}");
}

proptest! {
    // Every line with the record mark is counted once: as an event, or as unreadable.
    #[test]
    fn every_marked_line_is_counted_once(
        lines in proptest::collection::vec(
            prop_oneof![
                Just(record("Bash", "denied", "git status")),
                Just(record("Read", "prompted", "/a/b")),
                Just("{\"permission\": ".to_owned()),
                Just("plain text".to_owned()),
                Just(String::new()),
            ],
            0..20,
        )
    ) {
        let marked = lines.iter().filter(|l| l.contains(RECORD_MARK)).count() as u64;
        let summary = summarize(Cursor::new(lines.join("\n"))).unwrap();
        prop_assert_eq!(summary.groups.values().sum::<u64>() + summary.unreadable, marked);
    }

    // A line of any text never panics the reader.
    #[test]
    fn a_line_of_any_text_never_panics(text in "\\PC{0,80}") {
        let _ = classify(&text);
        let _ = summarize(Cursor::new(format!("{text} \"permission\"")));
    }

    // A Read proposal needs an absolute path with no pattern character. Edit tools and `Agent`
    // never get a proposal.
    #[test]
    fn a_read_proposal_holds_a_plain_absolute_path(target in "[ -~]{0,30}") {
        if let Ok(rule) = propose_rule("Read", &target) {
            let has_pattern = target.contains(['*', '?', '[', ']', '{', '}', '(', ')']);
            prop_assert!(target.starts_with('/'));
            prop_assert!(!has_pattern);
            prop_assert!(rule.starts_with("Read(/"));
        }
        for tool in ["Edit", "Write", "MultiEdit", "NotebookEdit", "Agent", "Monitor"] {
            prop_assert!(propose_rule(tool, &target).is_err());
        }
    }

    // The report holds no control character but the newline, whatever the log held.
    #[test]
    fn the_report_holds_no_control_character(tool in "\\PC{0,10}", target in "\\PC{0,20}") {
        let mut summary = Summary::default();
        summary.groups.insert(
            Group { outcome: "denied".into(), tool, target },
            1,
        );
        let text = render(&summary, Path::new("/log"));
        prop_assert!(text.chars().all(|c| !c.is_control() || c == '\n'), "{:?}", text);
    }

    // A proposal names a program and one more word, and is never a rule that auto mode drops.
    #[test]
    fn no_proposal_is_dropped_in_auto_mode(shape in "[a-z0-9/._ -]{0,40}") {
        if let Ok(rule) = propose_rule("Bash", &shape) {
            prop_assert!(!rule.starts_with("Bash(*"), "{}", rule);
            prop_assert!(!rule.starts_with("Bash(uv run *"), "{}", rule);
            let inner = rule.trim_start_matches("Bash(").trim_end_matches(" *)");
            prop_assert!(inner.split(' ').count() >= 2, "{}", rule);
        }
    }
}
