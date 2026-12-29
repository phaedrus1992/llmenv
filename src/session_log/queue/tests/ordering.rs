//! The order of the queue when some records have no readable event time.

use super::*;

proptest::proptest! {
    /// The queue order follows the parsed event time, including timestamps whose precision
    /// differs.
    #[test]
    fn pending_records_follow_the_parsed_event_time(
        times in proptest::collection::vec((0u8..60, proptest::option::of(0u16..1000)), 0..8),
    ) {
        let dir = tempfile::tempdir().unwrap();
        for (index, (second, millis)) in times.iter().enumerate() {
            let ts = match millis {
                Some(ms) => format!("2026-12-04T04:{second:02}:00.{ms:03}Z"),
                None => format!("2026-12-04T04:{second:02}:00Z"),
            };
            queue_at_with_id(dir.path(), &ts, &format!("id-{index}"));
        }
        let jobs = pending_counted(dir.path()).unwrap().jobs;
        let actual: Vec<i128> = jobs
            .iter()
            .map(|(_, checkpoint)| event_millis(checkpoint).unwrap())
            .collect();
        let base = i128::from(
            "2026-12-04T04:00:00Z"
                .parse::<jiff::Timestamp>()
                .unwrap()
                .as_millisecond(),
        );
        let mut expected: Vec<i128> = times
            .iter()
            .map(|(second, millis)| {
                base + i128::from(*second) * 60_000 + i128::from(millis.unwrap_or(0))
            })
            .collect();
        expected.sort_unstable();
        prop_assert_eq!(actual, expected);
    }

    /// A record with an unreadable time comes after every dated record. Records with the same
    /// time, or with no time, keep the order of their paths.
    #[test]
    fn a_record_with_no_readable_time_sorts_after_the_dated_ones(
        times in proptest::collection::vec(proptest::option::of(0u8..4), 0..8),
    ) {
        let dir = tempfile::tempdir().unwrap();
        for (index, second) in times.iter().enumerate() {
            let ts = second.map_or_else(
                || "not a time".to_string(),
                |s| format!("2026-12-04T04:00:0{s}Z"),
            );
            queue_at_with_id(dir.path(), &ts, &format!("id-{index}"));
        }
        let jobs = pending_counted(dir.path()).unwrap().jobs;
        // Every queued record comes back, dated or not.
        prop_assert_eq!(jobs.len(), times.len());
        let keys: Vec<(Option<i128>, PathBuf)> = jobs
            .iter()
            .map(|(path, checkpoint)| (event_millis(checkpoint), path.clone()))
            .collect();
        let dated = keys.iter().take_while(|(time, _)| time.is_some()).count();
        prop_assert!(
            keys[dated..].iter().all(|(time, _)| time.is_none()),
            "a dated record follows an undated one"
        );
        prop_assert!(keys[..dated].windows(2).all(|pair| pair[0] <= pair[1]), "{keys:?}");
        prop_assert!(keys[dated..].windows(2).all(|pair| pair[0].1 <= pair[1].1), "{keys:?}");
    }
}
