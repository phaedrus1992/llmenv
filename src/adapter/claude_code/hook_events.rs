//! Which hook events llmenv registers for Claude Code, and the gate of each one.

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
