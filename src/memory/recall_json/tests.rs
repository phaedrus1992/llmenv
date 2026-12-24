use super::*;
use proptest::prelude::*;

/// A reply that icm 0.11.5 gave for a two-record recall, with the advisory line it can add.
const CAPTURED: &str = r#"[{"id":"01JB7Q","topic":"decisions-llmenv","summary":"Use JSON recall","importance":"high","weight":0.95,"keywords":["icm","json"],"related_ids":["01JB7R"],"created_at":"2026-10-22T10:00:00+00:00","updated_at":"2026-10-22T10:00:00+00:00","score":0.912,"bm25":4.2},{"id":"01JB7R","topic":"context-llmenv","summary":"Prune reads importance","importance":"low","weight":0.4,"keywords":[],"related_ids":[],"created_at":"2026-10-21T10:00:00+00:00","updated_at":"2026-10-21T10:00:00+00:00"}]
[icm: 2 memories]"#;

#[test]
fn parse_reads_a_captured_reply_in_rank_order() {
    let records = parse(CAPTURED).unwrap();
    assert_eq!(
        records,
        vec![
            RecallRecord {
                id: "01JB7Q".into(),
                topic: "decisions-llmenv".into(),
                summary: "Use JSON recall".into(),
                importance: "high".into(),
                keywords: vec!["icm".into(), "json".into()],
                weight: Some(0.95),
                created_at: Some("2026-10-22T10:00:00+00:00".into()),
                updated_at: Some("2026-10-22T10:00:00+00:00".into()),
                ..RecallRecord::default()
            },
            RecallRecord {
                id: "01JB7R".into(),
                topic: "context-llmenv".into(),
                summary: "Prune reads importance".into(),
                importance: "low".into(),
                keywords: vec![],
                weight: Some(0.4),
                created_at: Some("2026-10-21T10:00:00+00:00".into()),
                updated_at: Some("2026-10-21T10:00:00+00:00".into()),
                ..RecallRecord::default()
            },
        ]
    );
}

#[test]
fn parse_reads_an_empty_list_as_no_records() {
    assert_eq!(parse("[]"), Ok(vec![]));
    assert_eq!(parse("  []\n"), Ok(vec![]));
}

#[test]
fn parse_refuses_a_text_reply_and_names_the_upgrade() {
    let err = parse("--- 01JB7Q ---\n  topic: t\n").unwrap_err();
    assert!(matches!(err, RecallJsonError::NotAList { .. }), "{err:?}");
    let text = err.to_string();
    assert!(
        !text.contains("01JB7Q"),
        "the error must not echo the reply: {text}"
    );
    assert!(
        text.contains("Fix: upgrade icm to 0.11.5 or later"),
        "{text}"
    );
}

#[test]
fn an_empty_reply_names_the_server_check_not_an_upgrade() {
    let err = parse("  ").unwrap_err();
    assert_eq!(err, RecallJsonError::Empty);
    assert!(err.to_string().contains("llmenv doctor"), "{err}");
    assert!(!err.to_string().contains("upgrade"), "{err}");
}

