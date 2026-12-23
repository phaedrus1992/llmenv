//! `llmenv memory consolidate`: merges the old records of a large topic into a few summaries
//! (#4410). Only the owner starts it. The consolidation at session end is a separate feature: it
//! adds rules and deletes nothing.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};

use crate::hook_run::mcp_client::McpHttpClient;
use crate::memory::backup::Backup;
use crate::memory::read;
use crate::memory::scope::MemoryScope;
use crate::util::strip_unsafe_chars;

mod merge;
mod plan;
mod restore;
mod summary;
use merge::Chunk;
use plan::LeftOut;

/// The arguments of `llmenv memory consolidate`.
#[derive(Debug, clap::Args)]
pub(crate) struct ConsolidateArgs {
    /// The exact name of the topic, as `llmenv doctor` prints it
    #[arg(required_unless_present = "restore")]
    pub topic: Option<String>,
    /// Replace the records after you confirm the summaries. Without this flag nothing changes
    #[arg(long)]
    pub apply: bool,
    /// Do not ask before the replacement
    #[arg(long, requires = "apply")]
    pub yes: bool,
    /// The number of records that one summary replaces
    #[arg(long, default_value_t = 20, value_parser = clap::value_parser!(u8).range(2..=100))]
    pub chunk_size: u8,
    /// Store the records of a backup file again, and remove the summaries that replaced them
    #[arg(long, value_name = "FILE", conflicts_with_all = ["topic", "apply", "yes", "chunk_size"])]
    pub restore: Option<PathBuf>,
    /// Restore into the active memory server, also when the backup is from another address
    #[arg(long, requires = "restore", conflicts_with = "topic")]
    pub other_server: bool,
}

/// Run the command.
///
/// # Errors
/// The memory server or the config cannot be read, `--apply` has nobody to ask, the backup cannot
/// be written, or a chunk was not merged.
pub(crate) fn run(args: &ConsolidateArgs) -> anyhow::Result<()> {
    if let Some(path) = &args.restore {
        return run_restore(path, args.other_server);
    }
    let topic = args.topic.as_deref().unwrap_or_default();
    // Checked before the model runs, because the summaries cost time and money.
    anyhow::ensure!(
        !args.apply || args.yes || can_ask(),
        "memory consolidate --apply asks before it replaces records, and this is not a terminal. \
         Nothing was changed. Fix: give --yes, or run it in a terminal"
    );
    let scope = MemoryScope::load()?;
    let backend = scope
        .entry()
        .and_then(|m| m.consolidation.as_ref())
        .map(|c| c.backend.clone())
        .unwrap_or_default();
    let client = scope.client()?;
    let model = async |prompt: String| crate::consolidation::ask_model(&backend, &prompt).await;
    let size = usize::from(args.chunk_size);
    let preview = super::blocking(|| prepare(&client, topic, size, model))?;
    println!("{}", preview.text());
    if preview.chunks.is_empty() {
        return preview.finish();
    }
    if !args.apply {
        println!("Nothing was changed. Give --apply to replace the records.");
        return Ok(());
    }
    if !args.yes && !confirm(preview.records())? {
        println!("Nothing was changed.");
        return Ok(());
    }
    let state_dir = crate::paths::state_dir()?;
    super::blocking(|| apply(&client, topic, &preview, &state_dir))
}

/// The summaries of a topic, before any change.
#[derive(Debug, Default)]
struct Preview {
    topic: String,
    /// The number of records that icm counts in the topic.
    count: usize,
    read: usize,
    left_out: LeftOut,
    chunks: Vec<Chunk>,
    /// One line for each chunk that has no usable summary.
    failed: Vec<String>,
}

/// Read the topic, plan the chunks, and ask the model for the summaries.
async fn prepare(
    client: &McpHttpClient,
    topic: &str,
    chunk_size: usize,
    model: impl AsyncFn(String) -> anyhow::Result<String>,
) -> anyhow::Result<Preview> {
    let topics = read::list_topics(client).await?;
    let Some(found) = topics.iter().find(|t| t.name == topic) else {
        anyhow::bail!(
            "the memory store has no topic {topic:?}. Fix: give the exact name, in the same \
             letter case"
        );
    };
    let records = read::read_topic(client, topic).await?;
    let read = records.len();
    let plan = plan::plan(records, chunk_size, jiff::Timestamp::now());
    if !plan.chunks.is_empty() {
        eprintln!("Asking the model for {} summaries ...", plan.chunks.len());
    }
    let (chunks, failed) = merge::summarize(plan.chunks, model).await;
    Ok(Preview {
        topic: topic.to_string(),
        count: found.count,
        read,
        left_out: plan.left_out,
        chunks,
        failed,
    })
}

impl Preview {
    /// The number of records that the summaries replace.
    fn records(&self) -> usize {
        self.chunks.iter().map(|c| c.records.len()).sum()
    }

