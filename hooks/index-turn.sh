#!/usr/bin/env bash
set -uo pipefail

input=$(cat)
transcript=$(jq -r '.transcriptPath // .transcript_path // empty' <<<"$input" 2>/dev/null)
cwd=$(jq -r '.cwd // empty' <<<"$input" 2>/dev/null)

if [ -n "$transcript" ]; then
  if [[ "$transcript" == */transcript.jsonl ]]; then
    full="${transcript%/transcript.jsonl}/transcript_full.jsonl"
    [ -f "$full" ] && transcript="$full"
  fi

  if [ -f "$transcript" ]; then
    self_dir=$(cd -- "$(dirname -- "$(readlink -f -- "$0")")" && pwd)
    bin=""
    for candidate in \
      "$(command -v ctxgrep 2>/dev/null || true)" \
      "$HOME/.local/bin/ctxgrep" \
      "$HOME/.cargo/bin/ctxgrep" \
      "${PLUGIN_ROOT:-$self_dir/..}/target/release/ctxgrep" \
      "${CLAUDE_PLUGIN_ROOT:-$self_dir/..}/target/release/ctxgrep" \
      "$self_dir/../target/release/ctxgrep"; do
      if [ -n "$candidate" ] && [ -x "$candidate" ] && "$candidate" --help 2>/dev/null | grep -q "Antigravity"; then
        bin="$candidate"
        break
      fi
    done

    if [ -n "$bin" ]; then
      if [ -n "$cwd" ]; then
        "$bin" index --cwd "$cwd" "$transcript" >/dev/null 2>&1 || true
      else
        "$bin" index "$transcript" >/dev/null 2>&1 || true
      fi
    fi
  fi
fi

printf '{}\n'
exit 0
