//! The idle limits of `cache.task_retention`, as durations (#4253).

use std::time::Duration;

use llmenv_config::TaskRetention;

use crate::task::TaskState;

/// The limits of the config as durations. `None` turns a limit off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(super) wip: Option<Duration>,
    pub(super) waiting: Option<Duration>,
    pub(super) open: Option<Duration>,
    pub(super) session: Option<Duration>,
}

impl Limits {
    /// The limits that `cache.task_retention` sets.
    #[must_use]
    pub(crate) fn from_config(retention: &TaskRetention) -> Self {
        let window = |hours: Option<u64>| hours.map(TaskRetention::window);
        Self {
            wip: window(retention.wip_hours),
            waiting: window(retention.waiting_hours),
            open: window(retention.open_hours),
            session: window(retention.session_hours),
        }
    }

    /// The limit of a task in `state`. A task that is `done` has none.
    pub(super) fn for_state(&self, state: TaskState) -> Option<Duration> {
        match state {
            TaskState::Wip => self.wip,
            TaskState::Waiting => self.waiting,
            TaskState::Open => self.open,
            TaskState::Done => None,
        }
    }
}
