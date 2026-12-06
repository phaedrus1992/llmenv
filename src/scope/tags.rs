//! Limits and cleanup for tags from untrusted sources: the charset, the length, and the count.

use std::collections::BTreeSet;

/// Charset every tag must satisfy, regardless of source: non-empty,
/// alphanumeric plus `-`/`_`. Matches `hook_run::validate_tag`'s recall-query
/// charset — a tag outside it trips that validation at ICM-recall time, and
/// the resulting error silently disables memory recall/store *and*
/// session-log for the whole session (#1035), so untrusted sources are
/// filtered here, at creation, rather than left to fail downstream.
pub(crate) fn is_valid_tag_charset(tag: &str) -> bool {
    !tag.is_empty()
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Max bytes for a single tag from an untrusted source. Charset alone
/// doesn't bound length, and an oversized tag still bloats
/// `LLMENV_ACTIVE_TAGS` and every ICM recall keyword built from it (#1035).
pub(crate) const MAX_TAG_LEN: usize = 64;

/// Max tags accepted from a single untrusted source in one ingest pass. A
/// hand-written `.llmenv.yaml` never approaches this; a generated/scripted
/// `$LLMENV_EXTRA_TAGS` trivially could, and every active tag becomes one
/// `Action::RecallTag` per turn (#1035).
pub(crate) const MAX_TAGS_PER_SOURCE: usize = 64;

/// The one notice for the tags that a source drops (#4226). The example is the first dropped tag,
/// which is the user's own text from a config file or a variable.
fn dropped_tags_notice(count: usize, example: &str) -> String {
    let (tags, is) = if count == 1 {
        ("tag", "is")
    } else {
        ("tags", "are")
    };
    format!(
        "llmenv: {count} {tags} {is} dropped, because a tag uses only letters, digits, - and _, \
         up to {MAX_TAG_LEN} bytes. The first is {example}, and the llmenv log lists each one. \
         Fix: rename or shorten the {tags}."
    )
}

/// Drop tags that fail [`is_valid_tag_charset`] or exceed [`MAX_TAG_LEN`],
/// then cap the remainder to [`MAX_TAGS_PER_SOURCE`] — logging a warning
/// naming each rejected tag and any overflow. `source` labels the origin in
/// the warning (e.g. `.llmenv.yaml` or `$LLMENV_EXTRA_TAGS`). Also used for
/// bundle names (`enable_bundles`/`disable_bundles`), which share the same
/// charset rule and the same downstream `hook_run::validate_bundle` failure
/// mode as tags.
pub(crate) fn sanitize_tags(raw: Vec<String>, source: &str) -> Vec<String> {
    // A dropped tag never takes effect, and the user must hear about it. The agent sees a notice
    // only when it is recorded, and the file layer logs only at error level, so a warning would
    // reach no one (#1345, #3217).
    let mut valid = Vec::with_capacity(raw.len());
    // One notice for the source, not one for each tag that it drops (#4226).
    let mut dropped = crate::agent_notice::Batch::new(dropped_tags_notice);
    for tag in raw {
        if !is_valid_tag_charset(&tag) {
            dropped.add(
                format!("{source} tag {tag:?} is dropped, because only letters, digits, - and _ are allowed"),
                format!("{tag:?} of {source}"),
            );
        } else if tag.len() > MAX_TAG_LEN {
            dropped.add(
                format!("{source} tag {tag:?} is dropped, because it is over {MAX_TAG_LEN} bytes"),
                format!("{tag:?} of {source}"),
            );
        } else {
            valid.push(tag);
        }
    }
    drop(dropped);
    if valid.len() > MAX_TAGS_PER_SOURCE {
        crate::agent_notice::record_logged(format!(
            "llmenv: {source} has {} tags, over the cap of {MAX_TAGS_PER_SOURCE}. Only the first \
             {MAX_TAGS_PER_SOURCE} are kept. Fix: remove the extra tags from {source}.",
            valid.len()
        ));
        valid.truncate(MAX_TAGS_PER_SOURCE);
    }
    valid
}

/// Cap the *union* of tags across every source (`config.yaml`'s network/
/// host/user/content scopes, `.llmenv.yaml`, `$LLMENV_EXTRA_TAGS`, `env.os`)
/// to [`MAX_TAGS_PER_SOURCE`] — [`sanitize_tags`] already bounds each source
/// individually, but several active scopes plus a large `.llmenv.yaml` plus
/// `$LLMENV_EXTRA_TAGS` can still combine into several hundred tags, each
/// becoming one `Action::RecallTag` per turn (#1041). Reuses
/// `MAX_TAGS_PER_SOURCE` as the aggregate bound too, rather than a second
/// magic number: the same "one source's worth" ceiling that's already
/// accepted as tolerable for a single source is exactly the ceiling worth
/// enforcing on the combination.
///
/// Keeps the alphabetically-first entries (`BTreeSet`'s natural iteration
/// order) — the same "keep the first N, warn about the rest" policy
/// `sanitize_tags` uses per-source, just applied to the union so no one
/// source is treated as more important than another when something has to
/// be dropped.
pub(crate) fn cap_aggregate_tags(tags: BTreeSet<String>) -> BTreeSet<String> {
    let total = tags.len();
    if total <= MAX_TAGS_PER_SOURCE {
        return tags;
    }
    crate::agent_notice::record_logged(format!(
        "llmenv: {total} tags across all sources are over the cap of {MAX_TAGS_PER_SOURCE}. Only \
         the alphabetically-first {MAX_TAGS_PER_SOURCE} are kept. Fix: remove some tags or scopes."
    ));
    tags.into_iter().take(MAX_TAGS_PER_SOURCE).collect()
}

#[cfg(test)]
mod notice_tests {
    use super::*;

    use crate::agent_notice::assert_noticed;

    /// A tag outside the charset is named, with its source and a fix.
    #[test]
    fn a_dropped_charset_tag_is_recorded_for_the_agent() {
        let kept = sanitize_tags(vec!["bad tag-3217-charset".into()], "src-3217-charset");
        assert!(kept.is_empty());
        assert_noticed(&["bad tag-3217-charset", "src-3217-charset"]);
    }

    /// #4226: several tags that a source drops give one notice with the count and the first tag.
    #[test]
    fn several_dropped_tags_give_one_notice_with_the_count() {
        let raw = vec![
            "bad one-4226".to_string(),
            "bad two-4226".to_string(),
            "x".repeat(MAX_TAG_LEN + 1),
            "good".to_string(),
        ];
        let kept = sanitize_tags(raw, "src-4226");
        assert_eq!(kept, vec!["good".to_string()]);
        let notices = crate::agent_notice::current().unwrap_or_default();
        let ours: Vec<&str> = notices
            .lines()
            .filter(|line| line.contains("src-4226"))
            .collect();
        assert_eq!(ours.len(), 1, "{notices}");
        assert!(ours[0].contains("3 tags are dropped"), "{}", ours[0]);
        assert!(
            ours[0].contains("bad one-4226"),
            "the first tag: {}",
            ours[0]
        );
        assert!(ours[0].contains("Fix:"), "{}", ours[0]);
    }

    /// A tag over the length limit is named, with a fix.
    #[test]
    fn an_over_length_tag_is_recorded_for_the_agent() {
        let long = format!("long-3217-{}", "a".repeat(MAX_TAG_LEN));
        assert!(sanitize_tags(vec![long], "src-3217-long").is_empty());
        assert_noticed(&["long-3217-"]);
    }

    /// A source whose tag list is cut is named, with a fix.
    #[test]
    fn a_truncated_tag_list_is_recorded_for_the_agent() {
        let tags: Vec<String> = (0..=MAX_TAGS_PER_SOURCE).map(|i| format!("t{i}")).collect();
        assert_eq!(
            sanitize_tags(tags, "src-3217-list").len(),
            MAX_TAGS_PER_SOURCE
        );
        assert_noticed(&["src-3217-list"]);
    }

    /// The aggregate cap is recorded for the agent, with a fix.
    #[test]
    fn an_aggregate_cap_overflow_is_recorded_for_the_agent() {
        let tags: BTreeSet<String> = (0..=MAX_TAGS_PER_SOURCE)
            .map(|i| format!("agg3217-{i:03}"))
            .collect();
        assert_eq!(cap_aggregate_tags(tags).len(), MAX_TAGS_PER_SOURCE);
        assert_noticed(&["across all sources"]);
    }
}

#[cfg(test)]
mod properties {
    use super::*;
    use proptest::prelude::*;

    /// The tags of a source, with a mix of valid and invalid text.
    fn raw_tags() -> impl Strategy<Value = Vec<String>> {
        proptest::collection::vec(
            prop_oneof![
                "[a-z0-9_-]{1,12}",
                "[a-z0-9_-]{1,12}".prop_map(|s| format!("{s} x")),
                "[a-z]{60,80}",
                "\\PC{0,8}",
            ],
            0..100,
        )
    }

    proptest! {
        /// The result is the first valid tags of the input, in order, and no more than the cap.
        #[test]
        fn sanitizing_keeps_the_first_valid_tags_in_order(raw in raw_tags()) {
            let expected: Vec<String> = raw
                .iter()
                .filter(|t| is_valid_tag_charset(t) && t.len() <= MAX_TAG_LEN)
                .take(MAX_TAGS_PER_SOURCE)
                .cloned()
                .collect();
            prop_assert_eq!(sanitize_tags(raw, "source-3226-prop"), expected);
        }

        /// Sanitizing the result again changes nothing.
        #[test]
        fn sanitizing_twice_equals_sanitizing_once(raw in raw_tags()) {
            let once = sanitize_tags(raw, "source-3226-idem");
            prop_assert_eq!(sanitize_tags(once.clone(), "source-3226-idem"), once);
        }
    }
}
