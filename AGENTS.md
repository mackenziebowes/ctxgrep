# AGENTS.md

Contributor and agent guide for `ctxgrep`.

## Repository Layout

- [src/main.rs](src/main.rs): Single-binary Rust CLI (`ctxgrep`), indexer, SQLite/FTS5 store management, and query engine.
- [tests/doctor.rs](tests/doctor.rs): Integration tests exercising indexing, search, `session --full`, `doctor`, and CLI flags against the built binary.
- Root multi-harness plugin bundle:
  - Antigravity manifests: [plugin.json](plugin.json), [hooks.json](hooks.json)
  - Claude Code manifests: [.claude-plugin/plugin.json](.claude-plugin/plugin.json), [hooks/hooks.json](hooks/hooks.json)
  - Shared runtime assets: [hooks/index-turn.sh](hooks/index-turn.sh), [skills/ctxgrep/SKILL.md](skills/ctxgrep/SKILL.md)

## Transcript Formats & Indexing Rules

- **Source discovery**: `src_dirs()` checks `CTXGREP_SRC` (colon-separated) or defaults to `~/.claude/projects`, `~/.gemini/antigravity/brain`, `~/.gemini/antigravity-cli/brain`, and `~/.gemini/antigravity-ide/brain`.
- **Claude Code JSONL** (lines with `sessionId`):
  - Indexes `user`, `assistant` (both `text` and `thinking` parts, plus string `content`), `tool_use`, `tool_result`, and `system`.
- **Antigravity JSONL** (lines without `sessionId` that contain `step_index`):
  - `jsonl_files()` and `index` skip `chunks/` directories and skip `transcript.jsonl` whenever a sibling `transcript_full.jsonl` exists to prevent duplicate spans.
  - Derives `session_id` from the directory immediately preceding `.system_generated`, defaults `agent` to `'antigravity'`, and maps `USER_INPUT` (`user`), `PLANNER_RESPONSE` (`thinking`, `assistant`, `tool_calls` → `tool_use`), and `GENERIC` (`tool_result` when `source == "MODEL"`, else `system`).
- **Source-of-truth invariant**: Transcript files are opened strictly read-only. Never mutate user transcripts.

## Multi-Harness Plugin Conventions

- Antigravity expects [plugin.json](plugin.json) and [hooks.json](hooks.json) directly at the repo root (`Stop` in `hooks.json` is a **flat** array of handler objects without a `matcher` wrapper).
- Claude Code expects [.claude-plugin/plugin.json](.claude-plugin/plugin.json) and [hooks/hooks.json](hooks/hooks.json) (nested `hooks.Stop[].hooks[]` with `${CLAUDE_PLUGIN_ROOT}/hooks/index-turn.sh`).
- [hooks/index-turn.sh](hooks/index-turn.sh) handles both `.transcriptPath` (Antigravity) and `.transcript_path` (Claude Code), and must always print `{}` to stdout and exit `0` so it never blocks a turn loop.
- Keep [plugin.json](plugin.json) and [.claude-plugin/plugin.json](.claude-plugin/plugin.json) synchronized on `name`, `description`, and `version`.

## Versioning & Verification

- Follow [Semantic Versioning](https://semver.org/): keep `version` synchronized across [Cargo.toml](Cargo.toml), [Cargo.lock](Cargo.lock), [plugin.json](plugin.json), [.claude-plugin/plugin.json](.claude-plugin/plugin.json), [INSTALL.md](INSTALL.md), and [CHANGELOG.md](CHANGELOG.md).
- Integration tests must allocate temporary directories under `CARGO_TARGET_TMPDIR` (never `/tmp`).
- Verify every change before finishing:

```bash
cargo test
cargo build --release
```
