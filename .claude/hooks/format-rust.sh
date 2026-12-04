#!/usr/bin/env bash
# PostToolUse hook: format a Rust file right after the agent edits it.
set -euo pipefail
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

file=$(jq -r '.tool_input.file_path // empty')
[[ "$file" == *.rs ]] || exit 0
[ -f "$file" ] || exit 0

rustfmt --edition 2024 "$file" >&2 || true
