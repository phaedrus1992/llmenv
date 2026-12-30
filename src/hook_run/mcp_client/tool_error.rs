//! The error of a call that the server answered and refused.

/// A tool-level failure (`isError: true`). The server is reachable, so the cause is the call
/// itself or the state of the server.
#[derive(Debug, thiserror::Error)]
#[error("tool {name} reported an error: {text}")]
pub(crate) struct ToolError {
    pub(crate) name: String,
    pub(crate) text: String,
}
