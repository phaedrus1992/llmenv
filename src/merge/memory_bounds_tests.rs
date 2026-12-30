#![expect(clippy::unwrap_used, reason = "test code")]

use std::collections::BTreeMap;

use tempfile::tempdir;

use super::*;

// The bundle mirror of the `Config::validate()` checks on memory settings: `wakeup_max_tokens`
// (#1216) and `prune_after` (#3420). Without it a bundle can pass a value that the top-level
// check rejects.
#[test]
fn a_bundle_memory_setting_out_of_range_is_rejected() {
    for (setting, name) in [
        ("wakeup_max_tokens: 4001", "wakeup_max_tokens"),
        ("prune_after: { low: 0d }", "prune_after.low"),
        ("turn_start_budget_secs: 0", "turn_start_budget_secs"),
        ("session_start_budget_secs: 21", "session_start_budget_secs"),
        (
            "recall_cache_max_age_hours: 169",
            "recall_cache_max_age_hours",
        ),
    ] {
        let tmp = tempdir().unwrap();
        let bundle_dir = tmp.path().join("mem-bundle");
        std::fs::create_dir_all(&bundle_dir).unwrap();
        std::fs::write(
            bundle_dir.join("bundle.yaml"),
            format!(
                "features:\n  memory:\n    - server_host: still\n      port: 9092\n      \
                 when: [home]\n      {setting}\n"
            ),
        )
        .unwrap();
        let bundle = BundleRef {
            name: "mem-bundle".into(),
            path: bundle_dir,
            precedence: 1,
        };
        let err = merge(&Capabilities::default(), &BTreeMap::new(), &[bundle]).unwrap_err();
        assert!(err.to_string().contains(name), "{name}: {err}");
    }
}