    fn text(&self) -> String {
        let topic = strip_unsafe_chars(&self.topic);
        let mut lines = vec![format!(
            "Topic {topic}: read {} of {} records.",
            self.read, self.count
        )];
        if self.read < self.count {
            lines.push(
                "icm did not return the rest. After --apply, run the command again to go on with \
                 them."
                    .to_string(),
            );
        }
        for (n, reason) in [
            (self.left_out.critical, "critical importance"),
            (self.left_out.long_excerpt, "an excerpt too long to back up"),
            (self.left_out.recent, "written in the last 14 days"),
            (self.left_out.undated, "no valid date"),
        ] {
            if n > 0 {
                lines.push(format!("Left alone, {reason}: {n}"));
            }
        }
        for chunk in &self.chunks {
            // A terminal escape in a summary must not reach the terminal, but its lines may.
            let summary: Vec<String> = chunk.summary.lines().map(strip_unsafe_chars).collect();
            lines.push(format!(
                "\n--- chunk {}: {} records become this summary ---\n{}",
                chunk.number,
                chunk.records.len(),
                summary.join("\n")
            ));
        }
        lines.extend(self.failed.iter().cloned());
        lines.join("\n")
    }

    /// The end of a run with no summary to apply.
    fn finish(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.failed.is_empty(),
            "no chunk has a usable summary. Nothing was changed. Fix: read the reasons above, and \
             check `consolidation.backend`"
        );
        println!("The topic has too few old records to merge. Nothing was changed.");
        Ok(())
    }
}

/// The prompt reads stdin and writes to stderr.
fn can_ask() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

/// Ask the owner on the terminal. The default is no.
fn confirm(records: usize) -> anyhow::Result<bool> {
    dialoguer::Confirm::new()
        .with_prompt(format!("Replace {records} records with these summaries?"))
        .default(false)
        .interact()
        .map_err(|e| anyhow::anyhow!("cannot read the answer: {e}. Nothing was changed"))
}

/// Write the backup, then replace the records of each chunk.
async fn apply(
    client: &McpHttpClient,
    topic: &str,
    preview: &Preview,
    state_dir: &Path,
) -> anyhow::Result<()> {
    let mut backup = Backup::new(
        client.display_url(),
        preview
            .chunks
            .iter()
            .flat_map(|c| c.records.clone())
            .collect(),
        preview.chunks.iter().map(Chunk::merge).collect(),
    );
    let path = backup.write(state_dir, topic)?;
    println!("Backup: {}", path.display());
    let mut failed = preview.failed.len();
    for (index, chunk) in preview.chunks.iter().enumerate() {
        match merge::replace(client, topic, chunk).await {
            Ok(replaced) => {
                println!("chunk {}: {}", chunk.number, replaced.line);
                if replaced.summary_id.is_none() {
                    println!(
                        "chunk {}: the reply has no id of the summary, so a restore will not \
                         remove the summary",
                        chunk.number
                    );
                }
                backup.merges[index].summary_id = replaced.summary_id;
                // The records are already in the file. Without the id, a restore only leaves the
                // summary in the topic.
                if let Err(e) = backup.save(&path) {
                    println!(
                        "chunk {}: cannot add the id of the summary to the backup, so a restore \
                         will not remove the summary: {e:#}",
                        chunk.number
                    );
                }
            }
            Err(e) => {
                failed += 1;
                println!("chunk {}: {}", chunk.number, super::safe_error(&e));
            }
        }
    }
    println!(
        "To bring the records back: {}",
        crate::memory::backup::restore_command(&path)
    );
    anyhow::ensure!(failed == 0, "{failed} chunk(s) have no confirmed merge");
    Ok(())
}

/// Refuse a restore into another server than the one that held the records. A scope for work and
/// one for home can have their own servers.
fn ensure_same_server(from: Option<&str>, active: &str) -> anyhow::Result<()> {
    if let Some(from) = from.filter(|from| *from != active) {
        anyhow::bail!(
            "the backup is from the memory server {}, and the active one is {active}. Nothing was \
             changed. Fix: run the command in a folder that uses the first server, or give \
             --other-server",
            strip_unsafe_chars(from)
        );
    }
    Ok(())
}

fn run_restore(path: &Path, other_server: bool) -> anyhow::Result<()> {
    let backup = Backup::read(path)?;
    let client = MemoryScope::load()?.client()?;
    if !other_server {
        ensure_same_server(backup.server.as_deref(), &client.display_url())?;
    }
    println!("Memory server: {}", client.display_url());
    let state_dir = crate::paths::state_dir()?;
    let out = super::blocking(|| restore::restore(&client, &backup, &state_dir))?;
    for line in &out.lines {
        println!("{line}");
    }
    println!(
        "Stored {} of {} records, each with a new id and a new date.",
        out.stored,
        backup.records.len()
    );
    anyhow::ensure!(
        out.failed == 0,
        "{} change(s) were not made or not confirmed. Fix: read the reasons above, then run the \
         same command again",
        out.failed
    );
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "test code")]
mod tests;
