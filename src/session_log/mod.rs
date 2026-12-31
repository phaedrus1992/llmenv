//! Session logging: a single `SessionLogEvent` stream that fans out to two
//! independent sinks — a local JSONL file and ICM's transcript store via the
//! ICM MCP. See `docs/superpowers/specs/2026-06-30-icm-transcript-session-logging-design.md`.

/// A failure with the notice that names the part to check. A job that can fail at two stages
/// carries the notice of the stage that failed, so the reader is not sent to a component that the
/// job never contacted (#4216).
#[derive(Debug)]
pub(crate) struct Failure {
    /// The notice for the agent. It holds no cause, because the cause can quote other text and
    /// the notice spool is read by whichever project runs the next hook (#3507).
    notice: &'static str,
    /// The cause, for the log and for the caller's own error.
    error: anyhow::Error,
}

pub(crate) mod count;
pub(crate) mod detached;
pub(crate) mod detached_log;
pub(crate) mod dispatch;
pub mod event;
pub mod file_sink;
pub(crate) mod prune;
pub(crate) mod queue;
pub(crate) mod reaper;
pub(crate) mod redact;
pub(crate) mod rotation;
pub mod scope_header;
mod shrink;
pub(crate) mod state;
pub mod tracing_layer;
pub(crate) mod transcript;
pub(crate) mod transcript_queue;
pub(crate) mod unseen;

pub(crate) use detached_log::{
    detached_child_log_path, redirect_stderr_to_bounded_log, redirect_stderr_to_detached_log,
};
pub(crate) use file_sink::default_file_path;
pub(crate) mod sink_path;
pub use file_sink::FileSink;
pub(crate) use file_sink::resolve_file_path;
pub(crate) use reaper::reap_session_log;
pub(crate) use scope_header::{ScopeContext, scope_header_content, scope_metadata_json};
pub use sink_path::{SinkPathError, resolve_sink_path};
pub use tracing_layer::FileLogLayer;
