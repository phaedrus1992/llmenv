//! `llmenv consolidate --dry-run`: run the real consolidation prompt and backend on fixed
//! summaries, so an eval can measure them (#4306).
//!
//! The run builds no ICM client. It recalls nothing and stores nothing.

use std::io::Write;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::bullets::parse_bullets;
use super::claude_cli::CliOutput;
use super::{
    ANTHROPIC_MESSAGES_URL, MIN_RECORDS, api_key_from_env, build_prompt, call_claude,
    model_value_from_env, post_messages_json, resolve_api_model, text_blocks,
};
use crate::config::{ConsolidationBackend, ConsolidationConfig};

#[cfg(test)]
mod tests;

/// One input line: a case id and the memory summaries that the prompt holds.
#[derive(Debug, Deserialize)]
struct Case {
    id: String,
    summaries: Vec<String>,
}

/// A case that cannot run. `id` is set when the line is valid JSON with an id.
#[derive(Debug)]
struct CaseError {
    id: Option<String>,
    message: String,
}

/// Read one input line. The shape comes from serde. The summary count is checked here, because
/// the count is a rule of the real flow (`MIN_RECORDS`).
fn parse_case(line: &str) -> Result<Case, CaseError> {
    let case: Case = serde_json::from_str(line).map_err(|e| CaseError {
        id: None,
        message: format!("not a case: {e}. Expected {{\"id\": \"...\", \"summaries\": [\"...\"]}}"),
    })?;
    if case.summaries.len() < MIN_RECORDS {
        return Err(CaseError {
            message: format!(
                "case \"{}\" has {} summaries, and consolidation needs at least {MIN_RECORDS}",
                case.id,
                case.summaries.len()
            ),
            id: Some(case.id),
        });
    }
    Ok(case)
}

/// The outcome of one case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Status {
    Ok,
    Truncated,
    Refused,
    Error,
}

/// Map a stop reason to a status. A backend that gives no stop reason, such as plain `claude -p`
/// text, counts as a normal end.
fn status_for(stop_reason: Option<&str>) -> Status {
    match stop_reason {
        None | Some("end_turn" | "stop_sequence") => Status::Ok,
        Some("max_tokens") => Status::Truncated,
        Some("refusal") => Status::Refused,
        Some(_) => Status::Error,
    }
}

/// Token counts, named as the Messages API names them. `claude -p` uses the same names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
}

/// The `usage` object of a backend reply. A count that the object omits is 0.
fn usage_from(value: &Value) -> Option<Usage> {
    value.as_object()?;
    let count = |key: &str| value[key].as_u64().unwrap_or(0);
    Some(Usage {
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
        cache_read_input_tokens: count("cache_read_input_tokens"),
        cache_creation_input_tokens: count("cache_creation_input_tokens"),
    })
}

/// What a backend returned for one prompt. A field is `None` where the backend gives no value.
#[derive(Debug)]
struct Reply {
    text: String,
    model: Option<String>,
    stop_reason: Option<String>,
    usage: Option<Usage>,
}

fn reply_from_api(json: &Value) -> anyhow::Result<Reply> {
    Ok(Reply {
        text: text_blocks(json)?,
        model: json["model"].as_str().map(str::to_string),
        stop_reason: json["stop_reason"].as_str().map(str::to_string),
        usage: usage_from(&json["usage"]),
    })
}

/// Read the JSON that `claude -p --output-format json` prints.
fn reply_from_cli(stdout: &str) -> anyhow::Result<Reply> {
    let json: Value = serde_json::from_str(stdout)
        .map_err(|e| anyhow::anyhow!("claude -p did not print JSON: {e}"))?;
    if json["is_error"].as_bool() == Some(true) {
        let message = json["result"].as_str().unwrap_or("(no message)");
        anyhow::bail!("claude -p reported an error: {message}");
    }
    let text = json["result"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("claude -p JSON has no \"result\" text"))?;
    Ok(Reply {
        text: text.to_string(),
        model: json["modelUsage"]
            .as_object()
            .and_then(|models| models.keys().next().cloned()),
        stop_reason: json["stop_reason"].as_str().map(str::to_string),
        usage: usage_from(&json["usage"]),
    })
}

/// The Messages API request of the `anthropic-api` backend.
struct ApiEndpoint {
    url: String,
    key: String,
    model: String,
}

impl ApiEndpoint {
    /// The same key and model rules as production.
    fn from_env() -> anyhow::Result<Self> {
        let key = api_key_from_env(std::env::var("ANTHROPIC_API_KEY"))?;
        let model_value = model_value_from_env(std::env::var("ANTHROPIC_MODEL"))?;
        Ok(Self {
            url: ANTHROPIC_MESSAGES_URL.to_string(),
            key,
            model: resolve_api_model(model_value.as_deref())?,
        })
    }
}

/// The configured backend. `Api` holds the setup error text when the key or the model is wrong,
/// so each case reports it.
enum Backend {
    Cli,
    Api(Result<ApiEndpoint, String>),
}

