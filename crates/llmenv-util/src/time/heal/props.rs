//! Property tests for the heal of a stored timestamp (#3910).

use super::*;
use proptest::prelude::*;

fn at(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(secs)
}

proptest! {
    /// A value needs no heal exactly when it parses and is at most the margin ahead of the clock.
    #[test]
    fn problem_is_none_exactly_for_a_readable_value_within_the_margin(
        now_secs in 1_000_000_000u64..2_000_000_000,
        offset in -200_000i64..200_000,
    ) {
        let now = at(now_secs);
        let instant = i64::try_from(now_secs).unwrap_or(0) + offset;
        let text = Timestamp::from_second(instant).unwrap().to_string();
        let margin = i64::try_from(FUTURE_MARGIN.as_secs()).unwrap_or(0);
        prop_assert_eq!(problem(&text, now).is_none(), offset <= margin, "{} {}", text, offset);
    }

    /// A string that is not RFC 3339 is always a problem.
    #[test]
    fn problem_flags_a_string_that_does_not_parse(text in "[a-z ]{0,20}") {
        prop_assume!(text.parse::<Timestamp>().is_err());
        prop_assert!(problem(&text, at(1_700_000_000)).is_some());
    }

    /// A healed time parses, has no sub-second part, and is never ahead of the clock. The source is
    /// the file exactly when the file time is not ahead of the clock.
    #[test]
    fn file_time_parses_stays_in_the_past_and_names_its_source(
        now_secs in 1_000_000_000u64..2_000_000_000,
        nanos in 0u32..1_000_000_000,
        file_offset in -100_000i64..100_000,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("record.json");
        std::fs::write(&path, b"{}").unwrap();
        let now = at(now_secs) + Duration::from_nanos(u64::from(nanos));
        let file_secs = u64::try_from(i64::try_from(now_secs).unwrap_or(0) + file_offset).unwrap_or(0);
        let modified = at(file_secs);
        std::fs::File::open(&path).unwrap().set_modified(modified).unwrap();

        let (text, source) = file_time(&path, now);

        let parsed: Timestamp = text.parse().unwrap();
        prop_assert_eq!(parsed.subsec_nanosecond(), 0);
        prop_assert!(SystemTime::try_from(parsed).unwrap() <= now);
        prop_assert_eq!(matches!(source, Source::File), modified <= now);
    }

    /// The marker name is stable for one tuple, and two tuples that differ in one part differ.
    #[test]
    fn marker_name_is_stable_and_tells_the_parts_apart(
        stem in "[a-z]{1,6}",
        field in "[a-z_]{1,6}",
        value in "[a-z0-9]{0,6}",
        secs in 0u64..2_000_000_000,
    ) {
        let path = Path::new("/state/tasks").join(format!("{stem}.json"));
        let modified = Some(at(secs));
        let name = marker_name(&path, &field, &value, modified);
        prop_assert_eq!(&name, &marker_name(&path, &field, &value, modified));
        prop_assert_ne!(&name, &marker_name(&path, &field, &format!("{value}x"), modified));
        prop_assert_ne!(&name, &marker_name(&path, &format!("{field}x"), &value, modified));
        prop_assert_ne!(&name, &marker_name(&path, &field, &value, Some(at(secs + 1))));
        let longer = Path::new("/state/tasks").join(format!("{stem}x.json"));
        prop_assert_ne!(&name, &marker_name(&longer, &field, &value, modified));
    }
}

/// A record name from a file is cut and cleaned, so a long or hostile slug stays small in a notice.
#[test]
fn a_long_record_name_is_cut_and_cleaned() {
    let name = format!("task '{}\u{202E}\u{1b}[31m'", "x".repeat(500));
    let shown = shown_record(&name);
    assert!(shown.chars().count() <= SHOWN_VALUE_CHARS + 20, "{shown}");
    assert!(
        !shown.contains('\u{202E}') && !shown.contains('\u{1b}'),
        "{shown}"
    );
}
