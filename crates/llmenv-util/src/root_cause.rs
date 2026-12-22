//! The text of the deepest error in a chain.

use std::error::Error;

/// The text of the error that started the chain of `err`. A crate such as walkdir 3 leaves the OS
/// error out of its own text and gives it only as the source.
#[must_use]
pub fn root_cause(err: &(dyn Error + 'static)) -> String {
    let mut cause = err;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Outer(std::io::Error);

    impl std::fmt::Display for Outer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("outer")
        }
    }

    impl Error for Outer {
        fn source(&self) -> Option<&(dyn Error + 'static)> {
            Some(&self.0)
        }
    }

    #[test]
    fn the_source_text_is_used_and_not_the_wrapper_text() {
        let denied = || std::io::Error::from_raw_os_error(13);
        assert_eq!(root_cause(&Outer(denied())), denied().to_string());
    }

    #[test]
    fn an_error_with_no_source_gives_its_own_text() {
        let err = std::io::Error::from_raw_os_error(13);
        assert_eq!(root_cause(&err), err.to_string());
    }
}
