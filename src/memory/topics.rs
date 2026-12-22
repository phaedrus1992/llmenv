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
/// The reply, or one line of it, is not as icm writes it. A line that is dropped would make a
/// topic look absent.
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
    lines
        .filter(|line| !line.trim().is_empty() && !is_group_line(line))
        .map(|line| {
            topic_line(line).ok_or_else(|| {
                anyhow::anyhow!(
                    "cannot read the line {:?} of the icm_memory_list_topics reply. Fix: check \
                     the icm version, and report the line to llmenv",
                    crate::util::strip_unsafe_chars(line)
                )
            })
        })
        .collect()
}

/// Whether `line` is the `[prefix] (<count> total):` line above the topics with a colon.
fn is_group_line(line: &str) -> bool {
    line.trim_start().starts_with('[') && line.ends_with(" total):")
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
    is_preference(topic) || belongs_to(topic, project)
}

/// The parts of a name, as icm splits it.
fn parts(text: &str) -> Vec<String> {
    text.split(['-', '.', '_', '/', ':'])
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The kinds of topic whose name is the kind, a dash, and a whole project name.
const PROJECT_TOPICS: [&str; 5] = [
    "context",
    "decisions",
    "web-fetch",
    "errors-resolved",
    "llmenv-consolidation",
];

/// The project that the name of `topic` states, or `None` for a name of another form. A kind alone,
/// such as `web-fetch`, states that the topic is of no project.
fn stated_project(topic: &str) -> Option<Vec<String>> {
    let lower = topic.to_lowercase();
    PROJECT_TOPICS
        .iter()
        .filter_map(|kind| lower.strip_prefix(kind))
        .find(|rest| rest.is_empty() || rest.starts_with('-'))
        .map(parts)
}

/// The topics of `all` that prune can read for `project`, and the shared ones. icm gives
/// `decisions-my-llmenv` to the project `llmenv`, and `web-fetch-other` to a project `web`, because
/// they hold those parts. A delete must not follow that rule. So a topic that states a project must
/// state this one, and another topic must not hold the name of a second project.
pub(crate) fn own_topics(all: Vec<TopicCount>, project: &str) -> Vec<TopicCount> {
    let own = parts(project);
    if own.is_empty() {
        return all;
    }
    let others: Vec<Vec<String>> = all
        .iter()
        .filter_map(|t| stated_project(&t.name))
        .filter(|other| !holds(&own, other))
        .collect();
    let is_own = |topic: &str| match stated_project(topic) {
        Some(stated) => stated == own,
        None => {
            let topic = parts(topic);
            holds(&topic, &own) && !others.iter().any(|other| holds(&topic, other))
        }
    };
    all.into_iter()
        .filter(|t| is_preference(&t.name) || is_own(&t.name))
        .collect()
}

/// Whether each part of `project` is a part of `topic`.
fn belongs_to(topic: &str, project: &str) -> bool {
    holds(&parts(topic), &parts(project))
}

/// Whether `name` holds each part of `project`.
fn holds(name: &[String], project: &[String]) -> bool {
    project.iter().all(|p| name.contains(p))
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
    fn a_line_that_is_not_a_topic_is_an_error() {
        let err = parse("Topics:\n  a: 1 memories\n  b: 2 entries\n").unwrap_err();
        assert!(err.to_string().contains("b: 2 entries"), "{err}");
        assert_eq!(parse("Topics:\n\n  a: 1 memories\n").unwrap().len(), 1);
    }

    #[test]
    fn a_delete_leaves_out_the_topics_of_a_project_with_a_longer_name() {
        let all: Vec<TopicCount> = [
            "context-llmenv",
            "decisions-llmenv",
            "web-fetch-llmenv",
            "decisions-my-llmenv",
            "web-fetch-my-llmenv",
            "context-other",
            "preferences",
        ]
        .iter()
        .map(|n| topic(n, 1))
        .collect();
        let names = |project: &str| -> Vec<String> {
            own_topics(all.clone(), project)
                .into_iter()
                .map(|t| t.name)
                .collect()
        };
        assert_eq!(
            names("llmenv"),
            [
                "context-llmenv",
                "decisions-llmenv",
                "web-fetch-llmenv",
                "preferences"
            ]
        );
        assert_eq!(
            names("my-llmenv"),
            ["decisions-my-llmenv", "web-fetch-my-llmenv", "preferences"]
        );
        assert_eq!(names("").len(), all.len());
    }

    // A project name can also be a common part of a topic name.
    #[test]
    fn a_delete_leaves_out_the_topics_of_other_projects() {
        let all = [
            "context-other",
            "decisions-other",
            "web-fetch-other",
            "web-fetch-my-llmenv",
            "errors-resolved-other",
            "llmenv-consolidation-other",
            "llmenv-notes-other",
            "web-notes",
            "web-fetch",
            "Context-Web",
            "llmenv-notes",
        ];
        let own = |project: &str| -> Vec<String> {
            let all = all.iter().map(|n| topic(n, 1)).collect();
            let own = own_topics(all, project).into_iter();
            own.map(|t| t.name).collect()
        };
        assert_eq!(own("web"), ["web-notes", "Context-Web"]);
        assert_eq!(own("llmenv"), ["llmenv-notes"]);
        for project in ["context", "decisions", "fetch", "errors", "consolidation"] {
            assert!(own(project).is_empty(), "{project}: {:?}", own(project));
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

        #[test]
        fn any_reply_gives_topics_or_an_error(reply in "\\PC{0,40}(\n\\PC{0,40}){0,5}") {
            for reply in [reply.clone(), format!("Topics:\n{reply}")] {
                if let Ok(topics) = parse(&reply) {
                    prop_assert!(topics.len() <= reply.lines().count());
                }
            }
        }

        // A delete is permanent, so no list of topics may give prune a topic of another project.
        #[test]
        fn no_topic_of_another_project_is_own(
            kinds in proptest::collection::vec((0usize..5, "[a-c](-[a-c]){0,2}"), 0..12),
            others in proptest::collection::vec("[a-c](-[a-c]){0,3}", 0..6),
            project in "[a-c](-[a-c]){0,2}",
        ) {
            let stated: Vec<String> =
                kinds.iter().map(|(k, p)| format!("{}-{p}", PROJECT_TOPICS[*k])).collect();
            let all = stated.iter().chain(&others).map(|n| topic(n, 1)).collect();
            let own: Vec<String> = own_topics(all, &project).into_iter().map(|t| t.name).collect();
            for (name, (_, named)) in stated.iter().zip(&kinds) {
                prop_assert_eq!(own.contains(name), *named == project, "{}", name);
            }
            for name in others.iter().filter(|n| own.contains(n)) {
                prop_assert!(belongs_to(name, &project));
                for (_, named) in &kinds {
                    prop_assert!(!belongs_to(name, named) || belongs_to(&project, named));
                }
            }
        }
    }
}
