//! Warnings for permission config that one engine applies and another engine drops.

use crate::config::{Capabilities, Config};

/// The permission scalars that only Claude Code renders and `capabilities` sets, as
/// `(config key, value)`. opencode renders the allow, ask, and deny rules only, and Crush has no
/// default mode (#4270).
fn claude_only_scalars(capabilities: &Capabilities) -> Vec<(&'static str, String)> {
    let perms = &capabilities.permissions;
    let mode = perms.default_mode.as_ref().and_then(|m| {
        serde_json::to_value(m)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
    });
    let booleans = [
        ("deny_instead_of_prompting", perms.deny_instead_of_prompting),
        (
            "block_writes_outside_working_directories",
            perms.block_writes_outside_working_directories,
        ),
        (
            "block_reads_outside_working_directories",
            perms.block_reads_outside_working_directories,
        ),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.map(|v| (key, v.to_string())));
    mode.map(|m| ("default_mode", m))
        .into_iter()
        .chain(booleans)
        .collect()
}

/// One warning for each Claude-only permission scalar that is set while `engines` are active.
///
/// Only Claude Code renders these keys. Another engine drops them, so a user who sets
/// `block_writes_outside_working_directories` as a containment control gets none there (#4268).
pub(in crate::cli) fn claude_only_permission_scalars(
    capabilities: &Capabilities,
    engines: &[&str],
) -> Vec<String> {
    if engines.is_empty() {
        return Vec::new();
    }
    let names = engines.join(" and ");
    claude_only_scalars(capabilities)
        .into_iter()
        .map(|(key, value)| {
            format!(
                "permissions.{key} is {value}, but only Claude Code applies it. {names} \
                 ignores it. Fix: do not rely on this key for {names}"
            )
        })
        .collect()
}

/// Print every permission warning of `warn_dead_config`.
pub(in crate::cli) fn report_permission_hits(
    capabilities: &Capabilities,
    config: &Config,
    prefix: &str,
) {
    let opencode_active = crate::cli::engine_is_active(config, "opencode");
    for hit in super::opencode::claude_only_colon_permission_patterns(capabilities, opencode_active)
    {
        eprintln!("{prefix} {}", hit.message());
    }
    for hit in super::unknown_neutral_tools(capabilities) {
        eprintln!("{prefix} {}", hit.message());
    }
    let others: Vec<&str> = ["opencode", "crush"]
        .into_iter()
        .filter(|engine| crate::cli::engine_is_active(config, engine))
        .collect();
    for message in claude_only_permission_scalars(capabilities, &others) {
        eprintln!("{prefix} {message}");
    }
}

#[cfg(test)]
mod tests {
    use super::claude_only_permission_scalars;
    use crate::config::{Capabilities, Permissions};

    fn caps(permissions: Permissions) -> Capabilities {
        Capabilities {
            permissions,
            ..Capabilities::default()
        }
    }

    #[test]
    fn each_set_scalar_gets_one_warning_that_names_the_engine() {
        let found = claude_only_permission_scalars(
            &caps(Permissions {
                deny_instead_of_prompting: Some(true),
                block_writes_outside_working_directories: Some(false),
                ..Default::default()
            }),
            &["opencode"],
        );
        assert_eq!(found.len(), 2, "got: {found:?}");
        assert!(
            found[0].contains("deny_instead_of_prompting is true"),
            "{found:?}"
        );
        assert!(
            found[1].contains("block_writes_outside_working_directories is false"),
            "{found:?}"
        );
        assert!(found.iter().all(|m| m.contains("opencode")), "{found:?}");
    }

    #[test]
    fn a_default_mode_gets_a_warning_with_its_name() {
        let found = claude_only_permission_scalars(
            &caps(Permissions {
                default_mode: Some(crate::config::PermissionMode::Plan),
                ..Default::default()
            }),
            &["opencode", "crush"],
        );
        assert_eq!(found.len(), 1, "got: {found:?}");
        assert!(found[0].contains("default_mode is plan"), "{found:?}");
        assert!(found[0].contains("opencode and crush"), "{found:?}");
    }

    #[test]
    fn no_other_engine_means_no_warning() {
        let found = claude_only_permission_scalars(
            &caps(Permissions {
                block_reads_outside_working_directories: Some(true),
                ..Default::default()
            }),
            &[],
        );
        assert!(found.is_empty(), "got: {found:?}");
    }

    #[test]
    fn unset_scalars_give_no_warning() {
        let found = claude_only_permission_scalars(&caps(Permissions::default()), &["crush"]);
        assert!(found.is_empty(), "got: {found:?}");
    }
}
