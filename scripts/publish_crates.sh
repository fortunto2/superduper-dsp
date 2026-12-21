#!/usr/bin/env bash
# Publish the library crates to crates.io, bottom-up, only the ones whose version is not there yet.
#
#   scripts/publish_crates.sh plan      # which crates have a version crates.io does not have
#   scripts/publish_crates.sh verify    # cargo publish --dry-run of those, together (no token needed)
#   scripts/publish_crates.sh publish   # publish them (uses cargo's token: `cargo login` or CARGO_REGISTRY_TOKEN)
#
# The release workflow (.github/workflows/release.yml, job publish-crates) runs `verify` and then
# `publish --no-verify` with a trusted-publishing token. A crate that is not on crates.io at all
# cannot be published by trusted publishing; in CI (`--ci`) `verify` stops and names it, and its
# first version is published once by hand with `scripts/publish_crates.sh publish`.
#
# To release a crate: bump `version` in its Cargo.toml (and the `version` of every path dependency
# on it in the crates below), tag, push. Unchanged crates are skipped.
#
# Rustam, 2026-12-21: the publishable set. Plugin crates (cdylib for DAWs), tools and the
# deprecated IPC crates are not here; see CLAUDE.md "Cutting a release".
set -euo pipefail

# Dependency order: a crate comes after everything it depends on.
CRATES=(
  superduper-dsp-core
  superduper-loudness
  superduper-restore
  superduper-dsp-sdk-macros
  superduper-dsp-sdk
  superduper-dsp-sdk-build
  superduper-synth-core
  superduper-transcribe
  opensoundtrack
)

cmd="${1:-plan}"; shift || true
ci=0; extra=()
for a in "$@"; do
  case "$a" in
    --ci) ci=1 ;;
    *) extra+=("$a") ;;
  esac
done

cd "$(dirname "$0")/.."

# name -> local version, from the manifests (one fact, one place).
versions=$(cargo metadata --no-deps --format-version 1 | python3 -c '
import json, sys
for p in json.load(sys.stdin)["packages"]:
    print(p["name"], p["version"])')

local_version() { awk -v n="$1" '$1 == n { print $2 }' <<<"$versions"; }

# crates.io sparse index path for a crate name.
index_url() {
  local n="$1" l=${#1}
  case $l in
    1) echo "https://index.crates.io/1/$n" ;;
    2) echo "https://index.crates.io/2/$n" ;;
    3) echo "https://index.crates.io/3/${n:0:1}/$n" ;;
    *) echo "https://index.crates.io/${n:0:2}/${n:2:2}/$n" ;;
  esac
}

pending=(); new=()
for c in "${CRATES[@]}"; do
  v=$(local_version "$c")
  [ -n "$v" ] || { echo "error: $c is not a workspace package" >&2; exit 1; }
  body=$(curl -fsS -A "superduper-dsp-release" "$(index_url "$c")" 2>/dev/null || true)
  if [ -z "$body" ]; then
    echo "$c $v: new crate"
    pending+=("$c"); new+=("$c")
  elif python3 -c 'import json,sys; v=sys.argv[1]; sys.exit(0 if any(json.loads(l)["vers"]==v for l in sys.stdin if l.strip()) else 1)' "$v" <<<"$body"; then
    echo "$c $v: on crates.io, skip"
  else
    echo "$c $v: to publish"
    pending+=("$c")
  fi
done

if [ -n "${GITHUB_OUTPUT:-}" ]; then
  echo "pending=${pending[*]:-}" >> "$GITHUB_OUTPUT"
fi

if [ ${#pending[@]} -eq 0 ]; then
  echo "Nothing to publish."
  exit 0
fi

pkgs=()
for c in "${pending[@]}"; do pkgs+=(-p "$c"); done

case "$cmd" in
  plan) ;;
  verify)
    if [ $ci -eq 1 ] && [ ${#new[@]} -gt 0 ]; then
      echo "::error::not on crates.io yet, publish the first version by hand (scripts/publish_crates.sh publish) and add a trusted publisher: ${new[*]}"
      exit 1
    fi
    # Several -p at once: cargo verifies each against the others' packaged sources, so a
    # dependent's check does not wait for its dependency to reach crates.io.
    cargo publish --dry-run "${pkgs[@]}" ${extra[@]+"${extra[@]}"}
    ;;
  publish)
    # cargo orders the packages by dependency and waits for each to appear in the index.
    # crates.io limits how many NEW crates one account creates in a burst; on HTTP 429 wait the
    # time it names and run this again: what is already up is skipped.
    cargo publish "${pkgs[@]}" ${extra[@]+"${extra[@]}"}
    ;;
  *) echo "usage: $0 plan|verify|publish [--ci] [cargo flags]" >&2; exit 2 ;;
esac
