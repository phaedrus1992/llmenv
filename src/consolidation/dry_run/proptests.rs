#![expect(clippy::expect_used, reason = "test code")]
//! Properties of the dry run: parsing and mapping never panic and keep their contracts.

use proptest::prelude::*;
use serde_json::{Value, json};

use super::tests::run_lines;
use super::*;

proptest! {
    /// No input line makes `parse_case` panic.
    #[test]
    fn parse_case_never_panics(line in ".{0,200}") {
        let _ = parse_case(&line);
    }

    /// A case with a real id and real summaries parses iff it holds `MIN_RECORDS` summaries.
    /// A refusal carries the id.
    #[test]
    fn parse_case_accepts_iff_enough_summaries(
        id in "[a-z]{1,8}",
        summaries in proptest::collection::vec("[a-z]{1,8}", 0..6),
    ) {
        let line = json!({ "id": id, "summaries": summaries }).to_string();
        match parse_case(&line) {
            Ok(case) => {
                prop_assert!(summaries.len() >= MIN_RECORDS);
                prop_assert_eq!(case.id, id);
                prop_assert_eq!(case.summaries, summaries);
            }
            Err(e) => {
                prop_assert!(summaries.len() < MIN_RECORDS);
                prop_assert_eq!(e.id, Some(id));
            }
        }
    }

    /// Every stop reason maps to a status, and only the known ones map away from `Error`.
    #[test]
    fn status_for_is_total(stop in proptest::option::of(".{0,20}")) {
        let status = status_for(stop.as_deref());
        match stop.as_deref() {
            None | Some("end_turn" | "stop_sequence") => prop_assert_eq!(status, Status::Ok),
            Some("max_tokens") => prop_assert_eq!(status, Status::Truncated),
            Some("refusal") => prop_assert_eq!(status, Status::Refused),
            Some(_) => prop_assert_eq!(status, Status::Error),
        }
    }

    /// `usage_from` gives `None` for any value that is not an object.
    #[test]
    fn usage_from_is_none_for_a_non_object(n in any::<i64>(), text in ".{0,10}", flag in any::<bool>()) {
        for value in [Value::Null, json!(n), json!(text), json!(flag), json!([n])] {
            prop_assert_eq!(usage_from(&value), None);
        }
    }

    /// Each count of a usage object comes through as given, and an omitted count is `None`.
    #[test]
    fn usage_from_keeps_each_count(
        input in proptest::option::of(any::<u64>()),
        output in proptest::option::of(any::<u64>()),
    ) {
        let mut object = serde_json::Map::new();
        if let Some(n) = input {
            object.insert("input_tokens".into(), json!(n));
        }
        if let Some(n) = output {
            object.insert("output_tokens".into(), json!(n));
        }
        let usage = usage_from(&Value::Object(object)).expect("an object gives a usage");
        prop_assert_eq!(usage.input_tokens, input);
        prop_assert_eq!(usage.output_tokens, output);
        prop_assert_eq!(usage.cache_read_input_tokens, None);
        prop_assert_eq!(usage.cache_creation_input_tokens, None);
    }

    /// No text makes `reply_from_cli` panic.
    #[test]
    fn reply_from_cli_never_panics(text in ".{0,200}") {
        let _ = reply_from_cli(&text);
    }

    /// An error result is always an error, and a plain text result always keeps its text.
    #[test]
    fn reply_from_cli_honors_is_error_and_result(result in ".{0,40}") {
        let failed = json!({ "is_error": true, "result": result }).to_string();
        prop_assert!(reply_from_cli(&failed).is_err());
        let fine = json!({ "result": result }).to_string();
        prop_assert_eq!(reply_from_cli(&fine).expect("a result gives a reply").text, result);
    }

    /// The loop writes one JSON row for each non-blank line, and counts the same lines.
    #[test]
    fn the_loop_writes_one_row_per_non_blank_line(
        kinds in proptest::collection::vec(0u8..3, 1..8),
    ) {
        let lines: Vec<&str> = kinds
            .iter()
            .map(|kind| match kind {
                0 => "",
                1 => "not json",
                _ => r#"{"id":"s","summaries":["a"]}"#,
            })
            .collect();
        let expected = kinds.iter().filter(|kind| **kind != 0).count();
        let input = lines.join("\n");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        let backend = Backend::Api(Err("stub".to_string()));
        let (tally, rows) = rt.block_on(run_lines(10, &input, backend));
        prop_assert_eq!(rows.len(), expected);
        prop_assert!(rows.iter().all(|row| row["status"] == "error"));
        // Every case fails, so the run fails, and the message counts the failed cases.
        let message = tally.expect_err("no case could run").to_string();
        if expected > 0 {
            prop_assert!(message.contains(&format!("({expected} failed)")), "{message}");
        } else {
            prop_assert!(message.contains("no cases"), "{message}");
        }
    }
}
