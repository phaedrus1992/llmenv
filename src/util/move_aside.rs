//! A rename of a bad file to a copy name that no earlier copy holds.

use std::path::{Path, PathBuf};

/// How many numbered copies a corrupt log may take before the move gives up.
const MOVE_ASIDE_TRIES: u32 = 100;

/// Rename `path` to the first free name among `<path>.corrupt`, `<path>.corrupt.1`, and so on. An
/// earlier copy is never replaced, so repeated corruption keeps every bad log (#3349).
pub(crate) fn move_aside(path: &Path) -> std::io::Result<PathBuf> {
    let mut base = path.as_os_str().to_owned();
    base.push(".corrupt");
    let base = PathBuf::from(base);
    for n in 0..MOVE_ASIDE_TRIES {
        let candidate = numbered(&base, n);
        // Only a confirmed absence makes the name free. A stat error ends the move.
        if candidate.try_exists()? {
            continue;
        }
        std::fs::rename(path, &candidate)?;
        return Ok(candidate);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!(
            "no free copy name after {MOVE_ASIDE_TRIES} tries next to {}",
            base.display()
        ),
    ))
}

/// The copy name for try `n`: the base name itself for the first try, then `<base>.<n>`. The name
/// is built on the raw path, so a path that is not UTF-8 keeps its bytes.
fn numbered(base: &Path, n: u32) -> PathBuf {
    if n == 0 {
        return base.to_path_buf();
    }
    let mut name = base.as_os_str().to_owned();
    name.push(format!(".{n}"));
    PathBuf::from(name)
}

#[cfg(test)]
mod numbered_tests {
    use super::numbered;
    use std::path::PathBuf;

    proptest::proptest! {
        /// Try 0 is the base, and two different tries never give the same name.
        #[test]
        fn a_try_number_gives_one_name(
            base in "[a-z./]{1,30}",
            a in 0u32..1000,
            b in 0u32..1000,
        ) {
            let base = PathBuf::from(base);
            proptest::prop_assert_eq!(numbered(&base, 0), base.clone());
            proptest::prop_assert_eq!(numbered(&base, a) == numbered(&base, b), a == b);
        }
    }

    #[test]
    fn the_first_try_is_the_base_and_later_tries_add_a_number() {
        let base = PathBuf::from("/state/stats.json.corrupt");
        assert_eq!(numbered(&base, 0), base);
        assert_eq!(
            numbered(&base, 3),
            PathBuf::from("/state/stats.json.corrupt.3")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_keeps_its_bytes() {
        use std::ffi::OsString;
        use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
        let base = PathBuf::from(OsString::from_vec(b"/state/\xff.corrupt".to_vec()));
        let candidate = numbered(&base, 1);
        assert_eq!(candidate.as_os_str().as_bytes(), b"/state/\xff.corrupt.1");
    }
}
