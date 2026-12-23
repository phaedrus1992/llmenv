//! Post-session reflective memory consolidation (R5).
//!
//! ## LLM backends
//!
//! Two backends configured via `consolidation.backend`:
//!
//! - **`claude-cli`** (default) — calls `claude -p` as a subprocess. Works with
//!   a Claude subscription; no `ANTHROPIC_API_KEY` needed.
//! - **`anthropic-api`** — calls the Anthropic Messages API directly via HTTP.
//!   Requires `ANTHROPIC_API_KEY`. `ANTHROPIC_MODEL` is optional and must be a
//!   full model id; the default is `claude-sonnet-5`.
//!
//! ICM's `icm_memory_consolidate` MCP tool exists but requires both `topic`
//! and `summary` parameters and simply merges a topic's memories into one
//! record — it does **not** perform LLM summarization, so we handle that here.
//!
//! The pipeline:
//! 1. Recall recent memories of the current project from ICM (no type filter).
//! 2. Precondition: ≥3 records, otherwise skip with a diagnostic.
//! 3. Build ExpeL-inspired prompt from memory summaries.
//! 4. Call the configured LLM backend (120s timeout).
//! 5. Parse bullet-point rules from the response.
//! 6. Store each rule as `type: semantic`, `importance: high`, in the project's
//!    rule topic, unless a matching rule is already stored there (#2387).
//!
//! All failures are fail-soft: an agent notice, then `Ok(summary)`. The
//! detached child's log filter is ERROR-only by default, so a `warn!` here
//! would leave no trace (#2355).

use std::time::Duration;

use crate::hook_run::checkpoint;
use crate::hook_run::idempotency;
use crate::hook_run::mcp_client::McpHttpClient;

mod bullets;
mod phase;
mod recent;
mod store_new;
use phase::{
    LLM_NOTICE, RECALL_NOTICE, RECALL_REPLY_NOTICE, note_phase, notice, notice_with_fix,
    record_fixed_with_cause, saved_summary, settle,
};
mod dedup;
use store_new::store_new_rules;

/// Hard timeout for the LLM backend call.
const LLM_TIMEOUT: Duration = Duration::from_secs(120);
/// Minimum episodic records needed to trigger consolidation.
const MIN_RECORDS: usize = 3;
/// ExpeL-inspired consolidation prompt (spec R5).
///
/// `{max_rules}` is substituted with `max_rules_per_session`.
/// `{summaries}` is substituted with the memory content.
const CONSOLIDATION_PROMPT: &str = "\
You are analyzing a collection of session memories from a software \
development tool.

Review the following session observations and extract 0-{max_rules} standing \
development rules or patterns that an LLM agent should follow in future \
sessions.

Focus on:
- Recurring patterns about how the project works
- Configuration or tool decisions that should persist
- Project conventions and preferences
- Gotchas and pitfalls to avoid
- Important decisions made during the session

Output each rule as a single bullet point starting with \"- \". Be specific \
and actionable.
Output nothing if no new rules emerge.

Session observations:
{summaries}";

/// Build the prompt body for the Anthropic API call.
fn build_prompt(max_rules: u32, summaries: &[String]) -> String {
    let summaries_text = summaries.join("\n---\n");
    CONSOLIDATION_PROMPT
        .replace("{max_rules}", &max_rules.to_string())
        .replace("{summaries}", &summaries_text)
}

