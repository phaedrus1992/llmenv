//! Why a `plugin-collection` entry cannot be read.

use thiserror::Error;

/// Why an entry cannot be read.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PluginRefError {
    #[error("must be '<marketplace>:<plugin>' or '<marketplace>:<plugin>@<pin>'")]
    Shape,
    #[error(
        "the pin '{0}' is not a major version such as '5', a full version such as '5.9.2', or a \
         commit id of 40 or 64 lowercase hex digits"
    )]
    Pin(String),
}
