#!/usr/bin/env bash
# Builds static/app.css from styles/app.css with Tailwind's standalone CLI (no Node).
# The pinned CLI is downloaded into bin/ on first use and checked against the
# release's checksums.
#
#   scripts/css.sh            build once
#   scripts/css.sh --watch    rebuild as templates change
#   scripts/css.sh --check    fail if static/app.css is out of date (commit hook)
set -euo pipefail

version=v4.3.5
cd "$(dirname "$0")/.."

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) asset=tailwindcss-macos-arm64 ;;
  Darwin-x86_64) asset=tailwindcss-macos-x64 ;;
  Linux-x86_64) asset=tailwindcss-linux-x64 ;;
  Linux-aarch64 | Linux-arm64) asset=tailwindcss-linux-arm64 ;;
  *)
    echo "No Tailwind CLI for $(uname -s)-$(uname -m) in this script." >&2
    exit 1
    ;;
esac

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

cli=bin/tailwindcss-$version
if [ ! -x "$cli" ]; then
  echo "Downloading Tailwind CLI $version ($asset)…" >&2
  mkdir -p bin
  url=https://github.com/tailwindlabs/tailwindcss/releases/download/$version
  curl -sSfL "$url/$asset" -o "$cli.part"
  expected=$(curl -sSfL "$url/sha256sums.txt" | awk -v name="./$asset" '$2 == name { print $1 }')
  if [ -z "$expected" ] || [ "$expected" != "$(sha256 "$cli.part")" ]; then
    rm -f "$cli.part"
    echo "Checksum mismatch for $asset; not installed." >&2
    exit 1
  fi
  chmod +x "$cli.part"
  mv "$cli.part" "$cli"
fi

build() { "$cli" --input styles/app.css --minify "$@"; }

if [ "${1:-}" = --check ]; then
  fresh=$(mktemp)
  trap 'rm -f "$fresh"' EXIT
  build --output "$fresh" >/dev/null 2>&1
  if ! cmp -s "$fresh" static/app.css; then
    echo "static/app.css is out of date: run scripts/css.sh and stage it." >&2
    exit 1
  fi
else
  build --output static/app.css "$@"
fi
