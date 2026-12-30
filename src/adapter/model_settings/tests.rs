#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test scaffolding"
)]

use super::*;
use crate::config::ModelEffort;
use proptest::prelude::*;
use serde_json::json;

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        other => panic!("not an object: {other}"),
    }
}

fn effort(effort: Option<&str>, max: Option<&str>) -> ModelEffort {
    ModelEffort {
        effort_level: effort.map(str::to_string),
        max_effort_level: max.map(str::to_string),
    }
}

#[test]
fn effort_level_reaches_the_per_model_list() {
    let caps = Capabilities {
        effort_level: Some("high".into()),
        ..Capabilities::default()
    };
    assert_eq!(
        Value::Object(managed_entries(&caps)),
        json!({
            "claude-opus-5-5": {"effortLevel": "high"},
            "claude-haiku-5-5": {"effortLevel": "high"},
        })
    );
}

#[test]
fn model_effort_replaces_the_default_for_its_model() {
    let caps = Capabilities {
        effort_level: Some("high".into()),
        model_effort: [
            ("claude-opus-5-5".to_string(), effort(None, Some("xhigh"))),
            ("claude-fable-5-1".to_string(), effort(Some("low"), None)),
        ]
        .into_iter()
        .collect(),
        ..Capabilities::default()
    };
    assert_eq!(
        Value::Object(managed_entries(&caps)),
        json!({
            "claude-opus-5-5": {"maxEffortLevel": "xhigh"},
            "claude-fable-5-1": {"effortLevel": "low"},
            "claude-haiku-5-5": {"effortLevel": "high"},
        })
    );
}

#[test]
fn no_effort_config_manages_nothing() {
    assert!(managed_entries(&Capabilities::default()).is_empty());
}

#[test]
fn fresh_file_gets_the_managed_entries() {
    let mut settings = Map::new();
    let managed = obj(json!({"claude-opus-5-5": {"effortLevel": "high"}}));
    merge_model_settings(&mut settings, &managed, &Map::new());
    assert_eq!(
        settings["modelSettings"],
        json!({"claude-opus-5-5": {"effortLevel": "high"}})
    );
}

#[test]
fn foreign_entry_from_effort_command_survives() {
    let mut settings = obj(json!({"modelSettings": {"claude-sonnet-5": {"effortLevel": "low"}}}));
    let managed = obj(json!({"claude-opus-5-5": {"effortLevel": "high"}}));
    merge_model_settings(&mut settings, &managed, &Map::new());
    assert_eq!(
        settings["modelSettings"],
        json!({
            "claude-sonnet-5": {"effortLevel": "low"},
            "claude-opus-5-5": {"effortLevel": "high"},
        })
    );
}

#[test]
fn stale_entry_goes_when_unchanged() {
    let prev = obj(json!({"claude-fable-5-1": {"maxEffortLevel": "high"}}));
    let mut settings = obj(json!({"modelSettings": prev.clone()}));
    merge_model_settings(&mut settings, &Map::new(), &prev);
    assert!(!settings.contains_key("modelSettings"), "{settings:?}");
}

#[test]
fn stale_entry_stays_when_the_user_changed_it() {
    let prev = obj(json!({"claude-fable-5-1": {"maxEffortLevel": "high"}}));
    let mut settings =
        obj(json!({"modelSettings": {"claude-fable-5-1": {"maxEffortLevel": "low"}}}));
    merge_model_settings(&mut settings, &Map::new(), &prev);
    assert_eq!(
        settings["modelSettings"],
        json!({"claude-fable-5-1": {"maxEffortLevel": "low"}})
    );
}

#[test]
fn user_field_in_a_managed_entry_survives() {
    let prev = obj(json!({"claude-opus-5-5": {"maxEffortLevel": "xhigh"}}));
    let mut settings = obj(json!({"modelSettings": {
        "claude-opus-5-5": {"maxEffortLevel": "xhigh", "effortLevel": "low"}
    }}));
    merge_model_settings(&mut settings, &prev, &prev);
    assert_eq!(
        settings["modelSettings"],
        json!({"claude-opus-5-5": {"maxEffortLevel": "xhigh", "effortLevel": "low"}})
    );
}

#[test]
fn dropped_field_goes_and_user_field_stays() {
    let prev = obj(json!({"claude-opus-5-5": {"maxEffortLevel": "xhigh"}}));
    let mut settings = obj(json!({"modelSettings": {
        "claude-opus-5-5": {"maxEffortLevel": "xhigh", "effortLevel": "low"}
    }}));
    merge_model_settings(&mut settings, &Map::new(), &prev);
    assert_eq!(
        settings["modelSettings"],
        json!({"claude-opus-5-5": {"effortLevel": "low"}})
    );
}

#[test]
fn config_value_wins_over_an_earlier_effort_save() {
    let mut settings = obj(json!({"modelSettings": {"claude-opus-5-5": {"effortLevel": "low"}}}));
    let managed = obj(json!({"claude-opus-5-5": {"effortLevel": "high"}}));
    merge_model_settings(&mut settings, &managed, &managed);
    assert_eq!(
        settings["modelSettings"],
        json!({"claude-opus-5-5": {"effortLevel": "high"}})
    );
}

