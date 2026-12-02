# ctxgrep

`ctxgrep` is a fast cross-session transcript search CLI and multi-harness plugin. It indexes your local **Claude Code** (`~/.claude/projects`) and **Antigravity** (`~/.gemini/antigravity*/brain`) sessions—including user prompts, assistant replies, `thinking` blocks, tool calls, and tool outputs—into a single SQLite FTS5 store so you or your agents can find "that thing we figured out last week" without remembering which project or harness it happened in.

Raw transcripts are never modified, and nothing leaves your machine.

## Examples

Search across every indexed Claude Code and Antigravity session:

```bash
$ ctxgrep juniper
11-19 20:41:30  -  7be40d15:2  assistant  Astro. [Juniper] needs a Python runtime on the host, and the blog deploys to plain static hosting.
11-19 20:41:09  -  7be40d15:1  user  which static site generator did we pick for the blog, and why not [juniper]?
11-10 15:03:05  -  3f9c1a72:4  assistant  …[juniper] 4.2 renamed the cookie from [juniper]-session to jn_sess, so checkout.py:41 raises KeyError.
```

Filter by harness/agent, role (including `thinking`), tool, or workspace, and show surrounding turns with `-C`:

```bash
$ ctxgrep --agent antigravity --role thinking marzipan
12-02 10:10:05  antigravity  deadbeef:1  thinking  hook thinking [marzipan]

$ ctxgrep -C 1 --cwd shop KeyError
  11-10 15:02:41  -  3f9c1a72:3  tool_result[Bash]  src/checkout.py:41:    token = request.cookies["juniper-session"] KeyError: 'juniper-session'
> 11-10 15:03:05  -  3f9c1a72:4  assistant  …juniper 4.2 renamed the cookie from juniper-session to jn_sess, so checkout.py:41 raises [KeyError].
```

Read a full session in chronological order (`--talk` for `user`/`assistant` only, `--full` to disable the 400-character line cap):

```bash
$ ctxgrep session 7be40d15 --full
```

## Commands

| Command | What it does |
|---|---|
| `ctxgrep index [--cwd DIR] [PATH...]` | Incrementally index new lines from default sources or specific transcript files/folders. |
| `ctxgrep <words>` | Full-text search (`a b` needs both; `"exact phrase"`, `juni*`, `a OR b`, `a NOT b`, `NEAR(a b, 10)`). |
| `ctxgrep -E '<regex>'` | Regex search across span text (combine with `-i`, `--since`, or `--cwd` to narrow). |
| `ctxgrep -C <N> <words>` | Show `N` turns before and after each hit in the same session. |
| `ctxgrep -l <words>` / `-c <words>` | List matching sessions / count matching turns. |
| `ctxgrep --since 3d --role user <words>` | Filter by time (`30m`, `2h`, `3d`, `yesterday`, `2026-11-18 15:30`), `--role` (`user`, `assistant`, `thinking`, `tool_use`, `tool_result`, `system`), `--tool`, `--cwd`, `--agent`, `--session`. |
| `ctxgrep session <id\|agent>` | Read one session in order (`--talk`, `--full`, `--from N --to M`). |
| `ctxgrep last [agent]` | Read the previous session's `--talk` for the current or named agent. |
| `ctxgrep sql "select ..."` | Run read-only SQL over `sessions` and `spans` (TSV output). |
| `ctxgrep rebuild` | Drop the SQLite store and rebuild it from the raw transcripts. |
| `ctxgrep doctor` | Check binary/FTS5, sources, writable store, and span count (exits 1 on failure). |

Exit codes: `0` on match, `1` when nothing matched, `2` on usage or runtime error.

### Environment variables

- `CTXGREP_DB`: Override the SQLite store path (default: `~/.local/share/ctxgrep/ctxgrep.db`).
- `CTXGREP_SRC`: Colon-separated transcript root directories (default: `~/.claude/projects:~/.gemini/antigravity/brain:~/.gemini/antigravity-cli/brain:~/.gemini/antigravity-ide/brain`).

## Build & Install

Requires Rust (`cargo`) and a C compiler (`cc`) to compile the bundled SQLite with FTS5:

```bash
cargo install --path . --locked
ctxgrep index
ctxgrep doctor
```

See [INSTALL.md](INSTALL.md) for a step-by-step setup guide.

## Plugin Install (Multi-Harness)

This repository is a root-level plugin bundle sharing one skill ([`skills/ctxgrep/SKILL.md`](skills/ctxgrep/SKILL.md)) and one auto-indexing `Stop` hook ([`hooks/index-turn.sh`](hooks/index-turn.sh)) across harnesses:

- **Antigravity** (`plugin.json` + `hooks.json`):
  ```bash
  mkdir -p ~/.gemini/config/plugins
  ln -sfn "$(pwd)" ~/.gemini/config/plugins/ctxgrep
  ```
- **Claude Code** (`.claude-plugin/plugin.json` + `hooks/hooks.json`):
  ```bash
  claude --plugin-dir "$(pwd)"
  ```
- **Other Agent Skills harnesses** (Codex, Cursor, OpenCode, etc.): copy or symlink `skills/ctxgrep/` into your harness's skills directory.

The shared `Stop` hook inspects `.transcriptPath` (Antigravity) or `.transcript_path` (Claude Code) and incrementally runs `ctxgrep index --cwd "$cwd" "$transcript"` after each turn.

## Limits

- The initial `ctxgrep index` reads your entire transcript history and can take several minutes on multi-gigabyte archives; later runs resume from saved byte offsets and only read appended lines.
- Each indexed span is truncated at 100,000 bytes (`bytes` retains the original byte length).
- Reasoning/thinking blocks are indexed under `--role thinking` for both Claude Code and Antigravity.
- Built and tested on Linux. `ctxgrep last` inspects `/proc/<pid>/stat` and `~/.claude/sessions/<pid>.json` on Linux.

MIT licensed — see [LICENSE](LICENSE).
