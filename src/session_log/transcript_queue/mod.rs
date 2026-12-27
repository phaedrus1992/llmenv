//! The transcript queue: one log file for each engine session and memory server.
//! Design: `docs/superpowers/specs/2026-12-22-transcript-queue-design.md`.

use std::path::{Path, PathBuf};

use url::Url;

use crate::hook_run::record_hash::hash_prefix;

pub(crate) mod append;
pub(crate) mod backlog;
pub(crate) mod cursor;
pub(crate) mod drain;
pub(crate) mod group;
pub(crate) mod line;
pub(crate) mod links;
pub(crate) mod outage;
pub(crate) mod prune;
pub(crate) mod send;
pub(crate) mod target;

const FOLDER: &str = "transcript-queue";
/// Beside the folder and never deleted, so two processes never lock two different files.
const LOCK_FILE: &str = "transcript-queue.lock";
pub(crate) const QUEUE_EXTENSION: &str = "jsonl";
pub(crate) const CURSOR_EXTENSION: &str = "pos";
/// The longest engine session id that goes into a file name as it is.
const MAX_SESSION_CHARS: usize = 64;

/// Refuse a path that exists and is not a regular file. A link could move the events to another
/// place, and a FIFO would block the reader.
pub(crate) fn regular_or_absent(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(found) if !found.is_file() => Err(std::io::Error::other(format!(
            "{} is not a regular file",
            path.display()
        ))),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub(crate) fn folder(state_dir: &Path) -> PathBuf {
    state_dir.join(FOLDER)
}

pub(crate) fn lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join(LOCK_FILE)
}

/// A short hash of the scheme, host, port, and path of a server URL. A URL can hold a password
/// or a token, so the URL itself never reaches a file name, a link, or a notice.
pub(crate) fn server_key(url: &str) -> String {
    let parts = Url::parse(url).map_or_else(
        |_| url.to_string(),
        |u| {
            format!(
                "{}://{}:{}{}",
                u.scheme(),
                u.host_str().unwrap_or_default(),
                u.port_or_known_default().unwrap_or_default(),
                u.path()
            )
        },
    );
    hash_prefix(parts.as_bytes())
}

/// The file name of one queue, without an extension. A session id that is not a plain short name
/// is replaced by its hash.
pub(crate) fn stem(session: &str, server_key: &str) -> String {
    let plain = !session.is_empty()
        && session.len() <= MAX_SESSION_CHARS
        && session
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if plain {
        format!("{session}-{server_key}")
    } else {
        format!("{}-{server_key}", hash_prefix(session.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_key_ignores_credentials_query_and_the_default_port() {
        let plain = server_key("https://icm.example/mcp");
        assert_eq!(
            server_key("https://u:pw@icm.example:443/mcp?token=x"),
            plain
        );
        assert_ne!(server_key("https://icm.example:8443/mcp"), plain);
        assert_ne!(server_key("http://icm.example/mcp"), plain);
        assert_ne!(server_key("https://icm.example/other"), plain);
    }

    #[test]
    fn a_session_id_that_is_not_a_plain_name_is_hashed() {
        assert_eq!(stem("fd6a-1_b", "k"), "fd6a-1_b-k");
        for bad in ["", "../x", "a/b", &"a".repeat(65)] {
            let name = stem(bad, "k");
            assert!(name.ends_with("-k") && !name.contains(['/', '.']), "{name}");
        }
    }
}
