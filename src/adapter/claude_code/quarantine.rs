//! A `settings.json` that cannot be read is kept as a copy.

use std::path::Path;

/// Move a `settings.json` that is not valid JSON aside, so the render that replaces it does not
/// destroy the keys that Claude Code or a plugin wrote there. The file is renamed to
/// `settings.json.corrupt`, or to a numbered name when a copy exists. A rename that fails stops
/// the render rather than overwrite the file.
pub(super) fn quarantine_unparseable_settings(
    path: &Path,
    parse_error: &serde_json::Error,
) -> anyhow::Result<()> {
    // #2883: move the link target aside, not the link, so a dotfiles-managed link stays.
    let path = crate::paths::resolve_user_link(path)?;
    let path = path.as_path();
    let backup = crate::util::move_aside::move_aside(path).map_err(|e| {
        anyhow::anyhow!(
            "{} is not valid JSON ({parse_error}) and cannot be moved aside: {e}. Fix or remove \
             the file.",
            path.display()
        )
    })?;
    eprintln!(
        "warning: {} is not valid JSON ({parse_error}). It was moved to {} and replaced.",
        path.display(),
        backup.display()
    );
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use super::*;

    /// #4643: a second bad file does not replace the copy of the first.
    #[test]
    fn a_second_corrupt_file_keeps_the_first_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        let parse_error = serde_json::from_str::<serde_json::Value>("{").unwrap_err();
        for bad in ["first {", "second {"] {
            std::fs::write(&path, bad).unwrap();
            quarantine_unparseable_settings(&path, &parse_error).unwrap();
        }

        let read = |name: &str| std::fs::read_to_string(tmp.path().join(name)).unwrap();
        assert_eq!(read("settings.json.corrupt"), "first {");
        assert_eq!(read("settings.json.corrupt.1"), "second {");
    }
}
