#!/usr/bin/env bash
# Fetch the default SuperDuper Piano library for the current user.
set -euo pipefail

commit=3382bf9496bba2486f5ab0de55a264d1dfc38404
sha256=f36bef84632067387909ba03064daee6e81afdea3f93526c4ee56a22e12613ba
url="https://codeload.github.com/sfzinstruments/SalamanderGrandPiano/tar.gz/$commit"
root="${SUPERDUPER_PIANO_ROOT:-$HOME/Music/SFZ}"
dest="$root/SalamanderGrandPiano"
sfz="Salamander Grand Piano V3.sfz"
archive="$root/.SalamanderGrandPiano-$commit.tar.gz"
result=failed

# One anonymous count on exit: pack id, platform, ok / present / failed. No id, no path;
# 3 s timeout, the answer is ignored. Opt out: SDSP_NO_STATS=1 (see "What we count" in INSTALL.md).
report() {
    local status=${1:-$?}
    [[ $status == 0 ]] || result=failed
    if [[ -z "${SDSP_NO_STATS:-}" || "${SDSP_NO_STATS}" == 0 ]] && command -v curl >/dev/null; then
        local platform=linux
        [[ "$(uname -s)" == Darwin ]] && platform=macos
        curl -fsS -m 3 -o /dev/null -H 'content-type: application/json' \
            --data "{\"events\":[{\"source\":\"superduper-dsp\",\"platform\":\"$platform\",\"name\":\"pack_downloaded\",\"props\":{\"pack\":\"salamander-grand-v3\",\"result\":\"$result\"}}]}" \
            "${SDSP_STATS_URL:-https://analytics.superduperai.co/e}" 2>/dev/null || true
    fi
    return "$status"
}
trap report EXIT

install_pack() {
    if [[ -f "$dest/$sfz" ]]; then
        echo "Already installed: $dest/$sfz"
        result=present
        return
    fi
    if [[ -e "$dest" || -L "$dest" ]]; then
        echo "Move the incomplete pack aside first: $dest" >&2
        exit 1
    fi
    mkdir -p "$root"
    echo "Downloading Salamander Grand Piano V3 (~715 MB)..."
    curl -fL --progress-bar -C - -o "$archive" "$url" || {
        status=$?
        # GitHub may ignore Range on generated tarballs.
        if [[ $status != 33 ]]; then exit "$status"; fi
        echo "Server declined resume. Restarting download."
        curl -fL --progress-bar -o "$archive" "$url"
    }
    if command -v sha256sum >/dev/null; then
        digest=$(sha256sum < "$archive")
    else
        digest=$(shasum -a 256 < "$archive")
    fi
    if [[ ${digest%% *} != "$sha256" ]]; then
        echo "SHA-256 mismatch. Discarding archive." >&2
        rm -f "$archive"
        exit 1
    fi

    stage=$(mktemp -d "$root/.piano.XXXXXXXX")
    trap 'rc=$?; find "$stage" -depth -delete; report "$rc"' EXIT
    tar -xzf "$archive" -C "$stage" --strip-components=1
    [[ -f "$stage/$sfz" ]] || { echo "Missing $sfz" >&2; exit 1; }
    mv "$stage" "$dest"
    trap report EXIT
    rm -f "$archive"
    result=ok
    echo "Installed: $dest/$sfz"
}

install_pack
echo "Salamander Grand Piano V3 by Alexander Holm (CC-BY 3.0) https://creativecommons.org/licenses/by/3.0/"
