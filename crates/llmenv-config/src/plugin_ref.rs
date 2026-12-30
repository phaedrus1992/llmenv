//! A `plugin-collection` entry, `<marketplace>:<plugin>[@<pin>]` (#4483).

mod error;
mod pin;

pub use error::PluginRefError;
pub use pin::Pin;
use pin::parse_pin;

/// A parsed `plugin-collection` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginRef<'a> {
    pub marketplace: &'a str,
    pub plugin: &'a str,
    pub pin: Option<Pin>,
}

/// Reads one `plugin-collection` entry.
///
/// # Errors
/// The text does not have the entry shape, or its pin has none of the three forms.
pub fn parse_plugin_ref(text: &str) -> Result<PluginRef<'_>, PluginRefError> {
    let (marketplace, rest) = text.split_once(':').ok_or(PluginRefError::Shape)?;
    let (plugin, pin) = match rest.split_once('@') {
        Some((plugin, pin)) => (plugin, Some(parse_pin(pin)?)),
        None => (rest, None),
    };
    if marketplace.is_empty() || plugin.is_empty() || plugin.contains(':') {
        return Err(PluginRefError::Shape);
    }
    Ok(PluginRef {
        marketplace,
        plugin,
        pin,
    })
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests {
    use proptest::prelude::*;

    use semver::Version;

    use super::*;

    #[test]
    fn each_pin_form_is_read() {
        let pin = |text| parse_plugin_ref(text).unwrap().pin;
        assert_eq!(pin("m:p"), None);
        assert_eq!(pin("m:p@5"), Some(Pin::Major(5)));
        assert_eq!(pin("m:p@1.4.0"), Some(Pin::Exact(Version::new(1, 4, 0))));
        let sha = "0123456789abcdef0123456789abcdef01234567";
        assert_eq!(
            pin(&format!("m:p@{sha}")),
            Some(Pin::Commit(sha.to_owned()))
        );
    }

    #[test]
    fn other_pin_text_is_an_error_that_names_the_forms() {
        let upper = "0123456789ABCDEF0123456789ABCDEF01234567";
        for pin in ["6.1", "", "v5", "5@6", "100000", upper] {
            let err = parse_plugin_ref(&format!("m:p@{pin}")).unwrap_err();
            assert_eq!(err, PluginRefError::Pin(pin.to_owned()), "{pin}");
            assert!(err.to_string().contains("40 or 64"), "{err}");
        }
    }

    #[test]
    fn a_text_without_both_names_is_a_shape_error() {
        for text in ["nocolon", ":p", "m:", "a:b:c", "m:@5"] {
            assert_eq!(parse_plugin_ref(text), Err(PluginRefError::Shape), "{text}");
        }
    }

    proptest! {
        #[test]
        fn a_printed_pin_parses_back(major in 0u64..100_000, minor in 0u64..50, patch in 0u64..50) {
            for pin in [Pin::Major(major), Pin::Exact(Version::new(major, minor, patch))] {
                let text = format!("m:p@{pin}");
                prop_assert_eq!(parse_plugin_ref(&text).unwrap().pin, Some(pin));
            }
        }

        #[test]
        fn the_names_and_the_pin_text_come_back_as_written(
            marketplace in "[a-z0-9_-]{1,15}",
            plugin in "[a-z0-9_-]{1,15}",
            pin in "(0|[1-9][0-9]{0,4})|[1-9][0-9]?\\.[0-9]\\.[0-9](-rc\\.[1-9])?|[a-f0-9]{40}",
        ) {
            let text = format!("{marketplace}:{plugin}@{pin}");
            let parsed = parse_plugin_ref(&text).unwrap();
            prop_assert_eq!(parsed.marketplace, marketplace.as_str());
            prop_assert_eq!(parsed.plugin, plugin.as_str());
            prop_assert_eq!(parsed.pin.map(|p| p.to_string()), Some(pin.clone()));
        }

        #[test]
        fn any_text_is_read_or_refused(text in ".{0,80}") {
            let _ = parse_plugin_ref(&text);
        }
    }
}
