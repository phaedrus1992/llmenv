//! The dispatch of the `llmenv` subcommands (#4055).
//!
//! One function holds one group of commands. A group function runs the commands that it knows and
//! hands any other command back, so no function holds the whole `match`. A group function returns
//! the result of the command, and the `?` operator stays out of the arms, because each `?` counts
//! as a branch of the function.

use std::path::PathBuf;

use crate::cli::{
    ColorMode, Command, MemoryCommand, ReadOnceCommand, checked_checkpoint, clean, doctor, guard,
    permissions, prefill, proxy_restart, read_job_payload, replay_jobs, run_completions,
    run_completions_install, run_context, run_edit, run_export, run_hook, run_init, run_login,
    run_plugin_sync, run_regenerate, run_statusline_cmd, run_sync, run_task_command, run_validate,
    setup, status, upgrade,
};
use crate::paths;

/// What a group function did with a command.
enum Routed {
    /// The group ran the command.
    Done,
    /// The group does not know the command.
    Pass,
}
use Routed::{Done, Pass};

/// Run `command`, or print the usage when there is none.
///
/// # Errors
/// Returns the error of the command that ran.
pub(super) fn dispatch(
    command: Option<Command>,
    use_color: bool,
    color: ColorMode,
) -> anyhow::Result<()> {
    let Some(command) = command else {
        eprintln!("Usage: llmenv [COMMAND]");
        eprintln!("Run 'llmenv --help' for more information.");
        return Ok(());
    };
    // Every command is routed to the group that runs it. The compiler refuses a new variant
    // until it is named here, so a developer must choose a group, and a group that does not
    // handle its command reaches the error below (#4059).
    let routed = match command {
        command @ Command::Doctor { .. } => environment_commands(command, use_color, color)?,
        command @ Command::Export { .. } => environment_commands(command, use_color, color)?,
        command @ Command::Regenerate => environment_commands(command, use_color, color)?,
        command @ Command::Statusline => status_commands(command, use_color, color)?,
        command @ Command::Hook { .. } => shell_commands(command, use_color, color)?,
        command @ Command::Init { .. } => environment_commands(command, use_color, color)?,
        command @ Command::Setup(..) => environment_commands(command, use_color, color)?,
        command @ Command::Status { .. } => status_commands(command, use_color, color)?,
        command @ Command::Context { .. } => status_commands(command, use_color, color)?,
        command @ Command::ScopeLs => deprecated_listing_commands(command, use_color, color)?,
        command @ Command::TagLs => deprecated_listing_commands(command, use_color, color)?,
        command @ Command::BundleLs => deprecated_listing_commands(command, use_color, color)?,
        command @ Command::McpLs => deprecated_listing_commands(command, use_color, color)?,
        command @ Command::MarketplaceLs => deprecated_listing_commands(command, use_color, color)?,
        command @ Command::PluginLs => deprecated_listing_commands(command, use_color, color)?,
        command @ Command::PluginSync => sync_commands(command, use_color, color)?,
        command @ Command::Sync { .. } => sync_commands(command, use_color, color)?,
        command @ Command::CheckStale { .. } => guard_commands(command, use_color, color)?,
        command @ Command::Validate => status_commands(command, use_color, color)?,
        command @ Command::Edit { .. } => status_commands(command, use_color, color)?,
        command @ Command::Completions { .. } => shell_commands(command, use_color, color)?,
        command @ Command::ConfigContext { .. } => guard_commands(command, use_color, color)?,
        command @ Command::ConfigGuard { .. } => guard_commands(command, use_color, color)?,
        command @ Command::TmpGuard { .. } => guard_commands(command, use_color, color)?,
        command @ Command::Throttle { .. } => guard_commands(command, use_color, color)?,
        command @ Command::HookRun { .. } => job_commands(command, use_color, color)?,
        command @ Command::SessionLogRecord { .. } => job_commands(command, use_color, color)?,
        command @ Command::SessionLogDrain => job_commands(command, use_color, color)?,
        command @ Command::IcmStore { .. } => job_commands(command, use_color, color)?,
        command @ Command::StatuslinePrRefresh => job_commands(command, use_color, color)?,
        command @ Command::ConsolidationRun { .. } => job_commands(command, use_color, color)?,
        command @ Command::CbmIndexRun { .. } => job_commands(command, use_color, color)?,
        command @ Command::Login { .. } => shell_commands(command, use_color, color)?,
        command @ Command::Launch { .. } => shell_commands(command, use_color, color)?,
        command @ Command::Clean(..) => sync_commands(command, use_color, color)?,
        command @ Command::Drain => sync_commands(command, use_color, color)?,
        command @ Command::Prefill(..) => sync_commands(command, use_color, color)?,
        command @ Command::Permissions { .. } => sync_commands(command, use_color, color)?,
        command @ Command::Prune(..) => sync_commands(command, use_color, color)?,
        command @ Command::ReadOnce { .. } => data_commands(command, use_color, color)?,
        command @ Command::Memory { .. } => data_commands(command, use_color, color)?,
        command @ Command::Consolidate { .. } => data_commands(command, use_color, color)?,
        command @ Command::Upgrade { .. } => sync_commands(command, use_color, color)?,
        command @ Command::Task { .. } => data_commands(command, use_color, color)?,
    };
    match routed {
        Done => Ok(()),
        Pass => {
            anyhow::bail!("llmenv: the command has no handler. This is a bug. Run `llmenv --help`")
        }
    }
}

