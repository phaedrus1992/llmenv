<!-- markdownlint-disable MD013 -->

# minimax-code (mcode) vs the Claude Code engine: gap report

Sources:

- Installed binary: `mcode` 0.9.1 (npm `@minimax-ai/code`, released 2026-12-21), at `~/.minimax-code/releases/0.9.1`.
- Source: the public `MiniMax-AI/minimax-code` repo, tag `v0.8.5`, commit `bafeb38`.
  This is the newest public source sync.
  Releases 0.8.6 to 0.9.1 have no public source, and the shipped JavaScript is minified with no source maps.
  Every `minimax-code/<path>:<line>` citation below is at `v0.8.5`.
- Delta: the `0.8.6` to `0.9.1` sections of the `CHANGELOG.md` and the `README.md` shipped in the 0.9.1 package.
- Run checks: the 0.9.1 binary with a private data dir (`MINIMAX_DATA_DIR=<llmenv>/.tmp/mcode-data`), so the checks did not touch the user's `~/.minimax`.
  The model was a local Qwen4 35B model behind a custom OpenAI-compatible provider, not a MiniMax model.
  Behavior that depends on the model, such as which tool the model chose, is a property of that model, not of `mcode`.
  A probe plugin in Claude Code format recorded the stdin of every hook call.
- llmenv: `release/3.x` at `8da973ef`.
  llmenv citations name a file and an identifier, not a line, because line numbers differ between release lines.

Issue: [#4560](https://github.com/phaedrus1992/llmenv/issues/4560) (epic).

Each finding carries one of three marks:

- **run-verified (0.9.1)**: reproduced with the installed 0.9.1 binary.
- **source-verified (v0.8.5)**: read in the `v0.8.5` source, not reproduced, and not changed by any 0.8.6 to 0.9.1 changelog entry.
- **changelog-only**: stated in the 0.9.1 `CHANGELOG.md` or `README.md`, with no source and no run check.

## 1. Summary

## 2. Adapter checklist

## 3. The user's configuration

## 4. Gaps by owner

## 5. Bunny

## 6. Issues