impl Backend {
    fn from_config(cc: &ConsolidationConfig) -> Self {
        match cc.backend {
            ConsolidationBackend::ClaudeCli => Self::Cli,
            ConsolidationBackend::AnthropicApi => {
                Self::Api(ApiEndpoint::from_env().map_err(|e| format!("{e:#}")))
            }
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Cli => "claude-cli",
            Self::Api(_) => "anthropic-api",
        }
    }

    async fn call(&self, prompt: &str) -> anyhow::Result<Reply> {
        match self {
            Self::Cli => reply_from_cli(&call_claude(prompt, CliOutput::Json).await?),
            Self::Api(Ok(api)) => {
                reply_from_api(&post_messages_json(&api.url, &api.key, &api.model, prompt).await?)
            }
            Self::Api(Err(message)) => anyhow::bail!("{message}"),
        }
    }
}

/// One output line.
#[derive(Debug, Serialize)]
struct CaseResult {
    id: Option<String>,
    /// The rules that production would store: empty unless `status` is `ok`.
    rules: Vec<String>,
    raw_reply: Option<String>,
    backend: &'static str,
    model: Option<String>,
    stop_reason: Option<String>,
    usage: Option<Usage>,
    latency_s: f64,
    status: Status,
    error: Option<String>,
}

impl CaseResult {
    /// A case that produced no reply.
    fn failed(id: Option<String>, backend: &'static str, latency_s: f64, error: String) -> Self {
        Self {
            id,
            rules: Vec::new(),
            raw_reply: None,
            backend,
            model: None,
            stop_reason: None,
            usage: None,
            latency_s,
            status: Status::Error,
            error: Some(error),
        }
    }

    fn from_reply(id: String, backend: &'static str, max_rules: usize, reply: Reply) -> Self {
        let status = status_for(reply.stop_reason.as_deref());
        let rules = if status == Status::Ok {
            parse_bullets(&reply.text)
                .into_iter()
                .take(max_rules)
                .collect()
        } else {
            Vec::new()
        };
        let error = (status == Status::Error).then(|| {
            format!(
                "the backend stopped with {:?}, not a normal end",
                reply.stop_reason.as_deref().unwrap_or_default()
            )
        });
        Self {
            id: Some(id),
            rules,
            raw_reply: Some(reply.text),
            backend,
            model: reply.model,
            stop_reason: reply.stop_reason,
            usage: reply.usage,
            latency_s: 0.0,
            status,
            error,
        }
    }
}

/// Run one case through the backend.
async fn run_case(cc: &ConsolidationConfig, backend: &Backend, case: Case) -> CaseResult {
    let prompt = build_prompt(cc.max_rules_per_session, &case.summaries);
    let started = Instant::now();
    let outcome = backend.call(&prompt).await;
    let latency_s = started.elapsed().as_secs_f64();
    let mut result = match outcome {
        Ok(reply) => CaseResult::from_reply(
            case.id,
            backend.name(),
            cc.max_rules_per_session as usize,
            reply,
        ),
        Err(e) => CaseResult::failed(Some(case.id), backend.name(), latency_s, format!("{e:#}")),
    };
    result.latency_s = latency_s;
    result
}

/// What a run did. `errors` holds one diagnostic line for each case with status `error`.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub(crate) total: usize,
    pub(crate) ran: usize,
    pub(crate) errors: Vec<String>,
}

/// Run the cases in `input` (JSON lines) with the configured backend. One JSON line goes to
/// `out` for each case.
///
/// # Errors
/// Fails when the input holds no case, when no case ran, or when `out` cannot be written.
/// A case that fails does not stop the run. It gets a row with status `error`.
pub(crate) async fn run<W: Write>(
    cc: &ConsolidationConfig,
    input: &str,
    out: &mut W,
) -> anyhow::Result<Tally> {
    run_with(cc, input, Backend::from_config(cc), out).await
}

async fn run_with<W: Write>(
    cc: &ConsolidationConfig,
    input: &str,
    backend: Backend,
    out: &mut W,
) -> anyhow::Result<Tally> {
    let mut tally = Tally::default();
    let lines = input
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty());
    for (index, line) in lines {
        let result = match parse_case(line) {
            Ok(case) => run_case(cc, &backend, case).await,
            Err(e) => CaseResult::failed(
                e.id,
                backend.name(),
                0.0,
                format!("line {}: {}", index + 1, e.message),
            ),
        };
        tally.total += 1;
        if result.status == Status::Error {
            let id = result.id.as_deref().unwrap_or("(no id)");
            let error = result.error.as_deref().unwrap_or_default();
            tally.errors.push(format!("{id}: {error}"));
        } else {
            tally.ran += 1;
        }
        writeln!(out, "{}", serde_json::to_string(&result)?)?;
        out.flush()?;
    }
    if tally.total == 0 {
        anyhow::bail!("the input holds no cases. Put one JSON object on each line.");
    }
    if tally.ran == 0 {
        let shown: Vec<&str> = tally.errors.iter().take(3).map(String::as_str).collect();
        anyhow::bail!(
            "no case could run ({} failed). First errors: {}",
            tally.total,
            shown.join("; ")
        );
    }
    Ok(tally)
}
