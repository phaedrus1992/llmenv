//! Which record prune can delete (#3420).

use jiff::{SignedDuration, Timestamp};

use crate::config::PruneAges;
use crate::memory::recall_json::RecallRecord;

/// The weight below which a memory counts as unused. ICM uses the same limit in its own prune.
/// The weight falls with time, and each recall slows the fall.
pub(super) const UNUSED_WEIGHT: f64 = 0.1;

/// What prune does with one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Kept: high or critical importance.
    Important,
    /// Kept: newer than the age limit, or the limit is `never`.
    Young,
    /// Kept: the weight says that somebody still uses it.
    Used,
    /// Kept: an importance that prune does not know.
    UnknownImportance,
    /// Kept: no valid date or weight.
    NoData,
    /// Deleted. It was last written this many days ago.
    Expired { days: i64 },
}

/// The age limits, applied at one point in time.
#[derive(Debug, Clone, Copy)]
pub(super) struct Rule {
    pub ages: PruneAges,
    pub now: Timestamp,
}

impl Rule {
    /// Judge one record. A record is deleted only when every condition is proven, because a
    /// delete cannot be undone in ICM.
    pub(super) fn judge(&self, record: &RecallRecord) -> Verdict {
        let limit = match record.importance.trim() {
            "critical" | "high" => return Verdict::Important,
            "medium" => self.ages.medium,
            "low" => self.ages.low,
            _ => return Verdict::UnknownImportance,
        };
        let updated: Option<Timestamp> = record
            .updated_at
            .as_deref()
            .and_then(|text| text.parse().ok());
        let (Some(updated), Some(weight)) = (updated, record.weight) else {
            return Verdict::NoData;
        };
        let age = self.now.duration_since(updated);
        match limit {
            Some(days) if age > SignedDuration::from_hours(i64::from(days) * 24) => {}
            _ => return Verdict::Young,
        }
        // A NaN weight fails this test too, so the record is kept.
        if weight < UNUSED_WEIGHT {
            Verdict::Expired {
                days: age.as_hours() / 24,
            }
        } else {
            Verdict::Used
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const NOW: &str = "2026-12-22T12:00:00Z";

    fn rule() -> Rule {
        Rule {
            ages: PruneAges {
                low: Some(30),
                medium: Some(90),
            },
            now: NOW.parse().unwrap(),
        }
    }

    fn record(importance: &str, updated_at: &str, weight: f64) -> RecallRecord {
        RecallRecord {
            importance: importance.into(),
            updated_at: Some(updated_at.into()),
            weight: Some(weight),
            ..RecallRecord::default()
        }
    }

    #[test]
    fn each_importance_has_its_own_limit() {
        for (importance, updated_at, expected) in [
            ("low", "2026-11-22T11:59:59Z", Verdict::Expired { days: 30 }),
            ("low", "2026-11-22T12:00:00Z", Verdict::Young),
            ("medium", "2026-11-01T00:00:00Z", Verdict::Young),
            (
                "medium",
                "2026-09-01T00:00:00+00:00",
                Verdict::Expired { days: 112 },
            ),
            ("high", "2020-01-01T00:00:00Z", Verdict::Important),
            ("critical", "2020-01-01T00:00:00Z", Verdict::Important),
            ("Low", "2020-01-01T00:00:00Z", Verdict::UnknownImportance),
            ("low", "2027-01-01T00:00:00Z", Verdict::Young),
        ] {
            let got = rule().judge(&record(importance, updated_at, 0.01));
            assert_eq!(got, expected, "{importance} {updated_at}");
        }
    }

    #[test]
    fn a_used_record_is_kept_from_the_weight_limit_up() {
        let old = "2026-01-01T00:00:00Z";
        assert_eq!(rule().judge(&record("low", old, 0.1)), Verdict::Used);
        assert_eq!(rule().judge(&record("low", old, f64::NAN)), Verdict::Used);
        assert!(matches!(
            rule().judge(&record("low", old, 0.099)),
            Verdict::Expired { .. }
        ));
    }

    #[test]
    fn a_record_without_a_valid_date_or_weight_is_kept() {
        let mut no_weight = record("low", "2026-01-01T00:00:00Z", 0.0);
        no_weight.weight = None;
        assert_eq!(rule().judge(&no_weight), Verdict::NoData);
        assert_eq!(
            rule().judge(&record("low", "yesterday", 0.0)),
            Verdict::NoData
        );
        let mut no_date = record("low", "", 0.0);
        no_date.updated_at = None;
        assert_eq!(rule().judge(&no_date), Verdict::NoData);
    }

    #[test]
    fn never_keeps_the_record() {
        let mut rule = rule();
        rule.ages.low = None;
        let old = record("low", "2020-01-01T00:00:00Z", 0.0);
        assert_eq!(rule.judge(&old), Verdict::Young);
    }

    proptest! {
        // Only a low or medium record can be deleted, whatever the other fields hold.
        #[test]
        fn only_low_and_medium_are_deleted(importance in "\\PC{0,10}", weight in proptest::num::f64::ANY) {
            let verdict = rule().judge(&record(&importance, "2020-01-01T00:00:00Z", weight));
            if matches!(verdict, Verdict::Expired { .. }) {
                prop_assert!(matches!(importance.trim(), "low" | "medium"));
                prop_assert!(weight < UNUSED_WEIGHT);
            }
        }
    }
}
