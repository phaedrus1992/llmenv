//! The topics of the memory store: the `icm_memory_list_topics` reply, and which topics belong to
//! a project or are shared by every project.

/// One topic, with the number of memories that icm counts in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TopicCount {
    pub name: String,
    pub count: usize,
}

/// What icm answers when the store is empty.
const NO_TOPICS: &str = "No topics yet.";

/// The topics of an `icm_memory_list_topics` reply. The reply is text: a `Topics:` line, then one
/// `<topic>: <count> memories` line for each topic. Topics with a colon come after a
/// `[prefix] (<count> total):` line, which is not a topic (icm-v0.11.10,
/// `crates/icm-mcp/src/tools.rs`).
///
/// # Errors
/// The reply does not start as icm writes it.
pub(crate) fn parse(reply: &str) -> anyhow::Result<Vec<TopicCount>> {
    let mut lines = reply.trim().lines();
    match lines.next() {
        Some(NO_TOPICS) => return Ok(Vec::new()),
        Some("Topics:") => {}
        _ => anyhow::bail!(
            "cannot read the icm_memory_list_topics reply: it does not start with \"Topics:\". \
             Fix: run `llmenv doctor` to check the memory server and its version"
        ),
    }
    Ok(lines.filter_map(topic_line).collect())
}

fn topic_line(line: &str) -> Option<TopicCount> {
    // The topic can hold ": " itself, so the count is read from the end.
    let (name, count) = line.trim().strip_suffix(" memories")?.rsplit_once(": ")?;
    Some(TopicCount {
        name: name.to_string(),
        count: count.parse().ok()?,
    })
}

/// Whether icm treats `topic` as user identity, which it sends with every project
/// (`is_preference_topic` in `crates/icm-core/src/wake_up.rs`).
fn is_preference(topic: &str) -> bool {
    let lower = topic.to_lowercase();
    lower == "identity"
        || lower.contains("preference")
        || lower.starts_with("user-")
        || lower.starts_with("user.")
}

/// Whether the project filter of icm includes `topic` for `project`: each part of the project name
/// is a whole part of the topic name, in any letter case (`project_matches` in
/// `crates/icm-core/src/wake_up.rs`). An empty project includes every topic.
pub(crate) fn in_project(topic: &str, project: &str) -> bool {
    let parts = |text: &str| -> Vec<String> {
        text.split(['-', '.', '_', '/', ':'])
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let topic_parts = parts(topic);
    is_preference(topic) || parts(project).iter().all(|p| topic_parts.contains(p))
}

/// Whether prune must keep every record of `topic`, because other projects use it. `global` is the
/// `global_topics` list of the memory entry.
pub(crate) fn is_protected(topic: &str, global: &[String]) -> bool {
    is_preference(topic)
        || topic == "errors-resolved"
        || topic == "llmenv-scope-context"
        || topic.starts_with("llmenv-tag:")
        || topic.starts_with("llmenv-bundle:")
        || global.iter().any(|g| g == topic)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn topic(name: &str, count: usize) -> TopicCount {
        TopicCount {
            name: name.into(),
            count,
        }
    }

    #[test]
    fn the_reply_gives_each_topic_and_no_group_line() {
        let reply = "Topics:\n  adium: 1 memories\n  odd: name: 12 memories\n  [llmenv-tag] (5 \
                     total):\n    llmenv-tag:home: 5 memories\n";
        assert_eq!(
            parse(reply).unwrap(),
            [
                topic("adium", 1),
                topic("odd: name", 12),
                topic("llmenv-tag:home", 5)
            ]
        );
    }

    #[test]
    fn an_empty_store_has_no_topics_and_another_reply_is_an_error() {
        assert!(parse("No topics yet.").unwrap().is_empty());
        for bad in ["", "[]", "failed to list topics: x"] {
            let err = parse(bad).unwrap_err().to_string();
            assert!(err.contains("Fix: run `llmenv doctor`"), "{err}");
        }
    }

    // The cases of icm's own `project_matches_segment_aware` test, plus the shared topics.
    #[test]
    fn a_topic_belongs_to_a_project_by_whole_name_parts() {
        for (name, project, expected) in [
            ("decisions-icm-core", "icm", true),
            ("decisions-icm-core", "icm-core", true),
            ("Decisions.ICM", "icm", true),
            ("icmp-notes", "icm", false),
            ("decisions-icm", "icm-core", false),
            ("decisions-my-llmenv", "llmenv", true),
            ("decisions-llmenv", "my-llmenv", false),
            ("preferences", "icm", true),
            ("user-ben", "icm", true),
            ("errors-resolved", "icm", false),
            ("anything", "", true),
        ] {
            assert_eq!(in_project(name, project), expected, "{name} in {project}");
        }
    }

    #[test]
    fn shared_topics_are_protected() {
        let global = vec!["team-facts".to_string()];
        for name in [
            "preferences",
            "preferences-editor",
            "identity",
            "user-ben",
            "errors-resolved",
            "llmenv-tag:home",
            "llmenv-bundle:base",
            "llmenv-scope-context",
            "team-facts",
        ] {
            assert!(is_protected(name, &global), "{name}");
        }
        for name in ["context-llmenv", "team-facts-old", "errors-resolved-llmenv"] {
            assert!(!is_protected(name, &global), "{name}");
        }
    }

    proptest! {
        #[test]
        fn each_topic_line_reads_back(
            names in proptest::collection::vec("[a-z][a-z:. -]{0,10}[a-z]", 0..6),
            count in 0usize..5000,
        ) {
            let mut reply = "Topics:\n".to_string();
            for name in &names {
                reply.push_str(&format!("  {name}: {count} memories\n"));
            }
            let expected: Vec<TopicCount> = names.iter().map(|n| topic(n, count)).collect();
            prop_assert_eq!(parse(&reply).unwrap(), expected);
        }
    }
}
