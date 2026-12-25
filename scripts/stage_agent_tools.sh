#!/usr/bin/env bash
# Build the agent tools and stage them for an installer: <dest>/bin/{sdsp-bus,sdsp-chain} and
# <dest>/skills/*. One script for macOS, Windows (Git Bash) and Linux, so no platform's
# download goes out without the MCP gateway (0.21.2 shipped it on macOS only).
#   scripts/stage_agent_tools.sh dist/agent
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
dest="${1:?usage: stage_agent_tools.sh <dest>}"
target="${CARGO_TARGET_DIR:-target}"
exe=""; [[ "${OS:-}" == Windows_NT ]] && exe=.exe

# Each tool built alone: a workspace build unifies features.
cargo build --release -p sdsp-bus
cargo build --release -p sdsp-chain
mkdir -p "$dest/bin"
cp "$target/release/sdsp-bus$exe" "$target/release/sdsp-chain$exe" "$dest/bin/"
for s in sdsp-mix superduper-song sdsp-chain audio-to-midi; do
    mkdir -p "$dest/skills/$s"
    cp -R "agent-skills/skills/$s/." "$dest/skills/$s/"
done

# Smoke: a fresh profile and no HOME, as a Windows installer starts it.
home="$(mktemp -d)"
mkdir "$home/.claude"
bin="$(cd "$dest/bin" && pwd)/sdsp-bus$exe"
profile="$home"; [[ -n "$exe" ]] && profile="$(cygpath -w "$home")"
gateway() { env -u HOME USERPROFILE="$profile" SDSP_NO_STATS=1 "$bin" setup "$@"; }
fail() { echo "stage_agent_tools: $1" >&2; exit 1; }
gateway
grep -q '"superduper-bus"' "$home/.claude.json" || fail "setup did not register the MCP server"
[[ -f "$home/.claude/skills/sdsp-mix/SKILL.md" ]] || fail "setup did not link the skills"
gateway --uninstall
grep -q '"superduper-bus"' "$home/.claude.json" && fail "uninstall left the MCP server"
[[ -e "$home/.claude/skills/sdsp-mix" ]] && fail "uninstall left a skill link"
[[ -f "$dest/skills/sdsp-mix/SKILL.md" ]] || fail "uninstall followed a link into the skills"
echo "agent tools staged in $dest"
