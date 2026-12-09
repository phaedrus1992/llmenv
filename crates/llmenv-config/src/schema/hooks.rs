//! The hook entries of a config or a bundle.

use serde::{Deserialize, Serialize};

/// The longest `handler.timeout`, in seconds: one day. A timer of the opencode plugin counts
/// milliseconds and runs at once when the count passes 2^31, about 24 days, so a larger value
/// would kill the hook at the start. No hook needs a day, and a value near it is a mistake.
pub const MAX_HOOK_TIMEOUT_SECS: u32 = 86_400;

/// A hook registration. `command` paths in `handler` are bundle-relative when
/// declared in a `bundle.yaml`, resolved at materialize time.
///
/// A key that the generator does not carry is an error, as for the handler (#3931).
#[derive(Debug, Clone, Deserialize, Serialize, Eq)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub event: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matcher: Option<String>,
    pub handler: HookHandler,
    #[serde(skip)]
    pub bundle_origin: Option<std::path::PathBuf>,
}

impl PartialEq for Hook {
    fn eq(&self, other: &Self) -> bool {
        self.event == other.event && self.matcher == other.matcher && self.handler == other.handler
    }
}

/// A hook handler. `type` selects the mechanism; `command` is set for
/// `command`-type handlers, `tool` for `mcp_tool`-type.
///
/// A key that the generator does not carry is an error, not a silent loss: `llmenv validate`
/// names it (#3931).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HookHandler {
    #[serde(rename = "type")]
    pub kind: HookHandlerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// What the engine does when the hook cannot start, times out, or exits with an unexpected
    /// code. Unset means the engine default, which lets the action through (#3101).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_failure: Option<HookOnFailure>,
    /// How long the engine lets the hook run, in seconds. Unset means the engine default. Claude
    /// Code, opencode, and Crush read it (#3931).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
}

