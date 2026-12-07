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
mod tests {
    use super::merge_permission_scalars;
    use crate::config::{Capabilities, Permissions};
    use crate::merge::capabilities::CapabilityContributor;

    fn contributor(name: &str, precedence: u8, value: Option<bool>) -> CapabilityContributor {
        CapabilityContributor {
            name: name.into(),
            precedence,
            capabilities: Capabilities {
                permissions: Permissions {
                    deny_instead_of_prompting: value,
                    ..Default::default()
                },
                ..Default::default()
            },
        }
    }

    #[test]
    fn highest_precedence_contributor_sets_the_scalar() {
        let merged = merge_permission_scalars(&[
            contributor("low", 1, Some(false)),
            contributor("high", 9, Some(true)),
        ])
        .expect("distinct precedences must merge");
        assert_eq!(merged.deny_instead_of_prompting, Some(true));
        assert_eq!(merged.block_writes_outside_working_directories, None);
    }

    #[test]
    fn equal_precedence_with_different_values_is_an_error() {
        let err = merge_permission_scalars(&[
            contributor("a", 5, Some(true)),
            contributor("b", 5, Some(false)),
        ])
        .expect_err("a tie with different values must fail")
        .to_string();
        assert!(err.contains("deny_instead_of_prompting"), "got: {err}");
    }
}
