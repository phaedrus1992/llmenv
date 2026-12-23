//! Picks the records of a topic that a merge can replace, and splits them into chunks.

use jiff::{SignedDuration, Timestamp};

use crate::memory::recall_json::RecallRecord;

/// Records written in the last days describe current work, so a merge leaves them alone.
const RECENT_DAYS: i64 = 14;
/// A chunk also ends at this size, so that one prompt stays in the time limit of the model call.
const CHUNK_CHARS: usize = 60_000;

/// The records that a merge leaves alone, by reason.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct LeftOut {
    pub critical: usize,
    pub long_excerpt: usize,
    pub recent: usize,
    pub undated: usize,
}

/// The chunks of a merge, oldest record first.
#[derive(Debug, Default)]
pub(super) struct Plan {
    pub chunks: Vec<Vec<RecallRecord>>,
    pub left_out: LeftOut,
}

/// The number of characters that one record adds to a prompt.
pub(super) fn chars(record: &RecallRecord) -> usize {
    let excerpt = record.raw_excerpt.as_deref().unwrap_or_default();
    record.summary.chars().count() + excerpt.chars().count()
}

/// Plan the merge of `records`. The plan has no chunk when fewer than two full chunks of old
/// records are left after the ones that a merge leaves alone.
pub(super) fn plan(records: Vec<RecallRecord>, chunk_size: usize, now: Timestamp) -> Plan {
    let mut plan = Plan::default();
    let mut dated: Vec<(Timestamp, RecallRecord)> = Vec::new();
    for record in records {
        if record.importance.trim() == "critical" {
            plan.left_out.critical += 1;
            continue;
        }
        if record.excerpt_is_cut() {
            plan.left_out.long_excerpt += 1;
            continue;
        }
        let time = |text: &Option<String>| text.as_deref()?.parse::<Timestamp>().ok();
        let Some(created) = time(&record.created_at) else {
            plan.left_out.undated += 1;
            continue;
        };
        // icm joins new text into an old record, and only `updated_at` shows it.
        let written = time(&record.updated_at).map_or(created, |at| at.max(created));
        if now.duration_since(written) < SignedDuration::from_hours(RECENT_DAYS * 24) {
            plan.left_out.recent += 1;
        } else {
            dated.push((created, record));
        }
    }
    if dated.len() < chunk_size.saturating_mul(2) {
        return plan;
    }
    dated.sort_by_key(|(at, _)| *at);
    plan.chunks = split(dated.into_iter().map(|(_, r)| r), chunk_size);
    plan
}

