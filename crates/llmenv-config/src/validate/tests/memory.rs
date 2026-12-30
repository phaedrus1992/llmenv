//! Validation of the `features.memory` entries.

use super::*;

// Coverage gap found during #365 research: Memory's own validate errors
// had no dedicated unit tests, only proptest round-trip coverage. Filled
// here alongside the new CodebaseMemory tests below.
#[test]
fn memory_without_when_tags_is_rejected() {
    let mut host = std::collections::BTreeMap::new();
    host.insert(
        "h".to_string(),
        crate::HostEntry {
            addr: "127.0.0.1".to_string(),
        },
    );
    let config = config_with_memory_and_host(vec![arb_memory_entry("h", vec![])], host);
    assert!(matches!(
        config.validate(),
        Err(ValidateError::MemoryNoTags)
    ));
}

#[test]
fn memory_unknown_server_host_is_rejected() {
    let config = config_with_memory_and_host(
        vec![arb_memory_entry("does-not-exist", vec!["t".to_string()])],
        std::collections::BTreeMap::new(),
    );
    assert!(matches!(
        config.validate(),
        Err(ValidateError::MemoryUnknownServerHost(h)) if h == "does-not-exist"
    ));
}

fn memory_entry_with_wakeup_max_tokens(wakeup_max_tokens: Option<u32>) -> crate::Memory {
    let mut mem = arb_memory_entry("h", vec!["t".to_string()]);
    mem.wakeup_max_tokens = wakeup_max_tokens;
    mem
}

pub(super) fn validate_with_wakeup_max_tokens(n: Option<u32>) -> Result<(), ValidateError> {
    let host = std::collections::BTreeMap::from([(
        "h".to_string(),
        crate::HostEntry {
            addr: "127.0.0.1".to_string(),
        },
    )]);
    config_with_memory_and_host(vec![memory_entry_with_wakeup_max_tokens(n)], host).validate()
}

#[test]
fn memory_wakeup_max_tokens_below_range_is_rejected() {
    assert!(matches!(
        validate_with_wakeup_max_tokens(Some(19)),
        Err(ValidateError::MemoryWakeupMaxTokensInvalid(19))
    ));
}

#[test]
fn memory_wakeup_max_tokens_above_range_is_rejected() {
    assert!(matches!(
        validate_with_wakeup_max_tokens(Some(4001)),
        Err(ValidateError::MemoryWakeupMaxTokensInvalid(4001))
    ));
}

#[test]
fn memory_wakeup_max_tokens_in_range_is_accepted() {
    assert!(validate_with_wakeup_max_tokens(Some(750)).is_ok());
}

#[test]
fn memory_recall_cache_max_age_hours_range_is_checked() {
    let validate = |hours: u32| {
        let mut mem = arb_memory_entry("h", vec!["t".to_string()]);
        mem.recall_cache_max_age_hours = Some(hours);
        let host = std::collections::BTreeMap::from([(
            "h".to_string(),
            crate::HostEntry {
                addr: "127.0.0.1".to_string(),
            },
        )]);
        config_with_memory_and_host(vec![mem], host).validate()
    };
    assert!(validate(0).is_ok());
    assert!(validate(168).is_ok());
    assert!(matches!(
        validate(169),
        Err(ValidateError::MemoryRecallRange(
            "recall_cache_max_age_hours",
            169,
            _
        ))
    ));
}

#[test]
fn memory_prune_after_is_checked() {
    let validate = |low: &str| {
        let mut mem = arb_memory_entry("h", vec!["t".to_string()]);
        mem.prune_after = Some(crate::PruneAfter {
            low: low.to_string(),
            ..crate::PruneAfter::default()
        });
        let host = std::collections::BTreeMap::from([(
            "h".to_string(),
            crate::HostEntry {
                addr: "127.0.0.1".to_string(),
            },
        )]);
        config_with_memory_and_host(vec![mem], host).validate()
    };
    assert!(validate("30d").is_ok());
    assert!(validate("never").is_ok());
    assert!(matches!(
        validate("30"),
        Err(ValidateError::MemoryPruneAfterInvalid(_))
    ));
}