fn environment_commands(
    command: Command,
    use_color: bool,
    _color: ColorMode,
) -> anyhow::Result<Routed> {
    let result = match command {
        // `clap` refuses `--restart-memory-proxy` together with `--gc`, `--all`, or `--probe-mcp`,
        // so the three are false here and no requested check is dropped (#4212).
        Command::Doctor {
            restart_memory_proxy: true,
            ..
        } => proxy_restart::run(use_color),
        Command::Doctor {
            replay_jobs: true, ..
        } => replay_jobs::run(use_color),
        Command::Doctor {
            gc, all, probe_mcp, ..
        } => doctor::run_doctor(gc, all, probe_mcp, use_color),
        Command::Export {
            scope,
            tag,
            explain,
            compress,
        } => run_export(scope, tag, explain, compress),
        Command::Regenerate => run_regenerate(),
        Command::Init { path, repo } => run_init(path, repo),
        Command::Setup(args) => setup::run_setup_command(args),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

fn status_commands(command: Command, use_color: bool, _color: ColorMode) -> anyhow::Result<Routed> {
    let result = match command {
        Command::Statusline => run_statusline_cmd(use_color),
        Command::Status { section } => status::run_status(section, use_color),
        Command::Context { bundle, why } => run_context(bundle.as_deref(), why, use_color),
        Command::Validate => run_validate(use_color),
        Command::Edit { bundle } => run_edit(bundle),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

fn shell_commands(command: Command, _use_color: bool, _color: ColorMode) -> anyhow::Result<Routed> {
    let result = match command {
        Command::Hook { shell } => run_hook(&shell),
        Command::Login { global } => run_login(global),
        Command::Launch {
            scope,
            tag,
            compress,
            auto_restart,
            container,
            no_container,
            engine,
            args,
        } => crate::launch::run(
            &engine,
            args,
            crate::launch::LaunchScope {
                scope,
                tag,
                compress,
                auto_restart,
                container_override: container_choice(container, no_container),
            },
        ),
        Command::Completions {
            shell,
            install,
            dir,
            force,
        } => run_completions_command(shell, install, dir, force),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

/// The `--container` and `--no-container` flags as one choice. clap rejects both together, so at
/// most one of the two is true.
fn container_choice(container: bool, no_container: bool) -> Option<bool> {
    match (container, no_container) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

/// `llmenv completions`: print the script, or install it with `--install` or `--dir`.
fn run_completions_command(
    shell: Option<clap_complete::Shell>,
    install: bool,
    dir: Option<PathBuf>,
    force: bool,
) -> anyhow::Result<()> {
    if install || dir.is_some() {
        return run_completions_install(shell, dir, force);
    }
    // A printed script overwrites nothing, so the flag would be dropped without a message
    // (#4212).
    anyhow::ensure!(
        !force,
        "--force has no effect without --install or --dir. Fix: add --install or --dir, or remove \
         --force."
    );
    let shell =
        shell.ok_or_else(|| anyhow::anyhow!("SHELL is required unless --install is passed"))?;
    run_completions(shell)
}

/// The old listing commands. Each one prints a deprecation line and runs `status <section>`.
fn deprecated_listing_commands(
    command: Command,
    use_color: bool,
    _color: ColorMode,
) -> anyhow::Result<Routed> {
    let (old, new, section) = match command {
        Command::ScopeLs => ("scope-ls", "scopes", status::StatusSection::Scopes),
        Command::TagLs => ("tag-ls", "tags", status::StatusSection::Tags),
        Command::BundleLs => ("bundle-ls", "bundles", status::StatusSection::Bundles),
        Command::McpLs => ("mcp-ls", "mcps", status::StatusSection::Mcps),
        Command::MarketplaceLs => (
            "marketplace-ls",
            "marketplaces",
            status::StatusSection::Marketplaces,
        ),
        Command::PluginLs => ("plugin-ls", "plugins", status::StatusSection::Plugins),
        _ => return Ok(Pass),
    };
    eprintln!("warning: '{old}' is deprecated; use 'status {new}' instead");
    status::run_status(Some(section), use_color).map(|()| Done)
}

fn sync_commands(command: Command, use_color: bool, _color: ColorMode) -> anyhow::Result<Routed> {
    let result = match command {
        Command::PluginSync => run_plugin_sync(),
        Command::Sync { dry_run } => run_sync(dry_run),
        Command::Upgrade { check, track } => upgrade::run_upgrade(track, check),
        Command::Clean(args) => clean::run_clean(&args, use_color),
        Command::Prune(args) => clean::run_prune_alias(&args, use_color),
        Command::Drain => run_drain_command(),
        Command::Prefill(args) => prefill::run_prefill(&args),
        Command::Permissions { command } => permissions::run_permissions(&command),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

/// The commands that the hooks run on every tool call, outside `hook-run`.
fn guard_commands(command: Command, use_color: bool, _color: ColorMode) -> anyhow::Result<Routed> {
    let result = match command {
        Command::CheckStale { auto_fix, engine } => {
            guard::dispatch_check_stale(use_color, auto_fix, &engine)
        }
        Command::ConfigContext { engine } => guard::dispatch_config_context(&engine),
        Command::ConfigGuard { engine } => guard::dispatch_config_guard(&engine),
        Command::TmpGuard { engine } => guard::dispatch_tmp_guard(&engine),
        Command::Throttle { event } => guard::dispatch_throttle(&event),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

/// `hook-run` and the detached jobs that it starts.
fn job_commands(command: Command, _use_color: bool, _color: ColorMode) -> anyhow::Result<Routed> {
    let result = match command {
        Command::HookRun { event, engine } => run_hook_run(&event, &engine),
        Command::SessionLogRecord { checkpoint } => run_session_log_record(checkpoint),
        Command::SessionLogDrain => run_session_log_drain(),
        Command::IcmStore { checkpoint } => run_icm_store(checkpoint),
        Command::StatuslinePrRefresh => crate::cli::statusline::widget::pr_refresh::run(),
        Command::ConsolidationRun { checkpoint } => run_consolidation(checkpoint),
        Command::CbmIndexRun { checkpoint } => run_cbm_index(checkpoint),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

/// `llmenv hook-run <event>`: run the hook, and exit 2 when it blocks the tool call.
fn run_hook_run(event: &str, engine: &str) -> anyhow::Result<()> {
    tracing::debug!(engine, "hook-run invoked by engine");
    // Rejected, not warned about: hook-run dispatches on the adapter, so an unknown id would
    // run the hook against whatever the environment looks like (#1386).
    crate::adapter::require_known_engine(engine)?;
    if crate::hook_run::run(event, engine)? == crate::hook_run::HookExit::Block {
        // Exit 2 is what makes a `PreToolUse` deny stop the tool call on Claude Code, and the
        // plugin shim of opencode reads it too. Exiting here, and not returning an error, keeps
        // the deny reason (already on stderr and stdout) free of an `llmenv: ...` prefix.
        std::process::exit(2);
    }
    Ok(())
}

/// The detached job that records a session-log line. The checkpoint check starts the notice
/// spool, so an error on stdin reaches the agent.
fn run_session_log_record(checkpoint: Option<PathBuf>) -> anyhow::Result<()> {
    let checkpoint = checked_checkpoint(checkpoint)?;
    let payload_json = read_job_payload()?;
    crate::session_log::detached::run_record(&payload_json, checkpoint.as_deref())
}

/// `llmenv drain`: record the queued session-log events now and report progress (#4495).
fn run_drain_command() -> anyhow::Result<()> {
    let state_dir = crate::hook_run::checkpoint::state_folder::drain_state_dir()?;
    crate::session_log::queue::run_on_demand(&state_dir, &mut std::io::stdout().lock())
}

/// The detached job that records the queued session-log events (#4035).
fn run_session_log_drain() -> anyhow::Result<()> {
    let state_dir = checked_state_dir()?;
    crate::session_log::queue::run_drain(&state_dir)
}

/// The state folder of a job that has no checkpoint file. The check starts the notice spool, so a
/// notice from the job reaches the agent (#3398).
fn checked_state_dir() -> anyhow::Result<PathBuf> {
    checked_checkpoint(None)?;
    crate::hook_run::checkpoint::state_folder::absolute_state_dir()
}

/// The detached job that stores a memory.
fn run_icm_store(checkpoint: Option<PathBuf>) -> anyhow::Result<()> {
    let checkpoint = checked_checkpoint(checkpoint)?;
    let payload_json = read_job_payload()?;
    crate::hook_run::detached_store::run_icm_store(&payload_json, checkpoint.as_deref())
}

/// The detached job that consolidates memories.
fn run_consolidation(checkpoint: Option<PathBuf>) -> anyhow::Result<()> {
    let checkpoint = checked_checkpoint(checkpoint)?;
    crate::hook_run::detached_consolidation::run_consolidation(
        &paths::config_path()?,
        checkpoint.as_deref(),
    )
}

/// The detached job that indexes a project for codebase-memory.
fn run_cbm_index(checkpoint: PathBuf) -> anyhow::Result<()> {
    let checkpoint = checked_checkpoint(Some(checkpoint))?.unwrap_or_default();
    crate::hook_run::detached_cbm::run_cbm_index(&checkpoint)
}

fn data_commands(command: Command, _use_color: bool, color: ColorMode) -> anyhow::Result<Routed> {
    let result = match command {
        Command::ReadOnce { command } => run_read_once(command),
        Command::Memory { command } => run_memory(command),
        Command::Consolidate { input, .. } => super::consolidate::run(&input),
        Command::Task { command } => run_task_command(*command, color),
        _ => return Ok(Pass),
    };
    result.map(|()| Done)
}

fn run_read_once(command: ReadOnceCommand) -> anyhow::Result<()> {
    match command {
        ReadOnceCommand::Clear => guard::timed("read-once", || {
            crate::hook_run::read_once::clear_cache(&paths::state_dir()?)
        }),
    }
}

fn run_memory(command: MemoryCommand) -> anyhow::Result<()> {
    memory_route::route(command, &memory_route::REAL)
}

mod memory_route;

#[cfg(test)]
#[allow(clippy::expect_used, reason = "test code")]
mod tests {
    use clap::CommandFactory as _;

    /// A proxy restart reports on the proxy only, and its arm ignores the diagnostic flags. Each
    /// flag is refused with its name, so no check is dropped without a message (#4212).
    #[test]
    fn a_proxy_restart_refuses_the_diagnostic_flags() {
        for flag in ["--gc", "--all", "--probe-mcp"] {
            let err = crate::cli::Cli::command()
                .try_get_matches_from(["llmenv", "doctor", "--restart-memory-proxy", flag])
                .expect_err("the combination must be refused");
            let text = err.to_string();
            assert!(text.contains(flag), "{flag} is not named in {text}");
            assert!(text.contains("--restart-memory-proxy"), "{text}");
        }
    }

    /// A replay of the jobs that gave up reports on those jobs only, so each other mode is refused
    /// with its name (#4266).
    #[test]
    fn a_job_replay_refuses_the_other_doctor_modes() {
        for flag in ["--gc", "--all", "--probe-mcp", "--restart-memory-proxy"] {
            let err = crate::cli::Cli::command()
                .try_get_matches_from(["llmenv", "doctor", "--replay-jobs", flag])
                .expect_err("the combination must be refused");
            let text = err.to_string();
            assert!(text.contains(flag), "{flag} is not named in {text}");
            assert!(text.contains("--replay-jobs"), "{text}");
        }
    }

    /// A printed script overwrites nothing, so `--force` on its own is refused with the fix
    /// rather than dropped (#4212).
    #[test]
    fn completions_refuses_force_without_an_install_mode() {
        let err =
            super::run_completions_command(Some(clap_complete::Shell::Zsh), false, None, true)
                .expect_err("--force must be refused");
        let text = err.to_string();
        assert!(text.contains("--force"), "{text}");
        assert!(text.contains("--install"), "{text}");
    }
}
