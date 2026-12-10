//! The scalar fields of `permissions`: each one resolves to the value of the highest-precedence
//! contributor (#3738, #3356).

use crate::config::Permissions;
use crate::merge::capabilities::CapabilityContributor;
use crate::merge::precedence::highest_precedence;

/// A `Permissions` that holds the resolved scalars only. The caller adds the rule lists.
pub(super) fn merge_permission_scalars(
    contributors: &[CapabilityContributor],
) -> anyhow::Result<Permissions> {
    Ok(Permissions {
        default_mode: highest_precedence(contributors, "default_mode", |c| {
            c.permissions.default_mode.as_ref()
        })?,
        deny_instead_of_prompting: highest_precedence(
            contributors,
            "deny_instead_of_prompting",
            |c| c.permissions.deny_instead_of_prompting.as_ref(),
        )?,
        block_writes_outside_working_directories: highest_precedence(
            contributors,
            "block_writes_outside_working_directories",
            |c| {
                c.permissions
                    .block_writes_outside_working_directories
                    .as_ref()
            },
        )?,
        block_reads_outside_working_directories: highest_precedence(
            contributors,
            "block_reads_outside_working_directories",
            |c| {
                c.permissions
                    .block_reads_outside_working_directories
                    .as_ref()
            },
        )?,
        ..Permissions::default()
    })
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use super::merge_permission_scalars;
    use crate::config::{Capabilities, Permissions};
    use crate::merge::capabilities::CapabilityContributor;

    /// Each scalar: its config key, a setter, and a reader.
    type Scalar = (
        &'static str,
        fn(&mut Permissions, bool),
        fn(&Permissions) -> Option<bool>,
    );

    const SCALARS: [Scalar; 3] = [
        (
            "deny_instead_of_prompting",
            |p, v| p.deny_instead_of_prompting = Some(v),
            |p| p.deny_instead_of_prompting,
        ),
        (
            "block_writes_outside_working_directories",
            |p, v| p.block_writes_outside_working_directories = Some(v),
            |p| p.block_writes_outside_working_directories,
        ),
        (
            "block_reads_outside_working_directories",
            |p, v| p.block_reads_outside_working_directories = Some(v),
            |p| p.block_reads_outside_working_directories,
        ),
    ];

    fn contributor(
        name: &str,
        precedence: u8,
        set: fn(&mut Permissions, bool),
        value: bool,
    ) -> CapabilityContributor {
        let mut permissions = Permissions::default();
        set(&mut permissions, value);
        CapabilityContributor {
            name: name.into(),
            precedence,
            capabilities: Capabilities {
                permissions,
                ..Default::default()
            },
        }
    }

    #[test]
    fn highest_precedence_contributor_sets_each_scalar() {
        for (key, set, get) in SCALARS {
            let merged = merge_permission_scalars(&[
                contributor("low", 1, set, false),
                contributor("high", 9, set, true),
            ])
            .expect("distinct precedences must merge");
            assert_eq!(get(&merged), Some(true), "{key}");
            for (other, _, get_other) in SCALARS.iter().filter(|(k, _, _)| *k != key) {
                assert_eq!(get_other(&merged), None, "{other} must stay unset by {key}");
            }
        }
    }

    #[test]
    fn equal_precedence_with_different_values_is_an_error_for_each_scalar() {
        for (key, set, _) in SCALARS {
            let err = merge_permission_scalars(&[
                contributor("a", 5, set, true),
                contributor("b", 5, set, false),
            ])
            .expect_err("a tie with different values must fail")
            .to_string();
            assert!(err.contains(key), "{key}: got {err}");
        }
    }
}
