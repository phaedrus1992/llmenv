//! Checks of the model settings: `default_models` and `native` `modelSettings`.

use std::collections::BTreeMap;

use serde_yaml::Value;

use super::ValidateError;
use crate::Config;

/// `native.claude_code.modelSettings` must be a map of maps. llmenv records each field that it
/// writes, so it cannot remove a value of another shape later (#4787). A null deletes the key.
///
/// # Errors
/// `modelSettings` or one of its entries is not a map.
pub fn validate_native_model_settings(
    context: &str,
    native: &BTreeMap<String, Value>,
) -> Result<(), ValidateError> {
    let wrong = |key: String| {
        Err(ValidateError::ModelSettingsShape(format!(
            "{context}: native.claude_code.{key}"
        )))
    };
    let Some(settings) = native
        .get("claude_code")
        .and_then(|block| block.get("modelSettings"))
    else {
        return Ok(());
    };
    match settings {
        Value::Null => Ok(()),
        Value::Mapping(entries) => {
            for (model, entry) in entries {
                if !matches!(entry, Value::Mapping(_) | Value::Null) {
                    let model = model.as_str().unwrap_or("?");
                    return wrong(format!("modelSettings.{model}"));
                }
            }
            Ok(())
        }
        _ => wrong("modelSettings".to_string()),
    }
}

impl Config {
    pub(super) fn validate_default_models(&self) -> Result<(), ValidateError> {
        for (role, r#ref) in &self.capabilities.default_models {
            if role.is_empty() {
                return Err(ValidateError::DefaultModelEmptyRole);
            }
            if r#ref.provider.is_empty() || r#ref.model.is_empty() {
                return Err(ValidateError::DefaultModelEmptyRef(role.clone()));
            }
        }
        validate_native_model_settings("config.yaml", &self.native)?;
        validate_native_model_settings("config.yaml: capabilities", &self.capabilities.native)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(yaml: &str) -> Result<(), ValidateError> {
        let native: BTreeMap<String, Value> =
            serde_yaml::from_str(yaml).unwrap_or_else(|_| BTreeMap::new());
        validate_native_model_settings("config.yaml", &native)
    }

    #[test]
    fn the_capabilities_table_is_checked_too() {
        let yaml = "capabilities: {native: {claude_code: {modelSettings: {m: high}}}}";
        let config: Config = serde_yaml::from_str(yaml).unwrap_or_default();
        let err = config.validate_default_models().err();
        assert!(err.is_some_and(|e| e.to_string().contains("capabilities: native")));
    }

    #[test]
    fn a_map_of_maps_or_a_null_is_accepted() {
        assert!(check("claude_code: {modelSettings: {m: {effortLevel: low}, n: null}}").is_ok());
        assert!(check("claude_code: {modelSettings: null}").is_ok());
        assert!(check("claude_code: {other: 1}").is_ok());
    }

    #[test]
    fn another_shape_is_refused_and_the_error_names_the_key() {
        let err = check("claude_code: {modelSettings: {m: high}}").err();
        assert!(
            err.is_some_and(|e| e.to_string().contains("modelSettings.m")),
            "a string entry must be refused"
        );
        assert!(check("claude_code: {modelSettings: [a]}").is_err());
    }
}
