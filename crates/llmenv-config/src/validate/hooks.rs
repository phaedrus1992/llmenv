//! Checks of the hook entries: each handler has the field its type needs.

use super::ValidateError;
use crate::{Hook, HookHandlerKind, MAX_HOOK_TIMEOUT_SECS};

/// A hook whose `kind` doesn't match its `command`/`tool` field is schema-valid but produces a
/// silent no-op in the generated engine config (Claude Code emits `{"type":"command"}` with no
/// command key and runs nothing; Crush rejects it at load time). Fail fast here instead,
/// mirroring the `McpStdioMissingCommand` check of `servers::validate_transport`.
///
/// `on_failure` is read for a command hook only, so an `mcp_tool` hook that sets it is an error
/// instead of a key the engine ignores (#3101).
///
/// `timeout` is a number of seconds from 1 to [`MAX_HOOK_TIMEOUT_SECS`]. A zero would end the
/// hook at once on opencode, and a value past the cap would end it at once there too (#3931).
///
/// # Errors
/// The first hook whose handler lacks the field its type needs, that sets `on_failure` on a hook
/// that is not a command, or whose `timeout` is out of range.
pub fn validate_hooks(hooks: &[Hook]) -> Result<(), ValidateError> {
    let is_missing = |field: &Option<String>| field.as_deref().unwrap_or("").is_empty();
    for hook in hooks {
        let event = || hook.event.clone();
        if let Some(value) = hook.handler.timeout
            && !(1..=MAX_HOOK_TIMEOUT_SECS).contains(&value)
        {
            return Err(ValidateError::HookTimeoutOutOfRange {
                event: event(),
                value,
                max: MAX_HOOK_TIMEOUT_SECS,
            });
        }
        match hook.handler.kind {
            HookHandlerKind::Command if is_missing(&hook.handler.command) => {
                return Err(ValidateError::HookCommandMissingCommand { event: event() });
            }
            HookHandlerKind::McpTool if is_missing(&hook.handler.tool) => {
                return Err(ValidateError::HookMcpToolMissingTool { event: event() });
            }
            HookHandlerKind::McpTool if hook.handler.on_failure.is_some() => {
                return Err(ValidateError::HookOnFailureNeedsCommand { event: event() });
            }
            HookHandlerKind::Command | HookHandlerKind::McpTool => {}
        }
    }
    Ok(())
}
