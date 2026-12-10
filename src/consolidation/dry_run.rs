//! `llmenv consolidate --dry-run`: run the real consolidation prompt and backend on fixed
//! summaries, so an eval can measure them (#4306).
//!
//! The run builds no ICM client. It recalls nothing and stores nothing.

use std::collections::HashSet;
use std::io::Write;
use std::time::Instant;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::anthropic_api::{
    ANTHROPIC_MESSAGES_URL, api_key_from_env, model_value_from_env, post_messages_json,
    resolve_api_model, text_blocks,
};
use super::bullets::parse_bullets;
use super::claude_cli::CliOutput;
use super::{MIN_RECORDS, build_prompt, call_claude};
use crate::config::{ConsolidationBackend, ConsolidationConfig};

#[cfg(test)]
mod edge_tests;
#[cfg(test)]
mod proptests;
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

/// Read one input line. The shape comes from serde. The rest is checked here: a case needs an id,
/// and the real flow needs at least `MIN_RECORDS` summaries that hold text.
fn parse_case(line: &str) -> Result<Case, CaseError> {
    let case: Case = serde_json::from_str(line).map_err(|e| CaseError {
        id: None,
        message: format!("not a case: {e}. Expected {{\"id\": \"...\", \"summaries\": [\"...\"]}}"),
    })?;
    let problem = if case.id.trim().is_empty() {
        Some("the id is empty".to_string())
    } else if case.summaries.iter().any(|s| s.trim().is_empty()) {
        Some(format!("case \"{}\" has a blank summary", case.id))
    } else if case.summaries.len() < MIN_RECORDS {
        Some(format!(
            "case \"{}\" has {} summaries, and consolidation needs at least {MIN_RECORDS}",
            case.id,
            case.summaries.len()
        ))
    } else {
        None
    };
    match problem {
        Some(message) => Err(CaseError {
            id: Some(case.id),
            message,
        }),
        None => Ok(case),
    }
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

/// Map a stop reason to a status. A reply that carries no stop reason counts as a normal end.
/// Only `claude -p` can give such a reply, because the API reply is refused without one.
fn status_for(stop_reason: Option<&str>) -> Status {
    match stop_reason {
        None | Some("end_turn" | "stop_sequence") => Status::Ok,
        Some("max_tokens") => Status::Truncated,
        Some("refusal") => Status::Refused,
        Some(_) => Status::Error,
    }
}

/// Token counts, named as the Messages API names them. `claude -p` uses the same names.
/// A count that the backend omits is `None`, so it never reads as a real zero.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct Usage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

/// The `usage` object of a backend reply. A value that is not an object gives `None`.
fn usage_from(value: &Value) -> Option<Usage> {
    value.as_object()?;
    Some(Usage {
        input_tokens: value["input_tokens"].as_u64(),
        output_tokens: value["output_tokens"].as_u64(),
        cache_read_input_tokens: value["cache_read_input_tokens"].as_u64(),
        cache_creation_input_tokens: value["cache_creation_input_tokens"].as_u64(),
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

/// Read a Messages API response. Production refuses a response with no `stop_reason`, so the
/// dry run does too.
fn reply_from_api(json: &Value) -> anyhow::Result<Reply> {
    let stop_reason = json["stop_reason"]
        .as_str()
        .ok_or_else(|| anyhow::anyhow!("the Anthropic API response has no stop_reason"))?;
    Ok(Reply {
        text: text_blocks(json)?,
        model: json["model"].as_str().map(str::to_string),
        stop_reason: Some(stop_reason.to_string()),
        usage: usage_from(&json["usage"]),
    })
}

/// The model that wrote the most output. `claude -p` can also call a second model for a helper
/// task, and that model is not the one that answered.
fn main_model(model_usage: &Value) -> Option<String> {
    model_usage
        .as_object()?
        .iter()
        .max_by_key(|(_, usage)| usage["outputTokens"].as_u64().unwrap_or(0))
        .map(|(name, _)| name.clone())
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
        model: main_model(&json["modelUsage"]),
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

    fn from_reply(
        id: String,
        backend: &'static str,
        (max_rules, latency_s): (usize, f64),
        reply: Reply,
    ) -> Self {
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
            latency_s,
            status,
            error,
        }
    }

    /// The stderr line for a result that needs attention, or `None` for a clean result.
    fn issue(&self) -> Option<String> {
        let id = self.id.as_deref().unwrap_or("(no id)");
        let reason = match self.status {
            Status::Error => self.error.as_deref().unwrap_or_default().to_string(),
            Status::Truncated => "the reply was cut at max_tokens, so it has no rules".to_string(),
            Status::Refused => "the model refused, so the reply has no rules".to_string(),
            Status::Ok
                if self.rules.is_empty() && !self.raw_reply.as_deref()?.trim().is_empty() =>
            {
                "the reply has no '- ' rule bullets, so it has no rules".to_string()
            }
            Status::Ok => return None,
        };
        Some(format!("{id}: {reason}"))
    }
}

/// Run one case through the backend.
async fn run_case(cc: &ConsolidationConfig, backend: &Backend, case: Case) -> CaseResult {
    let prompt = build_prompt(cc.max_rules_per_session, &case.summaries);
    let started = Instant::now();
    let outcome = backend.call(&prompt).await;
    let latency_s = started.elapsed().as_secs_f64();
    match outcome {
        Ok(reply) => CaseResult::from_reply(
            case.id,
            backend.name(),
            (cc.max_rules_per_session as usize, latency_s),
            reply,
        ),
        Err(e) => CaseResult::failed(Some(case.id), backend.name(), latency_s, format!("{e:#}")),
    }
}

/// What a run did. `issues` holds one diagnostic line for each case that needs attention: an
/// error, a cut or refused reply, a reply with no bullets, or a repeated id.
#[derive(Debug, Default)]
pub(crate) struct Tally {
    pub(crate) total: usize,
    pub(crate) ran: usize,
    pub(crate) issues: Vec<String>,
}

impl Tally {
    /// Count one result. A case ran when the backend answered, even with a cut or refused reply.
    fn record(&mut self, result: &CaseResult) {
        self.total += 1;
        if result.status != Status::Error {
            self.ran += 1;
        }
        self.issues.extend(result.issue());
    }

    /// The exit decision: a run fails only when it holds no case, or no case could run.
    fn finish(self) -> anyhow::Result<Self> {
        if self.total == 0 {
            anyhow::bail!("the input holds no cases. Put one JSON object on each line.");
        }
        if self.ran == 0 {
            let shown: Vec<&str> = self.issues.iter().take(3).map(String::as_str).collect();
            anyhow::bail!(
                "no case could run ({} failed). First errors: {}",
                self.total,
                shown.join("; ")
            );
        }
        Ok(self)
    }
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
    // A byte order mark would make the first line fail as "not a case".
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut tally = Tally::default();
    let mut seen_ids = HashSet::new();
    let lines = input
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty());
    for (index, line) in lines {
        let number = index + 1;
        let result = match parse_case(line) {
            Ok(case) => {
                if !seen_ids.insert(case.id.clone()) {
                    tally
                        .issues
                        .push(format!("line {number}: the id \"{}\" repeats", case.id));
                }
                run_case(cc, &backend, case).await
            }
            Err(e) => CaseResult::failed(
                e.id,
                backend.name(),
                0.0,
                format!("line {number}: {}", e.message),
            ),
        };
        tally.record(&result);
        let id = result.id.as_deref().unwrap_or("(no id)");
        let row = serde_json::to_string(&result)?;
        writeln!(out, "{row}")
            .and_then(|()| out.flush())
            .with_context(|| format!("cannot write the result of case {id} to stdout"))?;
    }
    tally.finish()
}
