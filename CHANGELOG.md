# Changelog

All notable changes to `ctxgrep` will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-02

### Added
- **Antigravity support**: Index and search Antigravity `transcript_full.jsonl` logs across `~/.gemini/antigravity/brain`, `~/.gemini/antigravity-cli/brain`, and `~/.gemini/antigravity-ide/brain` (`USER_INPUT`, `PLANNER_RESPONSE`, `tool_calls`, `GENERIC`), skipping `chunks/` and compact `transcript.jsonl` duplicates.
- **Thinking blocks**: Index reasoning blocks under `--role thinking` for both Claude Code (`type: "thinking"`) and Antigravity (`PLANNER_RESPONSE.thinking`).
- **Multi-source `CTXGREP_SRC`**: Support colon-separated source directories and multi-root reporting in `ctxgrep doctor`.
- **Targeted indexing**: `ctxgrep index [--cwd DIR] [PATH...]` to incrementally index specific transcript files or folders and backfill `sessions.cwd`.
- **Full session output**: `--full` flag for `ctxgrep session` and `ctxgrep last` to disable the 400-character line truncation.
- **Multi-harness plugin (root bundle)**: Packaged `plugin.json` + `hooks.json` (Antigravity), `.claude-plugin/plugin.json` + `hooks/hooks.json` (Claude Code), shared `skills/ctxgrep/SKILL.md`, and `hooks/index-turn.sh` supporting both `.transcriptPath` and `.transcript_path`.
- **Documentation & tests**: Added `AGENTS.md`, `CHANGELOG.md`, updated `README.md`/`INSTALL.md`, and expanded integration tests in `tests/doctor.rs`.

### Removed
- Machine-specific `hooks/ctxgauge`, `backup/`, and `index/` systemd/tmux scripts so the repo root distributes cleanly as a portable plugin.

### Fixed
- `ctxgrep rebuild` now removes `<db>-wal` and `<db>-shm` sidecars reliably regardless of database filename extension.
- `local()` reuses the open SQLite connection instead of opening an in-memory SQLite connection per output line.
- `ctxgrep index` only emits 250-file progress updates when files actually produce new spans.
- `ctxgrep search` rejects unknown `--long` flags with exit code `2`, supports `--` end-of-options, and preserves `NEAR(...)` queries without mangling them with quotes.
- `ctxgrep last` skips `--from`/`--to` values when detecting an optional positional `<agent>` argument.
- Claude Code indexer now handles `assistant` messages whose `message.content` is a plain JSON string.

## [0.1.0] - 2026-11-22

### Added
- Initial `ctxgrep` release: incremental SQLite + FTS5 indexer and CLI (`index`, `rebuild`, `search`, `-E`, `-C`, `-l`, `-c`, `session`, `last`, `sql`, `doctor`) for Claude Code transcripts (`~/.claude/projects`).
- `hooks/ctxgauge`, `backup/`, and `index/` operational scripts and systemd units.
