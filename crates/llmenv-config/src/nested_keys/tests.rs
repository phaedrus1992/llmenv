use super::*;

fn nested_in(yaml: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, yaml).unwrap();
    unknown_nested_keys(&path).unwrap()
}

/// `advisor_size` is read for its fix message and never written back (#2409).
#[test]
fn a_field_that_is_read_but_never_written_is_not_reported() {
    assert!(nested_in("capabilities:\n  advisor_size: large\n").is_empty());
}

proptest::proptest! {
    /// Any text gives a list or an error, and never a panic.
    #[test]
    fn arbitrary_text_never_panics(text in "[ -~\n]{0,200}") {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        let _ = unknown_nested_keys(&path);
    }
}

#[test]
fn a_typo_inside_a_section_is_named_with_its_path() {
    assert_eq!(nested_in("cache:\n  colour: red\n"), ["cache.colour"]);
}

#[test]
fn a_typo_inside_a_list_item_names_the_index() {
    let found = nested_in("mcp:\n  - name: m\n    when: [a]\n    command: foo\n    timeoutt: 5\n");
    assert_eq!(found, ["mcp[0].timeoutt"]);
}

#[test]
fn a_nested_typo_two_levels_down_is_named() {
    let found = nested_in("cache:\n  task_retention:\n    wip_hour: 3\n");
    assert_eq!(found, ["cache.task_retention.wip_hour"]);
}

/// A key that serde skips when it holds no weight must not be a false report.
#[test]
fn a_key_with_a_null_false_or_empty_value_is_not_reported() {
    let found = nested_in("cache:\n  a: null\n  b: false\n  c: []\n  d: {}\n");
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn keys_that_the_config_reads_are_not_reported() {
    let yaml =
        "cache:\n  cache_dir: ~/x\n  tmp_retention_hours: 5\n  task_retention:\n    wip_hours: 3\n";
    assert!(nested_in(yaml).is_empty());
}

#[test]
fn a_top_level_typo_is_left_to_the_top_level_check() {
    assert!(nested_in("colour: red\n").is_empty());
}

#[test]
fn a_file_that_is_not_a_config_gives_no_report() {
    assert!(nested_in("cache: 5\n").is_empty());
    assert!(nested_in("").is_empty());
}

#[test]
fn the_message_names_the_path() {
    let text = unknown_nested_key_message("cache.colour");
    assert!(
        text.contains("`cache.colour`") && text.contains("ignored"),
        "{text}"
    );
}

/// Lists of different lengths cannot be paired by index, so none of their items is compared.
#[test]
fn lists_of_different_lengths_are_not_compared() {
    let doc: Value = serde_yaml::from_str("[{a: 1, extra: 2}, {a: 3}]").unwrap();
    let shape: Value = serde_yaml::from_str("[{a: 1}]").unwrap();
    let mut found = Vec::new();
    walk(&doc, &shape, "list", false, &mut found);
    assert!(found.is_empty(), "{found:?}");
    let same: Value = serde_yaml::from_str("[{a: 1, extra: 2}]").unwrap();
    walk(&same, &shape, "list", false, &mut found);
    assert_eq!(found, ["list[0].extra"]);
}
