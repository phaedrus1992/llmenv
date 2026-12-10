//! `llmenv consolidate --dry-run`: run consolidation on fixed summaries for an eval (#4306).

use std::path::Path;

use anyhow::Context as _;

use crate::config::{Config, ConsolidationConfig};
use crate::consolidation::dry_run;
use crate::paths;

/// The consolidation settings of the active memory entry. The entry's `enabled` flag is not
/// checked, because a dry run starts no session and stores nothing.
fn dry_run_config(config_path: &Path) -> anyhow::Result<ConsolidationConfig> {
    let config = Config::load(config_path)?;
    let env = crate::scope::matcher::Env::detect_for_config(&config)?;
    let active = crate::scope::evaluate(&config, &env);
    let config_dir = config_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("config path {} has no parent", config_path.display()))?;
    let merged = crate::hook_run::merged_memory(&config, config_dir, &active)?;
    crate::memory::auto_prune::single_active(&merged.memory, &active.tags)
        .and_then(|entry| entry.consolidation.clone())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no active memory entry sets \"consolidation\" in {}. Add a \"consolidation\" \
                 block with a \"backend\" to the memory entry that is active here.",
                config_path.display()
            )
        })
}

/// Run the cases in `input` and print one JSON line for each on stdout.
///
/// # Errors
/// Fails when the input or the config cannot be read, or when no case could run.
pub(super) fn run(input: &Path) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(input)
        .with_context(|| format!("cannot read the cases file {}", input.display()))?;
    let cc = dry_run_config(&paths::config_path()?)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime for the dry run")?;
    let tally = rt.block_on(dry_run::run(&cc, &text, &mut std::io::stdout().lock()))?;
    for error in &tally.errors {
        eprintln!("consolidate --dry-run: {error}");
    }
    eprintln!(
        "consolidate --dry-run: {} of {} cases ran",
        tally.ran, tally.total
    );
    Ok(())
}
