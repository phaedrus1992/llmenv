use super::{is_safe_cache_dir, validate_cache};
use crate::schema::{Config, TaskRetention};
use crate::validate::ValidateError;

#[test]
fn a_cache_dir_is_safe_up_to_the_longest_allowed_length_and_not_beyond() {
    assert!(is_safe_cache_dir(&"a".repeat(4096)));
    assert!(!is_safe_cache_dir(&"a".repeat(4097)));
}

#[test]
fn an_empty_cache_dir_is_not_safe() {
    assert!(!is_safe_cache_dir(""));
}

fn config_with(retention: TaskRetention) -> Config {
    let mut config = Config::default();
    config.cache.task_retention = retention;
    config
}

/// A task limit of zero is refused with the name of the key (#4253).
#[test]
fn a_task_limit_of_zero_is_refused_and_names_the_key() {
    for key in ["wip_hours", "waiting_hours", "open_hours", "session_hours"] {
        let mut retention = TaskRetention::default();
        match key {
            "wip_hours" => retention.wip_hours = Some(0),
            "waiting_hours" => retention.waiting_hours = Some(0),
            "open_hours" => retention.open_hours = Some(0),
            _ => retention.session_hours = Some(0),
        }
        let err = validate_cache(&config_with(retention)).unwrap_err();
        assert!(
            matches!(err, ValidateError::TaskRetentionInvalid(k) if k == key),
            "{err}"
        );
        assert!(err.to_string().contains(key), "{err}");
    }
}

/// `null` turns one limit off, and the defaults pass.
#[test]
fn a_null_task_limit_and_the_defaults_pass() {
    assert!(validate_cache(&config_with(TaskRetention::default())).is_ok());
    let off = TaskRetention {
        wip_hours: None,
        waiting_hours: None,
        open_hours: None,
        session_hours: None,
    };
    assert!(validate_cache(&config_with(off)).is_ok());
}

#[test]
fn the_task_limits_default_to_three_seven_fourteen_and_fourteen_days() {
    let r = TaskRetention::default();
    assert_eq!(
        (r.wip_hours, r.waiting_hours, r.open_hours, r.session_hours),
        (Some(72), Some(168), Some(336), Some(336))
    );
}

#[test]
fn a_yaml_key_sets_one_limit_and_keeps_the_others() {
    let r: TaskRetention = serde_yaml::from_str("wip_hours: 5\nopen_hours: null").unwrap();
    assert_eq!(r.wip_hours, Some(5));
    assert_eq!(r.open_hours, None);
    assert_eq!(r.waiting_hours, Some(168));
}