/// Call `claude -p` as a subprocess, piping the prompt to stdin.
///
/// This works with a Claude subscription (no `ANTHROPIC_API_KEY` needed).
///
/// # Errors
/// Returns `anyhow::Error` if the process fails to start, times out, or exits
/// with a non-zero status.
async fn call_claude(prompt: &str, output: CliOutput) -> anyhow::Result<String> {
    let started = std::time::Instant::now();
    let waited = run_claude(prompt, output).await;
    crate::trace::emit_spawn_trace(
        "consolidation:claude",
        started.elapsed(),
        match &waited {
            Ok(output) => output.status.code().map_or(
                crate::trace::SpawnExit::Signal,
                crate::trace::SpawnExit::Code,
            ),
            Err(e) if e.downcast_ref::<WaitTimedOut>().is_some() => {
                crate::trace::SpawnExit::Timeout
            }
            Err(_) => crate::trace::SpawnExit::Error,
        },
    );
    let output = waited?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        // With `--output-format json` the error result is on stdout, and stderr can be empty.
        let detail = if stderr.trim().is_empty() {
            String::from_utf8_lossy(&output.stdout)
        } else {
            stderr
        };
        anyhow::bail!("claude -p exited with {}: {detail}", output.status);
    }

    let stdout = String::from_utf8(output.stdout)
        .map_err(|e| anyhow::anyhow!("claude -p printed output that is not valid UTF-8: {e}"))?;
    Ok(stdout.trim().to_string())
}

/// Start `claude -p`, send it `prompt`, and wait for its output.
async fn run_claude(prompt: &str, output: CliOutput) -> anyhow::Result<std::process::Output> {
    let program = crate::path_lookup::resolve_program("claude")?;
    let mut child = spawn_with_kill_on_drop(claude_command(&program, output))?;

    // Write prompt to stdin and close it
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin
            .write_all(prompt.as_bytes())
            .await
            .map_err(|e| anyhow::anyhow!("cannot send the prompt to claude -p: {e}"))?;
        // Drop stdin so the process can read EOF
        drop(stdin);
    }

    wait_with_timeout_or_kill_group(child, LLM_TIMEOUT).await
}

/// Env var set on the `claude -p` child. `hook-run` exits at once when it
/// sees it, so the child can never start consolidation again (#2355).
pub(crate) const CHILD_GUARD_ENV: &str = "LLMENV_CONSOLIDATION_CHILD";

mod anthropic_api;
mod child_process;
mod claude_cli;
pub(crate) mod dry_run;
use anthropic_api::call_anthropic_api;
pub(crate) use anthropic_api::model_problem;
use child_process::{WaitTimedOut, spawn_with_kill_on_drop, wait_with_timeout_or_kill_group};
use claude_cli::{CliOutput, claude_command};

/// The consolidation settings of the active memory entry: the one entry in `memory` (top-level
/// plus bundle-contributed) whose `when` has an active tag, when its consolidation is enabled.
/// With two active entries the memory server does not resolve, so neither entry applies.
#[must_use]
pub(crate) fn active_consolidation<'a>(
    memory: &'a [crate::config::Memory],
    active_tags: &std::collections::BTreeSet<String>,
) -> Option<&'a crate::config::ConsolidationConfig> {
    crate::memory::auto_prune::single_active(memory, active_tags)
        .and_then(|m| m.consolidation.as_ref())
        .filter(|c| c.enabled)
}

/// Send one prompt to the configured model, and give its reply text.
///
/// # Errors
/// The backend cannot start or be reached, times out, or gives no complete answer.
pub(crate) async fn ask_model(
    backend: &crate::config::ConsolidationBackend,
    prompt: &str,
) -> anyhow::Result<String> {
    use crate::config::ConsolidationBackend;
    match backend {
        ConsolidationBackend::ClaudeCli => call_claude(prompt, CliOutput::Text).await,
        ConsolidationBackend::AnthropicApi => call_anthropic_api(prompt).await,
    }
}

/// What names one consolidation run: the project, and the id of the run that started it.
struct RunScope<'a> {
    project: &'a str,
    run_id: &'a str,
}

