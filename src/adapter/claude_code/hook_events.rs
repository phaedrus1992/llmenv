//! Which hook events llmenv registers for Claude Code, and the gate of each one.

use crate::mcp::resolve::MEMORY_MCP_NAME;
use crate::merge::MergedManifest;

/// `(engine-neutral event, native Claude event)` pairs for the always-on
/// baseline hooks. Registered unconditionally — `hook-run` itself no-ops
/// cheaply when neither memory nor session logging is configured — so this
/// also closes the long-standing gap where `hook-run` existed but was never
/// wired into settings.json (memory wake-up/store never fired). Continuous
/// per-prompt memory recall (`turn_start` / `UserPromptSubmit`, #499) is wired
/// separately in `generate_settings_json`, gated on `icm_active` rather than
/// unconditional like these two (performance-sensitive: runs on every prompt).
pub(super) const BASELINE_HOOK_EVENTS: &[(&str, &str)] = &[
    ("session_start", "SessionStart"),
    ("session_end", "SessionEnd"),
    // #2398: records the new model in the session's agent-config document.
    ("post_model_switch", "PostModelSwitch"),
    // #4286: the session log records each call that prompted or was refused.
    ("permission_request", "PermissionRequest"),
    ("permission_denied", "PermissionDenied"),
];

/// Which engine-neutral lifecycle events get a `hook-run` registration for this
/// manifest, and why.
///
/// Exists so `llmenv doctor` reports what `generate_settings_json` actually
/// writes (#741) rather than re-deriving it from scratch.
///
/// `turn_start`'s gate is read straight from here by the generator.
/// `session_start`/`session_end` come from `BASELINE_HOOK_EVENTS`
/// unconditionally, and `stop` is still derived independently in the
/// session-log/task-tracker branch — folding that one in would mean
/// restructuring how the whole session-log event set is emitted.
///
/// `lifecycle_registrations_match_the_generated_settings` is what keeps the
/// independent gates honest: it renders settings for each combination and
/// asserts this function agrees. Session logging is on in a default manifest,
/// so fixtures that leave it that way can't tell the two halves of `stop`'s
/// condition apart — the cases that disable it are the ones that make the
/// assertion capable of failing.
pub(crate) fn lifecycle_hook_registrations(
    manifest: &MergedManifest,
) -> Vec<(&'static str, bool, &'static str)> {
    let icm_active = manifest.mcps.iter().any(|m| m.name == MEMORY_MCP_NAME);
    // #2249: the adaptive recall hooks are the ones `adaptive_recall: false` turns
    // off; an ICM entry without resolved settings uses the default, which is on.
    let adaptive_recall = manifest.mcps.iter().any(|m| {
        m.name == MEMORY_MCP_NAME && m.memory_hook.as_ref().is_none_or(|h| h.adaptive_recall)
    });
    let session_log = manifest.session_log.any_sink_enabled();
    let task_tracker = manifest
        .capabilities
        .features
        .as_ref()
        .and_then(|f| f.task_tracker.as_ref())
        .is_some_and(|t| t.enabled);
    // #317: the self-critique layer runs on Stop, so enabling it has to be a
    // reason to register the event. Without this the layer is a phantom —
    // config accepts it, `doctor` would report it, and nothing ever fires.
    let slippage_critique = manifest
        .capabilities
        .features
        .as_ref()
        .and_then(|f| f.slippage.as_ref())
        .is_some_and(|s| s.enabled && s.self_critique);
    vec![
        ("session_start", true, "always registered"),
        ("session_end", true, "always registered"),
        ("post_model_switch", true, "always registered"),
        ("permission_request", true, "always registered"),
        ("permission_denied", true, "always registered"),
        (
            "turn_start",
            icm_active,
            "needs a memory backend (features.memory)",
        ),
        (
            "post_tool_batch",
            adaptive_recall,
            "needs a memory backend with adaptive_recall on (features.memory)",
        ),
        (
            "post_tool_use_failure",
            adaptive_recall,
            "needs a memory backend with adaptive_recall on (features.memory)",
        ),
        (
            "subagent_start",
            adaptive_recall,
            "needs a memory backend with adaptive_recall on (features.memory)",
        ),
        (
            "stop",
            session_log || task_tracker || slippage_critique,
            "needs session logging, features.task_tracker, or slippage self_critique",
        ),
    ]
}

/// `(engine-neutral event, native Claude event)` pairs registered for adaptive
/// ICM recall (#2249) when a memory backend is active.
pub(super) const ADAPTIVE_RECALL_HOOK_EVENTS: &[(&str, &str)] = &[
    ("post_tool_batch", "PostToolBatch"),
    ("post_tool_use_failure", "PostToolUseFailure"),
    ("subagent_start", "SubagentStart"),
];

/// `(engine-neutral event, native Claude event)` pairs registered when any
/// session-log sink is enabled — per-hook prompt/tool-use capture (#382).
pub(super) const SESSION_LOG_HOOK_EVENTS: &[(&str, &str)] = &[
    ("user_prompt_submit", "UserPromptSubmit"),
    ("pre_tool_use", "PreToolUse"),
    ("post_tool_use", "PostToolUse"),
    ("notification", "Notification"),
    ("stop", "Stop"),
    ("subagent_stop", "SubagentStop"),
    ("pre_compact", "PreCompact"),
];
