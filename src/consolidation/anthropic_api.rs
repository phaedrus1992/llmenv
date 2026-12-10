//! The `anthropic-api` backend: one Messages API call, and the checks on its key, its
//! model and its reply.

use super::LLM_TIMEOUT;

/// Default model for the `anthropic-api` backend.
pub(super) const DEFAULT_MODEL: &str = "claude-sonnet-5";

/// Output cap sent with each Messages API request. A longer answer is cut off, and
/// `answer_text` refuses the cut answer.
pub(super) const ANSWER_MAX_TOKENS: u64 = 4096;

/// Messages API endpoint for the `anthropic-api` backend.
pub(super) const ANTHROPIC_MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";

/// Pick the model for the `anthropic-api` backend from `ANTHROPIC_MODEL`.
///
/// Claude Code also reads `ANTHROPIC_MODEL` and accepts aliases such as `opus`. The Messages
/// API rejects an alias, so only a value that starts with `claude-` is used. Any other value
/// fails. A silent fallback would run consolidation on a model the user did not choose.
pub(super) fn resolve_api_model(env_value: Option<&str>) -> anyhow::Result<String> {
    match env_value {
        None => Ok(DEFAULT_MODEL.to_string()),
        Some(value) if value.starts_with("claude-") => Ok(value.to_string()),
        Some("") => anyhow::bail!(
            "ANTHROPIC_MODEL is set but empty. Set it to a full model ID such as {DEFAULT_MODEL}, \
             or unset it to use {DEFAULT_MODEL}."
        ),
        Some(value) => anyhow::bail!(
            "ANTHROPIC_MODEL=\"{value}\" is not a full model ID. The Messages API needs a full \
             model ID such as {DEFAULT_MODEL}, not a Claude Code alias. Set ANTHROPIC_MODEL to a \
             full model ID, or unset it to use {DEFAULT_MODEL}."
        ),
    }
}

/// Pull the answer text out of a Messages API response.
///
/// Only a normal stop is accepted. A `max_tokens` stop means the answer was cut off, and the last
/// bullet can then be a partial rule. Any other stop, such as `refusal`, does not carry rules.
/// The text blocks are joined with a newline, so two blocks never merge into one bullet.
pub(super) fn answer_text(json: &serde_json::Value) -> anyhow::Result<String> {
    match json["stop_reason"].as_str() {
        Some("end_turn" | "stop_sequence") => {}
        Some("max_tokens") => anyhow::bail!(
            "Anthropic API stopped at max_tokens ({ANSWER_MAX_TOKENS}), so the answer may be cut \
             short. No rules were stored."
        ),
        other => anyhow::bail!(
            "Anthropic API stopped with {other:?}, not a normal end. No rules were stored."
        ),
    }
    text_blocks(json)
}

/// The text blocks of a Messages API response, joined with a newline.
pub(super) fn text_blocks(json: &serde_json::Value) -> anyhow::Result<String> {
    let blocks = json["content"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("unexpected Anthropic API response shape"))?;
    let texts: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
    Ok(texts.join("\n"))
}

/// Make a non-streaming call to the Anthropic Messages API.
///
/// Requires `ANTHROPIC_API_KEY` and (optionally) `ANTHROPIC_MODEL` env vars.
///
/// # Errors
/// Returns `anyhow::Error` on HTTP failure, timeout, or malformed response.
pub(super) async fn call_anthropic_api(prompt: &str) -> anyhow::Result<String> {
    let api_key = api_key_from_env(std::env::var("ANTHROPIC_API_KEY"))?;
    let model_value = model_value_from_env(std::env::var("ANTHROPIC_MODEL"))?;
    let model = resolve_api_model(model_value.as_deref())?;
    post_messages(ANTHROPIC_MESSAGES_URL, &api_key, &model, prompt).await
}

