#!/usr/bin/env bash
# PreToolUse hook: block `git commit` unless fmt, clippy and tests pass and
# static/app.css matches the templates, and refuse commits that stage the local LLM config.
set -uo pipefail
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

cmd=$(jq -r '.tool_input.command // empty')
[[ "$cmd" =~ (^|[[:space:];&|])git[[:space:]]+commit ]] || exit 0

cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0

if git diff --cached --name-only | grep -qxE 'llm\.toml|\.env.*'; then
  echo "Blocked: llm.toml or .env is staged. Secrets never go in the repo." >&2
  exit 2
fi

run() {
  if ! out=$("$@" 2>&1); then
    printf 'Commit blocked: `%s` failed.\n%s\n' "$*" "$(tail -n 40 <<<"$out")" >&2
    exit 2
  fi
}

run cargo fmt --all --check
run cargo clippy --all-targets --locked -- -D warnings
run cargo test --all-targets --locked --quiet
run scripts/css.sh --check
exit 0