#[test]
fn a_cut_off_list_is_named_as_cut_off() {
    let err = parse(r#"[{"id":"a","topic":"t","summ"#).unwrap_err();
    let RecallJsonError::CutOff { bytes, .. } = err else {
        unreachable!("want CutOff, got {err:?}");
    };
    assert_eq!(bytes, 28);
}

#[test]
fn parse_names_the_record_that_has_no_id_by_its_fields() {
    let err = parse(r#"[{"topic":"t","summary":"secret text","importance":"low"}]"#).unwrap_err();
    assert_eq!(
        err,
        RecallJsonError::BadRecord {
            index: 0,
            reason: "missing field `id`".into(),
            shape: "an object with the fields [importance, summary, topic]".into(),
        }
    );
    assert!(!err.to_string().contains("secret text"), "{err}");
}

#[test]
fn parse_refuses_a_record_that_is_not_an_object() {
    let good = r#"{"id":"a","topic":"t","summary":"s","importance":"low"}"#;
    let err = parse(&format!("[{good}, 7]")).unwrap_err();
    assert!(
        matches!(&err, RecallJsonError::BadRecord { index: 1, shape, .. } if shape == "a number"),
        "{err:?}"
    );
}

#[test]
fn a_reply_that_is_not_a_list_never_echoes_its_text() {
    let err = parse("MARK-memory text that is not a list").unwrap_err();
    assert!(matches!(err, RecallJsonError::NotAList { .. }), "{err:?}");
    assert!(!err.to_string().contains("MARK"), "{err}");
    assert!(err.to_string().contains("Fix:"), "{err}");
}

fn arb_record() -> impl Strategy<Value = RecallRecord> {
    (
        "[a-zA-Z0-9]{1,12}",
        "\\PC{0,20}",
        "\\PC{0,40}",
        prop::sample::select(vec!["critical", "high", "medium", "low"]),
        prop::collection::vec("\\PC{0,8}", 0..3),
        // icm sends a weight with three decimals.
        prop::option::of((0u32..=1000).prop_map(|n| f64::from(n) / 1000.0)),
        prop::option::of("\\PC{0,20}"),
        prop::option::of("\\PC{0,20}"),
        prop::option::of(any::<u64>()),
    )
        .prop_map(
            |(id, topic, summary, importance, keywords, weight, date, raw_excerpt, bytes)| {
                RecallRecord {
                    id,
                    topic,
                    summary,
                    importance: importance.to_string(),
                    keywords,
                    weight,
                    created_at: date.clone(),
                    updated_at: date,
                    raw_excerpt,
                    raw_excerpt_bytes: bytes,
                }
            },
        )
}

proptest! {
    /// Any list of records reads back field for field, whatever follows the list.
    #[test]
    fn parse_round_trips_every_field(
        records in prop::collection::vec(arb_record(), 0..6),
        tail in "(\n\\[icm: [a-z ]{0,20}\\])?",
    ) {
        let values: Vec<serde_json::Value> = records
            .iter()
            .map(|r| {
                let mut value = serde_json::to_value(r).unwrap();
                value["score"] = 0.1.into();
                value["related_ids"] = serde_json::json!(["x"]);
                value
            })
            .collect();
        let body = format!("{}{tail}", serde_json::Value::Array(values));
        prop_assert_eq!(parse(&body).unwrap(), records);
    }

    /// A blank id is refused at its index.
    #[test]
    fn a_blank_id_is_refused_at_its_index(blank in "[ \t\n]{0,4}", before in 0usize..3) {
        let good = serde_json::json!({"id": "a", "topic": "t", "summary": "s", "importance": "low"});
        let mut values = vec![good; before];
        values.push(serde_json::json!({"id": blank, "topic": "t", "summary": "s", "importance": "low"}));
        let err = parse(&serde_json::Value::Array(values).to_string()).unwrap_err();
        prop_assert!(
            matches!(&err, RecallJsonError::BadRecord { index, .. } if *index == before),
            "{:?}", err
        );
    }

    /// Any text reads or fails, and a failure never echoes the reply, so memory text cannot reach
    /// an error line (#3508).
    #[test]
    fn parse_never_panics_and_never_echoes_the_reply(body in "\\PC{0,300}") {
        let marked = format!("MARK{body}");
        if let Err(e) = parse(&marked) {
            prop_assert!(!e.to_string().contains("MARK"), "{e}");
        }
    }

}

proptest! {
    /// No strict prefix of a complete reply list reads as a shorter list. A cut reply is an error,
    /// so a caller never stores a partial list as if it were whole (#3508).
    #[test]
    fn a_cut_reply_list_never_reads_as_a_shorter_list(
        count in 1usize..4,
        text in "[a-z]{1,8}",
    ) {
        let values: Vec<serde_json::Value> = (0..count)
            .map(|i| serde_json::json!({
                "id": format!("id{i}"),
                "topic": text.clone(),
                "summary": text.clone(),
                "importance": "high",
            }))
            .collect();
        let body = serde_json::to_string(&values).unwrap_or_default();
        for cut in 0..body.len() {
            prop_assert!(parse(&body[..cut]).is_err(), "cut at {cut} read as a list");
        }
        prop_assert_eq!(parse(&body).map(|records| records.len()).ok(), Some(count));
    }
}

// A changed extra field must not make the reply unreadable for the hooks, which need only the text.
#[test]
fn an_extra_field_of_another_type_reads_as_absent() {
    let body = r#"[{"id":"a","topic":"t","summary":"s","importance":"low","weight":"0.5",
        "created_at":7,"updated_at":null,"raw_excerpt":"raw","raw_excerpt_bytes":-1}]"#;
    let records = parse(body).unwrap();
    assert_eq!(records[0].weight, None);
    assert_eq!(records[0].created_at, None);
    assert_eq!(records[0].updated_at, None);
    assert_eq!(records[0].raw_excerpt.as_deref(), Some("raw"));
    assert!(
        records[0].excerpt_is_cut(),
        "icm sent a size, so it cut the text"
    );
}

#[test]
fn an_excerpt_that_is_cut_or_not_readable_is_known() {
    let cut = |extra: &str| {
        let body = format!(r#"[{{"id":"a","topic":"t","summary":"s","importance":"low"{extra}}}]"#);
        parse(&body).unwrap()[0].excerpt_is_cut()
    };
    assert!(!cut(""));
    assert!(!cut(r#","raw_excerpt":null"#));
    assert!(!cut(&format!(r#","raw_excerpt":"{}""#, "x".repeat(2047))));
    assert!(cut(&format!(r#","raw_excerpt":"{}""#, "x".repeat(2048))));
    assert!(cut(r#","raw_excerpt":"x","raw_excerpt_bytes":9000"#));
    assert!(cut(r#","raw_excerpt":{"text":"x"}"#));
}

#[test]
fn a_weight_change_is_not_a_content_change_and_a_write_is() {
    let old = RecallRecord {
        id: "a".into(),
        weight: Some(0.5),
        updated_at: Some("2026-10-01T00:00:00Z".into()),
        ..RecallRecord::default()
    };
    let mut now = old.clone();
    now.weight = Some(0.4);
    assert!(now.same_content(&old));
    now.updated_at = Some("2026-10-02T00:00:00Z".into());
    assert!(!now.same_content(&old));
}

/// icm 0.11.11 adds this block when the token budget leaves matches out. `read_topics` finds such a
/// cut from the topic count (#3633), so the line must only not break the parse.
#[test]
fn parse_reads_a_reply_that_the_token_budget_cut() {
    let reply = "[{\"id\":\"a\",\"topic\":\"t\",\"summary\":\"s\",\"importance\":\"low\"}]\n\
                 Matching memories left out by max_tokens: 3.";
    let ids: Vec<String> = parse(reply).unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, ["a"]);
}
