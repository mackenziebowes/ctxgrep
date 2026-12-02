---
name: ctxgrep
description: >-
  Search and review past Claude Code and Antigravity conversation transcripts
  on this machine using ctxgrep. Use when the user asks about prior sessions,
  earlier decisions, previous user prompts, past errors, or cross-session memory.
---

# ctxgrep (Cross-Session Transcript Search)

Use `ctxgrep` to search and inspect local transcripts across both Claude Code (`~/.claude/projects`) and Antigravity (`~/.gemini/antigravity*/brain`).

## Refreshing the Index

Antigravity and Claude Code turns are indexed incrementally after each turn by this plugin's `Stop` hook, and you can refresh all sources anytime:

```bash
ctxgrep index
```

Check setup and store health if search returns unexpected results:

```bash
ctxgrep doctor
```

## Searching Past Sessions

```bash
# Full-text word search (AND by default; supports "exact phrase", prefix*, OR, NOT, NEAR(a b, 10))
ctxgrep <words>

# Narrow by harness / agent, role, tool, workspace, or time
ctxgrep --agent antigravity <words>
ctxgrep --role user <words>
ctxgrep --role thinking <words>
ctxgrep --tool run_command <words>
ctxgrep --cwd <folder-substring> <words>
ctxgrep --since 3d <words>

# Regex search and surrounding turns
ctxgrep -E -i '<regex>' --since 7d
ctxgrep -C 2 <words>
ctxgrep -l <words>    # list matching sessions
ctxgrep -c <words>    # count matching turns
```

## Reading a Session

```bash
# Read one session (ID prefix or agent name; newest session for that agent)
ctxgrep session <session-prefix>

# Conversation only (user + assistant turns), or full untruncated messages
ctxgrep session <session-prefix> --talk
ctxgrep session <session-prefix> --full
ctxgrep session <session-prefix> --from 10 --to 30 --full
```

If `ctxgrep` is not on `PATH`, check `~/.local/bin/ctxgrep`, `~/.cargo/bin/ctxgrep`, or the repository's `target/release/ctxgrep`.
