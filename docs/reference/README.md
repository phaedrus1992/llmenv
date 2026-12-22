# Reference

Per-tool reference notes on the configuration surfaces llmenv targets, each
analyzed against what llmenv currently materializes. These are the basis for
future design docs and err on the side of too much detail.

- [claude-code/](./claude-code/) — Claude Code config surfaces (settings, hooks,
  permissions, skills, subagents, MCP, memory, statusline, plugins, env vars) and
  a consolidated gap analysis vs llmenv.
- [codex/](./codex/) — OpenAI Codex CLI config surfaces (`config.toml`, model
  providers, sandbox/approvals, MCP, AGENTS.md, hooks, profiles, skills, auth,
  env vars, enterprise) and a consolidated gap analysis framed as what a
  greenfield `CodexAdapter` would need to build.
- [pi-durable-evaluation.md](./pi-durable-evaluation.md) — evaluation of the pi
  coding agent and pi-durable against llmenv + Claude Code: hooks, determinism,
  token efficiency, multi-project scopes, multi-channel access, model routing,
  and a recommendation (#2372).
- [context-management-evaluation.md](./context-management-evaluation.md) — evaluation of
  context-management research (Context Language Models, pi-clm, connectome, open-strix,
  compaction and forgetting posts, salience and subliminal-learning papers) against
  llmenv: technique inventory, gaps found, fit per goal, and an ordered recommendation
  (#2377).
- [opencode-v2-parity.md](./opencode-v2-parity.md) — gaps between the Claude Code
  engine and the opencode engine under opencode v2.0.31: the plugin API rewrite,
  config schema changes, hook-run tool-name mismatches, and the work to reach
  parity.
- [crush-gap-report.md](./crush-gap-report.md) — gaps between the Claude Code
  engine and the Crush engine under Crush v0.98.1, compared with v0.81.0 (when
  the Crush adapter landed), and the improvements filed for v3.14.0.
- [minimax-code-gap-report.md](./minimax-code-gap-report.md) — gaps between the
  Claude Code engine and MiniMax Code (`mcode`) 0.9.1, tested against the user's
  real configuration, with an owner for each gap and notes on the Bunny mode.
- [omp-gap-report.md](./omp-gap-report.md) — gaps between the Claude Code
  engine and oh-my-pi (`omp`) 19.8.6, tested against the user's real
  configuration, with a search for third-party plugins that close each gap and
  a comparison with `mcode`.
- [unattended-run-2026-10-19.md](./unattended-run-2026-10-19.md) — report of
  the unattended run over milestone v3.13.0: the work merged, the blocked
  issues and their open decisions, the review, and the lessons.
