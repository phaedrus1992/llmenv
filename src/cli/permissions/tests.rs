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

proptest! {
    // No proposal is a rule that auto mode drops.
    #[test]
    fn no_proposal_is_dropped_in_auto_mode(shape in "[a-z0-9/._ -]{0,40}") {
        if let Ok(rule) = propose_rule("Bash", &shape) {
            prop_assert!(!rule.starts_with("Bash(*"), "{}", rule);
            prop_assert!(!rule.starts_with("Bash(uv run *"), "{}", rule);
            for word in INTERPRETERS {
                prop_assert!(rule != format!("Bash({word} *)"), "{}", rule);
            }
        }
    }
}
