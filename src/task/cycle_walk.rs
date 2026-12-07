//! The walk that both cycle checks share: the `blocked_on` links and the parent links. A task
//! cannot be blocked on itself, and it cannot be its own ancestor, directly or through other tasks.

use std::collections::{HashMap, HashSet};

use super::Task;

/// How a walk over task links ended.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum WalkEnd {
    /// The walk reached the target.
    Reached,
    /// The walk met this task twice. Only a walk with `loop_ends_walk` reports it.
    Loop(String),
    /// Every link was followed and the target never appeared.
    Exhausted,
}

/// Follow the links from `start` depth first and report how the walk ended. With no `target`, the
/// walk only looks for a loop. `next` returns the
/// tasks that `current` links to, and its error ends the walk. A task met twice is skipped, unless
/// `loop_ends_walk` is set. Then the walk ends at once with that task.
///
/// # Errors
/// Returns the error of `next`.
pub(super) fn walk_to(
    start: &str,
    target: Option<&str>,
    loop_ends_walk: bool,
    mut next: impl FnMut(&str) -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<WalkEnd> {
    let mut visited = HashSet::new();
    let mut stack = vec![start.to_string()];
    while let Some(current) = stack.pop() {
        if target == Some(current.as_str()) {
            return Ok(WalkEnd::Reached);
        }
        if !visited.insert(current.clone()) {
            if loop_ends_walk {
                return Ok(WalkEnd::Loop(current));
            }
            continue;
        }
        stack.extend(next(&current)?);
    }
    Ok(WalkEnd::Exhausted)
}

/// Errs if making `slug` blocked on `on_slug` closes a loop of `blocked_on` links. The walk starts
/// at `on_slug` and follows each blocker in `all_tasks`. It stops at a task that is not in the
/// store, because a dangling blocker is tolerated at load and cannot lead back to `slug`.
///
/// # Errors
/// Errors when the walk reaches `slug`. The message names both tasks and the fix.
pub(super) fn reject_block_cycle(
    all_tasks: &[Task],
    slug: &str,
    on_slug: &str,
) -> anyhow::Result<()> {
    let by_slug: HashMap<&str, &Task> = all_tasks.iter().map(|t| (t.slug.as_str(), t)).collect();
    let blockers = |current: &str| {
        Ok(by_slug
            .get(current)
            .map(|task| task.blocked_on.clone())
            .unwrap_or_default())
    };
    if walk_to(on_slug, Some(slug), false, blockers)? == WalkEnd::Reached {
        anyhow::bail!(
            "task '{slug}' cannot be blocked on '{on_slug}': '{on_slug}' is already blocked, \
             directly or through other tasks, on '{slug}'. Fix: remove one of the blocks in \
             that chain with `llmenv task edit <task> --unblock <blocker>`"
        );
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn task(slug: &str, blocked_on: &[&str]) -> Task {
        serde_json::from_value(serde_json::json!({
            "slug": slug,
            "title": slug,
            "blocked_on": blocked_on,
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
        }))
        .unwrap()
    }

    fn links(
        pairs: &[(&'static str, &'static [&'static str])],
    ) -> impl FnMut(&str) -> anyhow::Result<Vec<String>> {
        let pairs = pairs.to_vec();
        move |current: &str| {
            Ok(pairs
                .iter()
                .find(|(from, _)| *from == current)
                .map(|(_, to)| to.iter().map(ToString::to_string).collect())
                .unwrap_or_default())
        }
    }

    #[test]
    fn the_walk_reports_each_way_it_can_end() {
        let chain = &[("a", &["b"][..]), ("b", &["c"][..])];
        assert_eq!(
            walk_to("a", Some("c"), false, links(chain)).unwrap(),
            WalkEnd::Reached
        );
        assert_eq!(
            walk_to("a", Some("z"), false, links(chain)).unwrap(),
            WalkEnd::Exhausted
        );
        let ring = &[("a", &["b"][..]), ("b", &["a"][..])];
        assert_eq!(
            walk_to("a", Some("z"), false, links(ring)).unwrap(),
            WalkEnd::Exhausted
        );
        assert_eq!(
            walk_to("a", Some("z"), true, links(ring)).unwrap(),
            WalkEnd::Loop("a".to_string())
        );
    }

    #[test]
    fn the_error_of_the_link_function_ends_the_walk() {
        let err = walk_to("a", Some("z"), false, |_| anyhow::bail!("unreadable")).unwrap_err();
        assert!(format!("{err:#}").contains("unreadable"), "{err:#}");
    }

    #[test]
    fn a_direct_loop_is_refused() {
        let all = [task("b", &["a"])];
        let err = reject_block_cycle(&all, "a", "b").unwrap_err();
        assert!(format!("{err:#}").contains("Fix:"), "{err:#}");
    }

    #[test]
    fn a_loop_through_several_tasks_is_refused() {
        let all = [task("b", &["c"]), task("c", &["d"]), task("d", &["a"])];
        assert!(reject_block_cycle(&all, "a", "b").is_err());
    }

    #[test]
    fn a_chain_with_no_return_is_allowed() {
        let all = [task("b", &["c"]), task("c", &[])];
        reject_block_cycle(&all, "a", "b").unwrap();
    }

    #[test]
    fn a_dangling_blocker_ends_the_walk() {
        let all = [task("b", &["gone"])];
        reject_block_cycle(&all, "a", "b").unwrap();
    }

    #[test]
    fn a_loop_that_does_not_reach_the_task_does_not_hang() {
        let all = [task("b", &["c"]), task("c", &["b"])];
        reject_block_cycle(&all, "a", "b").unwrap();
    }

    proptest::proptest! {
        /// The cycle check refuses exactly when a plain walk from the blocker reaches the task.
        #[test]
        fn refuses_exactly_when_the_blocker_reaches_the_task(
            links in proptest::collection::vec((0usize..5, 0usize..5), 0..10),
            from in 0usize..5,
            to in 0usize..5,
        ) {
            let names = ["t0", "t1", "t2", "t3", "t4"];
            let mut all: Vec<Task> = names.iter().map(|n| task(n, &[])).collect();
            for (a, b) in &links {
                let blocked = names[*b].to_string();
                if !all[*a].blocked_on.contains(&blocked) {
                    all[*a].blocked_on.push(blocked);
                }
            }
            let (slug, on) = (names[from], names[to]);
            // Oracle: a breadth walk over blocked_on from `on`, looking for `slug`.
            let mut seen = std::collections::HashSet::new();
            let mut frontier = vec![on.to_string()];
            let mut reached = false;
            while let Some(current) = frontier.pop() {
                if current == slug {
                    reached = true;
                    break;
                }
                if !seen.insert(current.clone()) {
                    continue;
                }
                if let Some(t) = all.iter().find(|t| t.slug == current) {
                    frontier.extend(t.blocked_on.iter().cloned());
                }
            }
            proptest::prop_assert_eq!(reject_block_cycle(&all, slug, on).is_err(), reached);
        }
    }

    proptest::proptest! {
        /// `walk_to` reaches the target exactly when a plain breadth walk does. It reports a loop
        /// only when `loop_ends_walk` is set.
        #[test]
        fn the_walk_agrees_with_a_breadth_walk(
            edges in proptest::collection::vec((0usize..5, 0usize..5), 0..12),
            start in 0usize..5,
            target in 0usize..5,
            loop_ends_walk in proptest::bool::ANY,
        ) {
            let names = ["n0", "n1", "n2", "n3", "n4"];
            let next = |current: &str| -> anyhow::Result<Vec<String>> {
                Ok(edges
                    .iter()
                    .filter(|(from, _)| names[*from] == current)
                    .map(|(_, to)| names[*to].to_string())
                    .collect())
            };
            let end = walk_to(names[start], Some(names[target]), loop_ends_walk, next).unwrap();
            // Oracle: every node reachable from `start`, `start` included.
            let mut seen = std::collections::HashSet::new();
            let mut frontier = vec![start];
            while let Some(n) = frontier.pop() {
                if seen.insert(n) {
                    frontier.extend(edges.iter().filter(|(f, _)| *f == n).map(|(_, t)| *t));
                }
            }
            if matches!(end, WalkEnd::Loop(_)) {
                proptest::prop_assert!(loop_ends_walk, "a loop was reported with loop_ends_walk off");
            } else {
                proptest::prop_assert_eq!(end == WalkEnd::Reached, seen.contains(&target));
            }
        }
    }
}
