//! The `features.memory[].prune_after` setting: how old a memory must be before
//! `llmenv memory prune` can delete it (#3420).

use serde::{Deserialize, Serialize};

/// The range of a `prune_after` value, in days.
const PRUNE_AFTER_DAYS: std::ops::RangeInclusive<u32> = 1..=3650;

/// The age limit for each importance that prune can delete. High and critical memories have no
/// key, because prune always keeps them.
///
/// An unknown key is an error: with a default in its place, a misspelled `medium: never` would
/// delete the memories that the user wants to keep.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct PruneAfter {
    /// The age of a low-importance memory, such as `30d`, or `never`.
    pub low: String,
    /// The age of a medium-importance memory, such as `90d`, or `never`.
    pub medium: String,
}

impl Default for PruneAfter {
    fn default() -> Self {
        Self {
            low: "30d".to_string(),
            medium: "90d".to_string(),
        }
    }
}

/// The checked limits of a [`PruneAfter`], in days. `None` is `never`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PruneAges {
    pub low: Option<u32>,
    pub medium: Option<u32>,
}

/// A `prune_after` value that is not a number of days in range.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "memory: prune_after.{key} is {value:?}, but it must be a number of days from {}d to {}d, \
     such as 30d, or never",
    PRUNE_AFTER_DAYS.start(),
    PRUNE_AFTER_DAYS.end()
)]
pub struct PruneAfterError {
    key: &'static str,
    value: String,
}

impl PruneAfter {
    /// The limits in days.
    ///
    /// # Errors
    /// A value is not `never`, and not a number of days in the allowed range.
    pub fn ages(&self) -> Result<PruneAges, PruneAfterError> {
        Ok(PruneAges {
            low: days("low", &self.low)?,
            medium: days("medium", &self.medium)?,
        })
    }
}

fn days(key: &'static str, value: &str) -> Result<Option<u32>, PruneAfterError> {
    if value == "never" {
        return Ok(None);
    }
    value
        .strip_suffix('d')
        // `parse` accepts a leading plus sign, which is not part of the documented form.
        .filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok())
        .filter(|n| PRUNE_AFTER_DAYS.contains(n))
        .map(Some)
        .ok_or_else(|| PruneAfterError {
            key,
            value: value.to_string(),
        })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn an_empty_block_and_a_partial_block_use_the_defaults() {
        let empty: PruneAfter = serde_yaml::from_str("{}").unwrap();
        assert_eq!(empty, PruneAfter::default());
        let partial: PruneAfter = serde_yaml::from_str("low: never").unwrap();
        assert_eq!(
            partial.ages().unwrap(),
            PruneAges {
                low: None,
                medium: Some(90)
            }
        );
    }

    #[test]
    fn an_unknown_key_is_an_error() {
        for bad in ["mediun: never", "high: 30d"] {
            let err = serde_yaml::from_str::<PruneAfter>(bad).unwrap_err();
            assert!(err.to_string().contains("unknown field"), "{bad}: {err}");
        }
    }

    #[test]
    fn a_bad_value_names_its_key_and_the_form() {
        for bad in [
            "",
            "d",
            "0d",
            "3651d",
            "30",
            "+30d",
            "30 d",
            "1w",
            "Never",
            "٣d",
            "99999999999d",
        ] {
            let err = PruneAfter {
                medium: bad.to_string(),
                ..PruneAfter::default()
            }
            .ages()
            .unwrap_err()
            .to_string();
            assert!(err.contains("prune_after.medium"), "{bad:?}: {err}");
            assert!(err.contains("1d to 3650d"), "{bad:?}: {err}");
        }
    }

    proptest! {
        #[test]
        fn a_number_of_days_is_accepted_only_in_range(n in 0u32..5000) {
            let after = PruneAfter { low: format!("{n}d"), ..PruneAfter::default() };
            let got = after.ages().ok().and_then(|a| a.low);
            prop_assert_eq!(got, (1..=3650).contains(&n).then_some(n));
        }
    }
}
