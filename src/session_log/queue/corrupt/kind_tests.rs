//! The job kind that a file name gives.

use std::path::Path;

use proptest::prelude::ProptestConfig;

use super::is_other_kind;

#[test]
fn names_that_are_near_the_kind_of_a_record_are_other_kinds() {
    for name in [
        "session-log-recordx-0123456789abcdef.json",
        "session-log-record-batch-0123456789abcdef.json",
        "session-log-record-.json",
        "session-log-record.json",
        "consolidation-0123456789abcdef.json",
        "session-log-record-0123456789abcdef.tmp",
    ] {
        assert!(is_other_kind(Path::new(name)), "{name}");
    }
}

#[test]
fn a_name_with_the_kind_of_a_record_and_a_key_is_a_record() {
    for name in [
        "session-log-record-0123456789abcdef.json",
        "session-log-record-broken.json",
    ] {
        assert!(!is_other_kind(Path::new(name)), "{name}");
    }
}

proptest::proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// A record name is the kind, one hyphen, and a key with no hyphen. Any other name is another
    /// kind, whatever its key.
    #[test]
    fn only_a_kind_and_a_key_with_no_hyphen_is_a_record(
        kind in proptest::prop_oneof![
            proptest::strategy::Just("session-log-record".to_string()),
            "[a-z]{1,10}(-[a-z]{1,10}){0,3}",
        ],
        key in "[0-9a-z-]{0,16}",
    ) {
        let name = format!("{kind}-{key}.json");
        // A kind of fewer words and a key that holds the rest also spell a record name.
        proptest::prop_assume!(kind == "session-log-record" || !name.starts_with("session-log-record-"));
        let is_record = kind == "session-log-record" && !key.is_empty() && !key.contains('-');
        proptest::prop_assert_eq!(is_other_kind(Path::new(&name)), !is_record, "{}", name);
    }
}
