//! The integration tests, built as one binary (#4073).
//!
//! Each file in `tests/` used to be its own binary, and every change to the library linked all
//! 58 of them again, about 23 s each. One binary links once. A test is named by its module,
//! such as `smoke_suite::name`, so `cargo nextest run -E 'test(/^smoke_suite::/)'` runs one
//! file. nextest still runs each test in its own process.

mod support;

mod adapter_failure_reporting;
mod check_stale;
mod child_notices;
mod claude_code_adapter;
mod clean_command;
mod cli_color_support;
mod cli_no_args_help;
mod closed_stdout;
mod completions_install;
mod config_context;
mod config_parse;
mod consolidate_dry_run;
mod context_command;
mod docs_sync;
mod doctor_cache_dir_owner_only;
mod doctor_mcp_servers;
mod doctor_network_scope_orphan;
mod doctor_replay_jobs;
mod doctor_version_skew;
mod drain_command;
mod edit_supervision;
mod engine_capabilities_coverage;
mod export_auto_prune;
mod extra_tags_env_var;
mod gc_unreadable_generation;
mod hook_run_failsoft;
mod hook_run_launch_notice;
mod icm_tag_mapping;
mod init_scaffolds_agents_md;
mod launch;
mod materialize;
mod mcp_cleartext_public;
mod mcp_config;
mod memory_commands;
mod merge;
mod merge_proptest;
mod native_passthrough;
mod onboarding_cli;
mod path_operations_proptest;
mod plugin_cache;
mod plugin_config;
mod plugin_sync_missing_path;
mod plugin_sync_unselected;
mod plugin_versions;
mod post_materialize;
mod readme_links;
mod recall_breaker_notice;
mod release_metadata;
mod release_reflow_markdown;
mod sandbox_dockerfile_pinned_by_digest;
mod sandbox_image_renovate_tracking;
mod setup_smoke;
mod shell_hook;
mod smoke_suite;
mod statusline_config_error;
mod statusline_pr_refresh;
mod statusline_smoke;
mod sync;
mod task_abandon_cli;
mod task_batch_cli;
mod task_cli;
mod task_cli_ownership;
mod task_ls_cli;
mod task_nested_cli;
mod task_nudges;
mod temp_env;
mod test_isolation_guard;
mod tmp_guard_command;
mod top_level_host;
mod transcript_queue;
mod version_extraction;
