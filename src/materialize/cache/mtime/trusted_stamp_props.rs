//! Property tests for the rule that a far-future modification time gives way to the change time
//! (#4227).

use super::*;
use crate::materialize::expiry::is_far_future_at;
use proptest::prelude::*;
use std::time::Duration;

const DAY: Duration = Duration::from_secs(86_400);

fn day_offset(now: SystemTime, days: i32) -> SystemTime {
    let span = DAY * days.unsigned_abs();
    if days >= 0 { now + span } else { now - span }
}

proptest! {
    /// The result is the modification time or the change time, and never a value that neither gave.
    #[test]
    fn the_stamp_is_one_of_the_two_inputs(m in -400i32..400, c in -400i32..400) {
        let now = SystemTime::now();
        let (modified, changed) = (day_offset(now, m), day_offset(now, c));
        let stamp = trusted_stamp(modified, changed, now);
        prop_assert!(stamp == modified || stamp == changed);
    }

    /// With a modification time that is not far ahead, the newer of the two stamps wins.
    #[test]
    fn a_modification_time_in_range_gives_the_newer_stamp(m in -400i32..20, c in -400i32..400) {
        let now = SystemTime::now();
        let (modified, changed) = (day_offset(now, m), day_offset(now, c));
        prop_assume!(!is_far_future_at(now, modified));
        prop_assert_eq!(trusted_stamp(modified, changed, now), modified.max(changed));
    }

    /// A far modification time with a change time that is not far gives the change time, so the
    /// file ages from the day it was stamped. With both far ahead the file is kept.
    #[test]
    fn a_far_modification_time_gives_way_only_to_a_usable_change_time(
        m in 31i32..400,
        c in -400i32..400,
    ) {
        let now = SystemTime::now();
        let (modified, changed) = (day_offset(now, m), day_offset(now, c));
        prop_assume!(is_far_future_at(now, modified));
        let stamp = trusted_stamp(modified, changed, now);
        if is_far_future_at(now, changed) {
            prop_assert_eq!(stamp, modified.max(changed));
        } else {
            prop_assert_eq!(stamp, changed);
        }
    }
}
