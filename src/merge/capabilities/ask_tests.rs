//! Tests of the merged permission rules.

use super::*;
use crate::config::PermissionRule;

#[test]
fn the_ask_rules_of_a_contributor_stay_in_the_merged_set() {
    let rule = PermissionRule {
        tool: "Bash".into(),
        pattern: Some("git push *".into()),
        paths: Vec::new(),
    };
    let contributor = CapabilityContributor {
        name: "only".into(),
        precedence: 1,
        capabilities: Capabilities {
            permissions: Permissions {
                ask: vec![rule.clone()],
                ..Default::default()
            },
            ..Default::default()
        },
    };
    let merged = merge_capabilities(&[contributor]).unwrap();
    assert_eq!(merged.permissions.ask, vec![rule]);
}

#[test]
fn no_preset_yields_no_expansion() {
    let contributor = CapabilityContributor {
        name: "a".into(),
        precedence: 0,
        capabilities: Capabilities::default(),
    };
    let out = merge_capabilities(&[contributor]).unwrap();
    assert!(out.permissions.allow.is_empty());
    assert!(out.permissions.deny.is_empty());
    assert_eq!(out.permissions.preset, None);
}