/// Split the records at the count and at the size limit. A chunk of one record has nothing to
/// merge, so it is dropped.
fn split(records: impl Iterator<Item = RecallRecord>, chunk_size: usize) -> Vec<Vec<RecallRecord>> {
    let mut chunks: Vec<Vec<RecallRecord>> = Vec::new();
    let mut size = 0usize;
    for record in records {
        let added = chars(&record);
        match chunks.last_mut() {
            Some(chunk) if chunk.len() < chunk_size && size + added <= CHUNK_CHARS => {
                size += added;
                chunk.push(record);
            }
            _ => {
                size = added;
                chunks.push(vec![record]);
            }
        }
    }
    chunks.retain(|chunk| chunk.len() > 1);
    chunks
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn now() -> Timestamp {
        "2026-12-22T12:00:00Z".parse().unwrap()
    }

    fn record(id: usize, days: i64) -> RecallRecord {
        let at = now() - SignedDuration::from_hours(days * 24);
        RecallRecord {
            id: id.to_string(),
            topic: "t".into(),
            summary: "text".into(),
            importance: "high".into(),
            created_at: Some(at.to_string()),
            ..RecallRecord::default()
        }
    }

    fn ids(plan: &Plan) -> Vec<Vec<&str>> {
        plan.chunks
            .iter()
            .map(|c| c.iter().map(|r| r.id.as_str()).collect())
            .collect()
    }

    #[test]
    fn the_oldest_records_come_first_and_the_recent_ones_stay() {
        let records = vec![
            record(1, 20),
            record(2, 40),
            record(3, 13),
            record(4, 30),
            record(5, 14),
        ];
        let plan = plan(records, 2, now());
        assert_eq!(ids(&plan), [vec!["2", "4"], vec!["1", "5"]]);
        assert_eq!(plan.left_out.recent, 1);
    }

    #[test]
    fn an_old_record_with_new_text_stays() {
        let mut records: Vec<_> = (0..4).map(|n| record(n, 100)).collect();
        records[1].updated_at = record(0, 1).created_at;
        records.push(record(9, 90));
        let plan = plan(records, 2, now());
        assert_eq!(ids(&plan), [vec!["0", "2"], vec!["3", "9"]]);
        assert_eq!(plan.left_out.recent, 1);
    }

    #[test]
    fn critical_long_and_undated_records_are_left_out() {
        let mut records: Vec<_> = (0..4).map(|n| record(n, 100)).collect();
        let mut critical = record(10, 100);
        critical.importance = "critical".into();
        let mut long = record(11, 100);
        long.raw_excerpt = Some("x".repeat(2048));
        let mut cut = record(12, 100);
        cut.raw_excerpt = Some("x".repeat(2047));
        cut.raw_excerpt_bytes = Some(9000);
        let mut undated = record(13, 100);
        undated.created_at = None;
        records.extend([critical, long, cut, undated]);
        let plan = plan(records, 2, now());
        assert_eq!(plan.chunks.len(), 2);
        assert_eq!(
            plan.left_out,
            LeftOut {
                critical: 1,
                long_excerpt: 2,
                recent: 0,
                undated: 1
            }
        );
    }

    #[test]
    fn fewer_than_two_full_chunks_give_no_plan() {
        let records = |n: usize| (0..n).map(|i| record(i, 100)).collect::<Vec<_>>();
        assert!(plan(records(39), 20, now()).chunks.is_empty());
        assert_eq!(plan(records(40), 20, now()).chunks.len(), 2);
        // Recent records do not count toward the minimum.
        let mut mixed = records(2);
        mixed.extend((10..60).map(|n| record(n, 1)));
        assert!(plan(mixed, 20, now()).chunks.is_empty());
    }

    #[test]
    fn a_chunk_ends_at_the_size_limit() {
        let records: Vec<_> = (0..6)
            .map(|n| {
                let mut r = record(n, 100 - i64::try_from(n).unwrap());
                r.summary = "é".repeat(20_000);
                r
            })
            .collect();
        let plan = plan(records, 3, now());
        assert_eq!(ids(&plan), [vec!["0", "1", "2"], vec!["3", "4", "5"]]);
        let mut wide = record(9, 100);
        wide.summary = "x".repeat(CHUNK_CHARS);
        let chunks = split([record(1, 100), wide, record(2, 100)].into_iter(), 3);
        assert!(chunks.is_empty(), "each chunk held one record: {chunks:?}");
    }

    proptest! {
        // No record is lost, repeated, or put into a chunk that is too large.
        #[test]
        fn the_chunks_hold_each_record_at_most_one_time(
            ages in proptest::collection::vec(0i64..200, 0..80),
            chunk_size in 2usize..10,
        ) {
            let records: Vec<_> = ages.iter().enumerate().map(|(n, d)| record(n, *d)).collect();
            let plan = plan(records, chunk_size, now());
            let mut seen = std::collections::BTreeSet::new();
            for chunk in &plan.chunks {
                prop_assert!((2..=chunk_size).contains(&chunk.len()));
                for r in chunk {
                    prop_assert!(seen.insert(r.id.clone()));
                }
            }
            let old = ages.iter().filter(|d| **d >= RECENT_DAYS).count();
            prop_assert_eq!(plan.left_out.recent, ages.len() - old);
            if old >= 2 * chunk_size {
                prop_assert!(old - seen.len() <= 1, "only a last chunk of one is dropped");
            } else {
                prop_assert!(seen.is_empty());
            }
        }
    }
}