/// The id of this run: the run tag its checkpoint was written with, or empty without a checkpoint.
fn run_id(checkpoint: Option<&std::path::Path>) -> String {
    checkpoint
        .and_then(|p| {
            // An empty id on a resumed run makes the rule request ids differ from the first
            // run, so the seen-set misses a repeat.
            checkpoint::load(p)
                .inspect_err(|e| phase::record_fixed_with_cause(phase::RUN_TAG_NOTICE, e))
                .ok()
        })
        .and_then(|c| c.inputs["run_tag"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Store a single consolidation rule via `icm_memory_store`, unless this exact rule was already
/// stored for `project` (#2397). The seen-set catches a resumed run that repeats a stored rule;
/// the similarity check in [`store_new_rules`] stays as the second line of defense.
async fn store_rule(
    client: &McpHttpClient,
    state_dir: Option<&std::path::Path>,
    run: &RunScope<'_>,
    rule: &str,
) -> anyhow::Result<()> {
    let project = run.project;
    // The run id keeps a rule that the user later forgot from being skipped as already stored; it
    // is the same for a resumed run, which is the repeat the seen-set exists to catch.
    let id = idempotency::request_id(&[project, "consolidation", run.run_id, rule]);
    let guard = idempotency::Guard::new(state_dir, project, &id);
    if guard.as_ref().is_some_and(idempotency::Guard::already_done) {
        return Ok(());
    }
    let args = serde_json::json!({
        "content": rule,
        "topic": dedup::rule_topic(project),
        "type": "semantic",
        "importance": "high",
        "keywords": [format!("request:{id}")],
    });
    // The write breaker keeps a slow server from costing one timeout for each rule (#4338).
    crate::hook_run::recall_breaker::write::guard_in(
        state_dir,
        client.call_tool("icm_memory_store", args),
    )
    .await?;
    if let Some(guard) = &guard {
        guard.done();
    }
    Ok(())
}

/// The line that a consolidation run logs. A rule whose duplicate check or store failed is
/// counted, so the log says that the next run tries it again.
fn summary(
    records: usize,
    rules: usize,
    backend: impl std::fmt::Debug,
    (stored, duplicates, failed): (usize, usize, usize),
) -> String {
    let mut msg = format!(
        "consolidation: distilled {records} memory records into {rules} semantic rule(s) \
         (backend: {backend:?}, rules stored: {stored}, duplicates skipped: {duplicates}"
    );
    if failed > 0 {
        msg.push_str(&format!(
            ", failed: {failed}, tried again on the next run; the notices name each cause"
        ));
    }
    msg.push(')');
    msg
}

/// How far the first half of a consolidation run got.
enum Distilled {
    /// The model returned a summary; `records` is the number of memories it read, 0 on a resume.
    Summary { text: String, records: usize },
    /// The run ends here. `settled` is true when nothing is left to retry (too few records, or no
    /// rules), and false for a failure that a later run may fix.
    Stop { msg: String, settled: bool },
}

/// Steps 1-4: recall recent memories, check the precondition, and ask the model for rules. On a
/// model success the summary goes into the checkpoint, so a resume after a failed store never
/// pays for the model again (#2396).
async fn distill(
    cc: &crate::config::ConsolidationConfig,
    client: &McpHttpClient,
    project: &str,
    checkpoint: Option<&std::path::Path>,
) -> Distilled {
    let recall_result = tracing::debug_span!("consolidation_recall")
        .in_scope(|| recent::recall_recent(client, project))
        .await;

    let output = match recall_result {
        Ok(out) => out,
        Err(e) => {
            let msg = format!("consolidation: recall failed (fail-soft): {e}");
            record_fixed_with_cause(RECALL_NOTICE, &e);
            return Distilled::Stop {
                msg,
                settled: false,
            };
        }
    };

    let records = match crate::memory::recall_json::parse(&output) {
        Ok(records) => records,
        Err(e) => {
            let msg = format!("consolidation: recall reply unreadable (fail-soft): {e}");
            record_fixed_with_cause(RECALL_REPLY_NOTICE, &e);
            return Distilled::Stop {
                msg,
                settled: false,
            };
        }
    };
    if records.len() < MIN_RECORDS {
        let msg = format!(
            "consolidation: skipping — only {} record(s) found, need at least {MIN_RECORDS}",
            records.len(),
        );
        tracing::debug!("{msg}");
        return Distilled::Stop { msg, settled: true };
    }
    tracing::info!(
        count = records.len(),
        "consolidation: recalling {} memory records",
        records.len(),
    );

    let summaries: Vec<String> = records.iter().map(|r| r.summary.clone()).collect();
    let prompt = build_prompt(cc.max_rules_per_session, &summaries);
    let llm_result = tracing::debug_span!("consolidation_llm_call")
        .in_scope(|| ask_model(&cc.backend, &prompt))
        .await;

    match llm_result {
        Ok(text) => {
            note_phase(checkpoint, "summarized", Some(&text));
            Distilled::Summary {
                text,
                records: records.len(),
            }
        }
        Err(e) => {
            let msg = format!("consolidation: LLM call failed (fail-soft): {e}");
            record_fixed_with_cause(LLM_NOTICE, &e);
            Distilled::Stop {
                msg,
                settled: false,
            }
        }
    }
}

/// Run post-session consolidation with the active memory entry's settings
/// (see [`active_consolidation`]).
///
/// Recalls recent memories from the ICM backend, preconditions ≥3 records,
/// calls the Anthropic Messages API for distillation, and stores the
/// resulting rules as semantic/high memories. With a `checkpoint`, the run
/// records its phase, keeps the model summary, and deletes the file only
/// when no work is left to retry (#2396). `state_dir` holds the seen-set that keeps a resumed run
/// from storing a rule twice (#2397).
///
/// # Errors
/// All errors are caught and recorded as agent notices — this function
/// always returns `Ok(summary)` to match the fail-soft contract.
pub(crate) async fn run(
    cc: &crate::config::ConsolidationConfig,
    client: &McpHttpClient,
    project: &str,
    state_dir: Option<&std::path::Path>,
    checkpoint: Option<&std::path::Path>,
) -> anyhow::Result<String> {
    tracing::info!(
        max_rules = cc.max_rules_per_session,
        backend = ?cc.backend,
        "running post-session consolidation"
    );

    let (llm_output, records) = match saved_summary(checkpoint) {
        Some(text) => (text, 0),
        None => match distill(cc, client, project, checkpoint).await {
            Distilled::Summary { text, records } => (text, records),
            Distilled::Stop { msg, settled } => {
                if settled {
                    settle(checkpoint);
                }
                return Ok(msg);
            }
        },
    };

    // Step 5: Parse bullet points
    let rules = bullets::parse_bullets(&llm_output);

    if rules.is_empty() {
        let msg = format!("consolidation: LLM returned no rules (parsed {records} records)");
        tracing::debug!("{msg}");
        // A reply with text and no `- ` bullet is a format change, not an empty result. Its
        // content would be lost with no notice (#3507).
        if !llm_output.trim().is_empty() {
            notice_with_fix(
                "consolidation: the model reply has no '- ' rule bullets, so nothing was stored. \
                 Fix: check the consolidation prompt and the model that answers it.",
            );
        }
        settle(checkpoint);
        return Ok(msg);
    }

    // Enforce max_rules client-side (spec R5)
    let max_rules = cc.max_rules_per_session as usize;
    let rules: Vec<&str> = rules.iter().map(|s| s.as_str()).take(max_rules).collect();

    // Step 6: Store each rule
    let run_id = run_id(checkpoint);
    let scope = RunScope {
        project,
        run_id: &run_id,
    };
    let (stored, duplicates) = store_new_rules(client, state_dir, &scope, &rules).await;

    let failed = rules.len().saturating_sub(stored + duplicates);
    let msg = summary(
        records,
        rules.len(),
        &cc.backend,
        (stored, duplicates, failed),
    );
    if failed > 0 {
        notice(&msg);
    } else {
        tracing::info!("{msg}");
        settle(checkpoint);
    }
    Ok(msg)
}

#[cfg(test)]
#[expect(clippy::expect_used, reason = "test code")]
mod tests;
