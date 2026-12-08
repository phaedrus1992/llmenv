//! Which tasks and sessions are stale, as a pure function of the store and the clock (#4253).

use std::time::{Duration, SystemTime};

use super::limits::Limits;
use crate::task::Task;
use crate::task::session::Session;

/// A stale item and the rule that made it stale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stale {
    Task { slug: String, rule: String },
    Session { id: String, rule: String },
}

impl Stale {
    /// The rule that made the item stale.
    #[must_use]
    pub(crate) fn rule(&self) -> &str {
        match self {
            Self::Task { rule, .. } | Self::Session { rule, .. } => rule,
        }
    }

    /// The item, as `task <slug>` or `session <id>`.
    #[must_use]
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Task { slug, .. } => format!("task {slug}"),
            Self::Session { id, .. } => format!("session {id}"),
        }
    }
}

/// The age of `stamp` at `now`. A stamp that does not parse, or lies in the future, has no age, so
/// the item stays: a wrong close is worse than a late one.
fn age_of(stamp: &str, now: SystemTime, what: &str) -> Option<Duration> {
    let at = match crate::util::time::parse_rfc3339(stamp) {
        Ok(at) => at,
        Err(e) => {
            tracing::warn!("{what} has an unreadable time and is not swept: {e:#}");
            return None;
        }
    };
    now.duration_since(at).ok()
}

/// The stale sessions, then the stale tasks of the other sessions. The tasks of a stale session
/// are not listed again, because finishing the session abandons them.
#[must_use]
pub(crate) fn plan(
    tasks: &[Task],
    sessions: &[Session],
    limits: &Limits,
    now: SystemTime,
) -> Vec<Stale> {
    let mut stale = Vec::new();
    let mut stale_sessions = Vec::new();
    for session in sessions {
        if let Some(rule) = session_rule(session, limits, now) {
            stale_sessions.push(session.id.as_str());
            stale.push(Stale::Session {
                id: session.id.clone(),
                rule,
            });
        }
    }
    for task in tasks.iter().filter(|t| !t.is_settled()) {
        if task
            .session
            .as_deref()
            .is_some_and(|id| stale_sessions.contains(&id))
        {
            continue;
        }
        if let Some(rule) = task_rule(task, limits, now) {
            stale.push(Stale::Task {
                slug: task.slug.clone(),
                rule,
            });
        }
    }
    stale
}

/// Why `session` is stale, or `None` when it is not.
pub(super) fn session_rule(session: &Session, limits: &Limits, now: SystemTime) -> Option<String> {
    if !session.is_open() {
        return None;
    }
    let limit = limits.session?;
    let what = format!("session {}", session.id);
    let age = age_of(&session.last_activity, now, &what).filter(|age| *age > limit)?;
    Some(format!(
        "open session with no activity for {}",
        crate::util::time::format_age(age)
    ))
}

/// Why `task` is stale, or `None` when it is not.
pub(super) fn task_rule(task: &Task, limits: &Limits, now: SystemTime) -> Option<String> {
    if task.session.is_none() {
        return Some("belongs to no session".to_owned());
    }
    let limit = limits.for_state(task.state)?;
    let what = format!("task {}", task.slug);
    let age = age_of(&task.updated_at, now, &what).filter(|age| *age > limit)?;
    Some(format!(
        "{} with no update for {}",
        task.state.as_str(),
        crate::util::time::format_age(age)
    ))
}
