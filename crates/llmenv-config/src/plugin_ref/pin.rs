//! The `@<pin>` part of a `plugin-collection` entry.

use std::fmt;

use semver::Version;

use super::PluginRefError;

/// The version that an entry holds a plugin at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pin {
    /// The newest release with this major number.
    Major(u64),
    /// Exactly this version.
    Exact(Version),
    /// This commit of the marketplace.
    Commit(String),
}

impl fmt::Display for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Major(major) => write!(f, "{major}"),
            Self::Exact(version) => write!(f, "{version}"),
            Self::Commit(sha) => f.write_str(sha),
        }
    }
}

pub(super) fn parse_pin(text: &str) -> Result<Pin, PluginRefError> {
    let invalid = || PluginRefError::Pin(text.to_owned());
    let is_hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    if matches!(text.len(), 40 | 64) && text.bytes().all(is_hex) {
        return Ok(Pin::Commit(text.to_owned()));
    }
    // A longer run of digits is no real major number.
    if (1..=5).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse().map(Pin::Major).map_err(|_| invalid());
    }
    Version::parse(text).map(Pin::Exact).map_err(|_| invalid())
}