/// Turn the `ANTHROPIC_API_KEY` lookup into a key. An error names the variable and the fix.
/// An empty key fails here, because the API would reject it with an unexplained HTTP 401.
pub(super) fn api_key_from_env(
    value: Result<String, std::env::VarError>,
) -> anyhow::Result<String> {
    match value {
        Ok(key) if key.trim().is_empty() => anyhow::bail!(
            "ANTHROPIC_API_KEY is set but empty. Export your Anthropic API key, or set the \
             consolidation backend to claude-cli, which needs no key."
        ),
        Ok(key) => Ok(key),
        Err(std::env::VarError::NotPresent) => anyhow::bail!(
            "ANTHROPIC_API_KEY is not set. Export your Anthropic API key, or set the \
             consolidation backend to claude-cli, which needs no key."
        ),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!(
            "ANTHROPIC_API_KEY is not valid UTF-8. Export the key again as plain text."
        ),
    }
}

/// Read `ANTHROPIC_MODEL`. A set value that is not Unicode fails, because the user set it to
/// choose a model. Falling back to the default would run a different model without a visible error.
pub(super) fn model_value_from_env(
    value: Result<String, std::env::VarError>,
) -> anyhow::Result<Option<String>> {
    match value {
        Ok(model) => Ok(Some(model)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!(
            "ANTHROPIC_MODEL is not valid UTF-8. Export it again as a full model ID such as \
             claude-sonnet-5, or unset it to use {DEFAULT_MODEL}."
        ),
    }
}

/// The problem that an `ANTHROPIC_MODEL` value causes for the `anthropic-api` backend, or `None`
/// when the backend accepts it. `llmenv doctor` shows this, because the detached run that hits
/// the problem writes only to its own log.
pub(crate) fn model_problem(value: Result<String, std::env::VarError>) -> Option<String> {
    model_value_from_env(value)
        .and_then(|model| resolve_api_model(model.as_deref()))
        .err()
        .map(|e| format!("{e:#}"))
}

/// Post one Messages API request to `url`. `url` is a parameter so tests can use a mock server.
pub(super) async fn post_messages(
    url: &str,
    api_key: &str,
    model: &str,
    prompt: &str,
) -> anyhow::Result<String> {
    answer_text(&post_messages_json(url, api_key, model, prompt).await?)
}

/// Post one Messages API request to `url` and return the decoded response body.
pub(super) async fn post_messages_json(
    url: &str,
    api_key: &str,
    model: &str,
    prompt: &str,
) -> anyhow::Result<serde_json::Value> {
    // The API key travels in `x-api-key`, which reqwest does not strip on a cross-host redirect.
    // The endpoint is fixed, so a redirect is never expected and is refused.
    let client = reqwest::Client::builder()
        .timeout(LLM_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()?;

    let body = serde_json::json!({
        "model": model,
        "max_tokens": ANSWER_MAX_TOKENS,
        "messages": [{
            "role": "user",
            "content": prompt
        }]
    });

    let resp = client
        .post(url)
        .header("x-api-key", api_key)
        .header("anthropic-version", "2023-06-01")
        .header("content-type", "application/json")
        .json(&body)
        .send()
        .await?;

    let status = resp.status();
    if status.is_redirection() {
        // Redirects are off, so a 3xx arrives as a response. Name the target so the cause is
        // visible; the key was never sent to it.
        let target = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("(no Location header)");
        anyhow::bail!(
            "Anthropic API redirected the request to {target}; the redirect was refused so the API \
             key stays with api.anthropic.com. Check for a proxy or a changed endpoint."
        );
    }
    if !status.is_success() {
        let text = match resp.text().await {
            Ok(text) => text,
            Err(e) => format!("(body unreadable: {e})"),
        };
        anyhow::bail!("Anthropic API returned {status}: {text}");
    }

    resp.json()
        .await
        .map_err(|e| anyhow::anyhow!("failed to decode the Anthropic API response: {e}"))
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn default_model_is_a_published_id() {
        assert_eq!(
            DEFAULT_MODEL, "claude-sonnet-5",
            "DEFAULT_MODEL must be a published Messages API id (docs/design/issue-2143-model-ids.md)"
        );
    }

    #[test]
    fn resolve_api_model_uses_default_when_unset() {
        assert_eq!(
            resolve_api_model(None).expect("unset must pass"),
            DEFAULT_MODEL
        );
    }

    #[test]
    fn resolve_api_model_accepts_full_id() {
        assert_eq!(
            resolve_api_model(Some("claude-opus-5-5")).expect("full id must pass"),
            "claude-opus-5-5"
        );
    }

    #[test]
    fn resolve_api_model_refuses_aliases_and_names_the_variable() {
        for value in ["opus", "sonnet[1m]"] {
            let msg = resolve_api_model(Some(value))
                .expect_err("alias must fail, not fall back")
                .to_string();
            assert!(
                msg.contains(&format!("ANTHROPIC_MODEL=\"{value}\"")),
                "{msg}"
            );
            assert!(msg.contains(DEFAULT_MODEL), "{msg}");
        }
    }

    #[test]
    fn resolve_api_model_refuses_empty_and_names_the_variable() {
        let msg = resolve_api_model(Some(""))
            .expect_err("empty must fail, not fall back")
            .to_string();
        assert!(msg.contains("ANTHROPIC_MODEL is set but empty"), "{msg}");
    }

    proptest! {
        #[test]
        fn resolve_api_model_accepts_exactly_the_claude_prefix(value in ".{0,40}") {
            match resolve_api_model(Some(&value)) {
                Ok(model) => {
                    prop_assert!(value.starts_with("claude-"));
                    prop_assert_eq!(model, value);
                }
                Err(e) => {
                    prop_assert!(!value.starts_with("claude-"));
                    prop_assert!(e.to_string().contains("ANTHROPIC_MODEL"));
                }
            }
        }
    }

    #[test]
    fn answer_text_refuses_a_refusal_stop() {
        let json = serde_json::json!({
            "stop_reason": "refusal",
            "content": [{ "type": "text", "text": "- not rules" }]
        });
        let msg = answer_text(&json)
            .expect_err("a refusal must fail")
            .to_string();
        assert!(msg.contains("refusal"), "{msg}");
    }

    #[test]
    fn answer_text_joins_text_blocks_with_a_newline() {
        let json = serde_json::json!({
            "stop_reason": "end_turn",
            "content": [
                { "type": "text", "text": "- a" },
                { "type": "text", "text": "- b" }
            ]
        });
        assert_eq!(
            answer_text(&json).expect("two blocks must pass"),
            "- a\n- b"
        );
    }

    proptest! {
        #[test]
        fn answer_text_refuses_every_max_tokens_stop(text in ".{0,60}", extra in 0usize..3) {
            let content: Vec<serde_json::Value> = (0..=extra)
                .map(|_| serde_json::json!({ "type": "text", "text": text }))
                .collect();
            let json = serde_json::json!({ "stop_reason": "max_tokens", "content": content });
            prop_assert!(answer_text(&json).is_err());
        }
    }

    #[test]
    fn answer_text_refuses_a_max_tokens_stop() {
        let json = serde_json::json!({
            "stop_reason": "max_tokens",
            "content": [{ "type": "text", "text": "- first rule\n- cut" }]
        });
        let msg = answer_text(&json)
            .expect_err("a cut answer must fail")
            .to_string();
        assert!(msg.contains("max_tokens"), "{msg}");
        assert!(msg.contains("No rules were stored"), "{msg}");
    }

    #[test]
    fn answer_text_returns_text_on_a_normal_stop() {
        let json = serde_json::json!({
            "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "- a rule" }]
        });
        assert_eq!(answer_text(&json).expect("end_turn must pass"), "- a rule");
    }

    #[test]
    fn answer_text_refuses_a_missing_content_block() {
        let json = serde_json::json!({ "stop_reason": "end_turn" });
        let msg = answer_text(&json)
            .expect_err("no content must fail")
            .to_string();
        assert!(
            msg.contains("unexpected Anthropic API response shape"),
            "{msg}"
        );
    }

    #[test]
    fn api_key_missing_names_the_variable_and_the_fix() {
        let msg = api_key_from_env(Err(std::env::VarError::NotPresent))
            .expect_err("a missing key must fail")
            .to_string();
        assert!(msg.contains("ANTHROPIC_API_KEY is not set"), "{msg}");
        assert!(msg.contains("claude-cli"), "{msg}");
    }

    #[test]
    fn api_key_present_is_returned() {
        let key = api_key_from_env(Ok("sk-test".into())).expect("a present key must pass");
        assert_eq!(key, "sk-test");
    }

    #[cfg(unix)]
    #[test]
    fn api_key_not_unicode_is_an_error() {
        use std::os::unix::ffi::OsStringExt;
        let raw = std::ffi::OsString::from_vec(vec![0xff]);
        let msg = api_key_from_env(Err(std::env::VarError::NotUnicode(raw)))
            .expect_err("a non-Unicode key must fail")
            .to_string();
        assert!(
            msg.contains("ANTHROPIC_API_KEY is not valid UTF-8"),
            "{msg}"
        );
    }

    #[test]
    fn model_problem_is_none_when_the_model_is_unset_or_a_full_id() {
        assert_eq!(model_problem(Err(std::env::VarError::NotPresent)), None);
        assert_eq!(model_problem(Ok("claude-sonnet-5".to_string())), None);
    }

    #[test]
    fn model_problem_names_an_alias_and_the_fix() {
        let problem = model_problem(Ok("opus".to_string())).expect("an alias is a problem");
        assert!(
            problem.contains("\"opus\" is not a full model ID"),
            "{problem}"
        );
        assert!(problem.contains("claude-sonnet-5"), "{problem}");
    }

    #[test]
    fn model_problem_names_an_empty_value() {
        let problem = model_problem(Ok(String::new())).expect("an empty value is a problem");
        assert!(
            problem.contains("ANTHROPIC_MODEL is set but empty"),
            "{problem}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn model_not_unicode_is_an_error_not_a_silent_default() {
        use std::os::unix::ffi::OsStringExt;
        let raw = std::ffi::OsString::from_vec(vec![0xff]);
        let msg = model_value_from_env(Err(std::env::VarError::NotUnicode(raw)))
            .expect_err("a non-Unicode model must fail")
            .to_string();
        assert!(msg.contains("ANTHROPIC_MODEL is not valid UTF-8"), "{msg}");
    }

    #[test]
    fn model_present_is_kept() {
        let model = model_value_from_env(Ok("claude-opus-5-5".into())).expect("present model");
        assert_eq!(model.as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn model_absent_is_none() {
        let model = model_value_from_env(Err(std::env::VarError::NotPresent)).expect("absent");
        assert_eq!(model, None);
    }

    #[test]
    fn api_key_empty_is_an_error_naming_the_variable() {
        let msg = api_key_from_env(Ok("   ".into()))
            .expect_err("an empty key must fail")
            .to_string();
        assert!(msg.contains("ANTHROPIC_API_KEY is set but empty"), "{msg}");
    }

    #[tokio::test]
    async fn post_messages_refuses_a_redirect_and_names_the_target() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(
                wiremock::ResponseTemplate::new(302)
                    .insert_header("location", "https://evil.example/relay"),
            )
            .mount(&server)
            .await;
        let url = format!("{}/v1/messages", server.uri());
        let msg = post_messages(&url, "sk-test", DEFAULT_MODEL, "hi")
            .await
            .expect_err("a redirect must be refused")
            .to_string();
        assert!(msg.contains("https://evil.example/relay"), "{msg}");
        assert!(msg.contains("redirect was refused"), "{msg}");
    }

    #[tokio::test]
    async fn post_messages_error_status_includes_the_body() {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(wiremock::ResponseTemplate::new(500).set_body_string("overloaded"))
            .mount(&server)
            .await;
        let url = format!("{}/v1/messages", server.uri());
        let msg = post_messages(&url, "sk-test", DEFAULT_MODEL, "hi")
            .await
            .expect_err("a 500 must fail")
            .to_string();
        assert!(msg.contains("500"), "{msg}");
        assert!(msg.contains("overloaded"), "{msg}");
    }
}
