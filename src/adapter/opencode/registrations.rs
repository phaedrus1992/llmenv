//! The hook registrations of opencode.

use super::hook_bridge;
use crate::merge::MergedManifest;

/// The gate and lifecycle registrations for `manifest`. The every-tool session-log entry runs the
/// gate too, so when it is present the gate needs no entry of its own (#1442).
pub(super) fn registrations(
    manifest: &MergedManifest,
) -> anyhow::Result<(Vec<&'static str>, Vec<hook_bridge::LifecycleHook>)> {
    let gate = hook_bridge::pre_tool_hook_tools(manifest);
    let lifecycle = lifecycle_hooks(manifest, !gate.is_empty())?;
    if lifecycle.iter().any(|h| h.event == "PreToolUse") {
        Ok((Vec::new(), lifecycle))
    } else {
        Ok((gate, lifecycle))
    }
}

/// The lifecycle registrations of the engine-neutral events that opencode can fire (#1439, #382,
/// #499, #317, #231). `gate_needed` says that the `pre_tool_use` gate names tools. A session-log
/// entry for `pre_tool_use` runs on every tool call, so it carries the gate's fail-closed run and
/// replaces the gate's own entry (#1442).
fn lifecycle_hooks(
    manifest: &MergedManifest,
    gate_needed: bool,
) -> anyhow::Result<Vec<hook_bridge::LifecycleHook>> {
    let hook = |event: &'static str, neutral: &str, fail_closed: bool| {
        Ok::<_, anyhow::Error>(hook_bridge::LifecycleHook {
            event,
            command: crate::adapter::hook_program::hook_command(&format!(
                "hook-run {neutral} --engine opencode"
            ))?,
            fail_closed,
        })
    };
    let mut out = vec![
        hook("SessionStart", "session_start", false)?,
        hook("SessionEnd", "session_end", false)?,
    ];
    let turn_start = crate::adapter::lifecycle_event_registered(manifest, "turn_start");
    // #317: the rules digest runs on UserPromptSubmit, so the layer registers the event itself.
    if crate::adapter::slippage_rule_reinjection_enabled(manifest)
        && !manifest.session_log.any_sink_enabled()
        && !turn_start
    {
        out.push(hook("UserPromptSubmit", "user_prompt_submit", false)?);
    }
    // #499: continuous per-prompt memory recall, gated because it runs on every prompt.
    if turn_start {
        out.push(hook("UserPromptSubmit", "turn_start", false)?);
    }
    if manifest.session_log.any_sink_enabled() {
        out.push(hook("UserPromptSubmit", "user_prompt_submit", false)?);
        out.push(hook("PreToolUse", "pre_tool_use", gate_needed)?);
        out.push(hook("PostToolUse", "post_tool_use", false)?);
        out.push(hook("Stop", "stop", false)?);
    } else if crate::adapter::lifecycle_event_registered(manifest, "stop") {
        // #231/#317: the task tracker's Stop reminder and the self-critique layer each need their
        // own registration. The `else` keeps a session-log setup from registering `Stop` twice.
        out.push(hook("Stop", "stop", false)?);
    }
    Ok(out)
}