#[test]
fn malformed_model_settings_is_replaced() {
    let mut settings = obj(json!({"modelSettings": "bad"}));
    let managed = obj(json!({"claude-opus-5-5": {"effortLevel": "high"}}));
    merge_model_settings(&mut settings, &managed, &Map::new());
    assert_eq!(
        settings["modelSettings"],
        json!({"claude-opus-5-5": {"effortLevel": "high"}})
    );
}

#[test]
fn foreign_model_settings_is_untouched_when_nothing_is_managed() {
    let mut settings = obj(json!({"modelSettings": "future-shape"}));
    merge_model_settings(&mut settings, &Map::new(), &Map::new());
    assert_eq!(settings["modelSettings"], json!("future-shape"));
}

// A companion path that cannot be read must stop the render, not reset the record.
#[test]
fn unreadable_owned_file_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join(OWNED_MODEL_SETTINGS_FILE)).expect("mkdir");
    let err = read_owned(dir.path()).unwrap_err();
    assert!(err.to_string().contains("cannot read"), "{err}");
}

// A stale companion that cannot be removed would later delete an /effort save.
#[test]
fn owned_file_remove_failure_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(OWNED_MODEL_SETTINGS_FILE);
    std::fs::create_dir(&path).expect("mkdir");
    std::fs::write(path.join("x"), "").expect("write");
    let err = write_owned(dir.path(), &Map::new()).unwrap_err();
    assert!(err.to_string().contains("cannot remove"), "{err}");
}

#[test]
fn apply_rejects_a_non_object_doc() {
    let merge = ModelSettingsMerge {
        managed: Map::new(),
        prev: Map::new(),
        native: None,
    };
    assert!(merge.apply(&mut json!([])).is_err());
}

#[test]
fn owned_file_round_trips_and_clears() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert!(read_owned(dir.path()).expect("read").is_empty());
    let managed = obj(json!({"claude-opus-5-5": {"effortLevel": "high"}}));
    write_owned(dir.path(), &managed).expect("write");
    assert_eq!(read_owned(dir.path()).expect("read"), managed);
    write_owned(dir.path(), &Map::new()).expect("clear");
    assert!(!dir.path().join(OWNED_MODEL_SETTINGS_FILE).exists());
}

#[test]
fn corrupt_owned_file_reads_as_empty() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join(OWNED_MODEL_SETTINGS_FILE), "[1,").expect("write");
    assert!(read_owned(dir.path()).expect("read").is_empty());
}

fn level() -> impl Strategy<Value = Value> {
    prop::sample::select(vec!["low", "medium", "high", "xhigh"]).prop_map(Value::from)
}

fn entries() -> impl Strategy<Value = Map<String, Value>> {
    let id = prop::sample::select(vec!["claude-opus-5-5", "claude-fable-5-1", "claude-x"]);
    let field = prop::sample::select(vec!["effortLevel", "maxEffortLevel"]);
    prop::collection::btree_map(id, prop::collection::btree_map(field, level(), 0..3), 0..4)
        .prop_map(|m| {
            m.into_iter()
                .map(|(id, fields)| {
                    let fields = fields
                        .into_iter()
                        .map(|(k, v)| (k.to_string(), v))
                        .collect();
                    (id.to_string(), Value::Object(fields))
                })
                .collect()
        })
}

proptest! {
    // A second render with the same config must not change the file.
    #[test]
    fn merge_is_idempotent(disk in entries(), prev in entries(), managed in entries()) {
        let mut once = Map::new();
        once.insert("modelSettings".into(), Value::Object(disk));
        merge_model_settings(&mut once, &managed, &prev);
        let mut twice = once.clone();
        merge_model_settings(&mut twice, &managed, &managed);
        prop_assert_eq!(once, twice);
    }

    // Every field llmenv manages ends up on disk with llmenv's value.
    #[test]
    fn managed_fields_always_land(disk in entries(), prev in entries(), managed in entries()) {
        let mut settings = Map::new();
        settings.insert("modelSettings".into(), Value::Object(disk));
        merge_model_settings(&mut settings, &managed, &prev);
        for (id, fields) in &managed {
            for (field, value) in fields.as_object().into_iter().flatten() {
                prop_assert_eq!(&settings["modelSettings"][id][field], value);
            }
        }
    }
}

#[test]
fn a_dropped_native_entry_goes_and_an_effort_value_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let render = |native: Option<Value>, disk: &mut Value| {
        let mut fresh = json!({});
        if let Some(native) = native {
            fresh["modelSettings"] = native;
        }
        let caps = Capabilities::default();
        let merge = ModelSettingsMerge::prepare(dir.path(), &mut fresh, &caps).expect("prepare");
        merge.apply(disk).expect("apply");
        std::fs::write(dir.path().join("settings.json"), disk.to_string()).expect("write");
        merge.persist(dir.path()).expect("persist");
    };
    let mut disk = json!({});
    let native = json!({"claude-x": {"effortLevel": "high", "maxEffortLevel": "high"}});
    render(Some(native), &mut disk);
    disk["modelSettings"]["claude-x"]["effortLevel"] = json!("low");
    render(None, &mut disk);
    assert_eq!(
        disk,
        json!({"modelSettings": {"claude-x": {"effortLevel": "low"}}})
    );
}
