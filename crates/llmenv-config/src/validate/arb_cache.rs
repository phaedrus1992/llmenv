//! Generators of `Cache` for the validation properties.

use proptest::prelude::*;

use super::tests::arb_string;
use crate::schema::{Cache, HashingMode};

fn arb_hashing_mode() -> impl Strategy<Value = HashingMode> {
    prop_oneof![
        Just(HashingMode::Loose),
        Just(HashingMode::Normal),
        Just(HashingMode::Strict),
    ]
}

pub(super) fn arb_cache() -> impl Strategy<Value = Cache> {
    (
        arb_string(),
        0u64..120,
        prop::option::of(0u64..10_000),
        prop::option::of(0u64..10_000),
        arb_hashing_mode(),
        prop::bool::ANY,
    )
        .prop_map(
            |(
                cache_dir,
                sync_interval_minutes,
                cache_retention_hours,
                tmp_retention_hours,
                hashing,
                remote_sync,
            )| {
                Cache {
                    cache_dir,
                    sync_interval_minutes,
                    cache_retention_hours,
                    tmp_retention_hours,
                    task_retention: crate::schema::TaskRetention::default(),
                    hashing,
                    remote_sync,
                }
            },
        )
}