/// The engine action when a hook fails to run. Only Claude Code 2.1.295 and later read it (#3101).
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HookOnFailure {
    /// Block the action, so a guard that cannot run fails closed.
    Block,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HookHandlerKind {
    Command,
    McpTool,
}

/// Drop repeated hooks and keep the first, in order. Two hooks that differ only by `on_failure`
/// are one guard, so the stricter setting wins: when any copy blocks, the kept hook blocks (#3101).
pub fn dedup_hooks(hooks: &mut Vec<Hook>) {
    let mut kept: Vec<Hook> = Vec::with_capacity(hooks.len());
    for hook in hooks.drain(..) {
        match kept.iter_mut().find(|k| k.same_guard(&hook)) {
            Some(k) => {
                k.handler.on_failure = k.handler.on_failure.or(hook.handler.on_failure);
                k.handler.timeout = k.handler.timeout.or(hook.handler.timeout);
            }
            None => kept.push(hook),
        }
    }
    *hooks = kept;
}

impl Hook {
    /// Whether `other` runs the same handler on the same event and matcher, whatever its
    /// `on_failure` is. A command path is relative to its bundle, so two bundles that spell one
    /// command run two different files.
    fn same_guard(&self, other: &Self) -> bool {
        self.bundle_origin == other.bundle_origin
            && self.event == other.event
            && self.matcher == other.matcher
            && self.handler.kind == other.handler.kind
            && self.handler.command == other.handler.command
            && self.handler.tool == other.handler.tool
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn hook(command: &str, on_failure: Option<HookOnFailure>) -> Hook {
        Hook {
            event: "PreToolUse".into(),
            matcher: None,
            handler: HookHandler {
                kind: HookHandlerKind::Command,
                command: Some(command.into()),
                tool: None,
                on_failure,
                timeout: None,
            },
            bundle_origin: None,
        }
    }

    #[test]
    fn hooks_are_equal_when_event_matcher_and_handler_match_whatever_the_bundle() {
        let a = hook("bash a.sh", None);
        let mut other_bundle = hook("bash a.sh", None);
        other_bundle.bundle_origin = Some("/bundles/b".into());
        assert_eq!(a, other_bundle);

        let mut other_event = hook("bash a.sh", None);
        other_event.event = "Stop".into();
        assert_ne!(a, other_event);

        let mut other_matcher = hook("bash a.sh", None);
        other_matcher.matcher = Some("Bash".into());
        assert_ne!(a, other_matcher);

        assert_ne!(a, hook("bash b.sh", None));
    }

    #[test]
    fn the_same_relative_command_of_two_bundles_is_two_guards() {
        let mut a = hook("bash hooks/guard.sh", None);
        a.bundle_origin = Some("/bundles/a".into());
        let mut b = hook("bash hooks/guard.sh", Some(HookOnFailure::Block));
        b.bundle_origin = Some("/bundles/b".into());
        let mut hooks = vec![a, b];
        dedup_hooks(&mut hooks);
        assert_eq!(hooks.len(), 2);
        assert_eq!(hooks[0].handler.on_failure, None);
    }

    #[test]
    fn a_guard_set_twice_is_kept_once_and_blocks_when_any_copy_blocks() {
        let mut hooks = vec![
            hook("a.sh", None),
            hook("b.sh", None),
            hook("a.sh", Some(HookOnFailure::Block)),
            hook("a.sh", None),
        ];
        dedup_hooks(&mut hooks);
        assert_eq!(
            hooks,
            vec![hook("a.sh", Some(HookOnFailure::Block)), hook("b.sh", None)]
        );
    }

    proptest! {
        /// After the dedup each guard appears once, in first-seen order, and it blocks exactly
        /// when one of its copies blocked.
        #[test]
        fn each_guard_is_kept_once_with_the_strictest_setting(
            items in proptest::collection::vec((0usize..4, any::<bool>()), 0..12),
        ) {
            let mut hooks: Vec<Hook> = items
                .iter()
                .map(|(i, block)| hook(&format!("g{i}.sh"), block.then_some(HookOnFailure::Block)))
                .collect();
            dedup_hooks(&mut hooks);
            let mut order: Vec<usize> = Vec::new();
            for (i, _) in &items {
                if !order.contains(i) {
                    order.push(*i);
                }
            }
            prop_assert_eq!(hooks.len(), order.len());
            for (h, i) in hooks.iter().zip(&order) {
                let want = format!("g{i}.sh");
                prop_assert_eq!(h.handler.command.as_deref(), Some(want.as_str()));
                let any_block = items.iter().any(|(j, b)| j == i && *b);
                prop_assert_eq!(h.handler.on_failure.is_some(), any_block);
            }
        }

        /// A hook with any `on_failure` and any `timeout` survives a YAML round trip.
        #[test]
        fn a_hook_round_trips_through_yaml(
            command in "[a-z]{1,8}\\.sh",
            matcher in proptest::option::of("[A-Za-z|]{1,8}"),
            block in any::<bool>(),
            timeout in proptest::option::of(any::<u32>()),
        ) {
            let mut original = hook(&command, block.then_some(HookOnFailure::Block));
            original.matcher = matcher;
            original.handler.timeout = timeout;
            let text = serde_yaml::to_string(&original).unwrap();
            let back: Hook = serde_yaml::from_str(&text).unwrap();
            prop_assert_eq!(back, original);
        }
    }

    /// #3931: a handler key that the generator does not carry is an error that names the key,
    /// not a silent loss.
    #[test]
    fn an_unknown_handler_key_is_an_error_that_names_it() {
        let yaml = "event: PreToolUse\nhandler:\n  type: command\n  command: g.sh\n  retries: 3\n";
        let err = serde_yaml::from_str::<Hook>(yaml).unwrap_err().to_string();
        assert!(err.contains("retries"), "{err}");
    }

    /// #3931: `timeout` is a key of a handler, in seconds.
    #[test]
    fn a_handler_timeout_is_read_in_seconds() {
        let yaml =
            "event: SessionStart\nhandler:\n  type: command\n  command: g.sh\n  timeout: 10\n";
        let hook: Hook = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(hook.handler.timeout, Some(10));
    }

    /// #3931: two copies of one hook keep a timeout that either sets, as `on_failure` does.
    #[test]
    fn dedup_keeps_a_timeout_that_a_later_copy_sets() {
        let mut with_timeout = hook("g.sh", None);
        with_timeout.handler.timeout = Some(12);
        let mut hooks = vec![hook("g.sh", None), with_timeout];
        dedup_hooks(&mut hooks);
        assert_eq!(hooks.len(), 1);
        assert_eq!(hooks[0].handler.timeout, Some(12));
    }
}
