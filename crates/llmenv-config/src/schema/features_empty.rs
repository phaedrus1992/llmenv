//! When a feature block declares nothing.

use super::Features;

impl Features {
    /// True when no feature flag is set — the single source of truth for
    /// which fields count, shared by `Capabilities::is_empty()` and
    /// `merge_capabilities`'s features-gate so the two can't drift out of
    /// sync (#1025 — this bug class had already bitten three times:
    /// `throttle`, `task_tracker`, `codebase_memory`).
    pub fn is_empty(&self) -> bool {
        self.memory.is_empty()
            && self.throttle.is_empty()
            && self.codebase_memory.is_empty()
            && self.read_once.is_none()
            && self.repeat_detect.is_none()
            && self.slippage.is_none()
            && self.context_mode.is_none()
            && self.upgrade.is_none()
            && self.task_tracker.is_none()
            && self.cd_guard.is_none()
            && self.launch_proxy.is_none()
            && self.sandbox.is_none()
    }
}
