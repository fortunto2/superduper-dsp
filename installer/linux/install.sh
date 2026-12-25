#!/usr/bin/env bash
# Install SuperDuper DSP for the current user: CLAP into ~/.clap, VST3 into ~/.vst3.
# The VST3 wrappers load the matching .clap at runtime, so CLAP is always installed.
#   ./install.sh            CLAP + VST3
#   ./install.sh --clap     CLAP only
#   ./install.sh --uninstall
#   ./install.sh --no-stats   (or SDSP_NO_STATS=1) send nothing, see "What we count" in INSTALL.md
# Without the unpacked release next to it (run as
#   curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/installer/linux/install.sh | bash
# ) it downloads the latest Linux release into a temp folder and installs from there.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" 2>/dev/null; pwd)"
clap_dir="${CLAP_DIR:-$HOME/.clap}"
vst3_dir="${VST3_DIR:-$HOME/.vst3}"

if [[ "${1:-}" != "--uninstall" && ! -d "$here/clap" ]]; then
    url="https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-linux-x64.tar.gz"
    tmp="$(mktemp -d)"
    trap 'rm -rf "${tmp:?}"' EXIT
    echo "Downloading $url"
    curl -fL --progress-bar "$url" | tar xz -C "$tmp"
    bash "$tmp"/SuperDuperDSP-*-linux-x64/install.sh "$@"
    exit 0
fi

piano=ask
clap_only=false
uninstall=false
for arg in "$@"; do
    case "$arg" in
        --piano) piano=yes ;;
        --no-piano) piano=no ;;
        --clap) clap_only=true ;;
        --uninstall) uninstall=true ;;
        --no-stats) export SDSP_NO_STATS=1 ;;
        *) echo "Unknown option: $arg" >&2; exit 2 ;;
    esac
done

if "$uninstall"; then
    rm -rf "$clap_dir"/SuperDuper*.clap "$vst3_dir"/SuperDuper*.vst3
    echo "Removed SuperDuper plugins from $clap_dir and $vst3_dir"
    exit 0
fi

mkdir -p "$clap_dir"
# A new file, not new bytes in the old one: a running DAW has the old one mapped.
cp --remove-destination "$here"/clap/*.clap "$clap_dir"/
echo "CLAP: $(ls "$here"/clap/*.clap | wc -l) plugins -> $clap_dir"

if ! "$clap_only" && [[ -d "$here/vst3" ]]; then
    mkdir -p "$vst3_dir"
    for v in "$here"/vst3/*.vst3; do
        rm -rf "${vst3_dir:?}/$(basename "$v")"
        cp -R "$v" "$vst3_dir"/
    done
    echo "VST3: $(ls -d "$here"/vst3/*.vst3 | wc -l) plugins -> $vst3_dir"
fi
echo "Done. Rescan plugins in your DAW."

if [[ $piano == ask && -t 0 ]]; then
    if read -r -p "Download the Salamander piano samples (~715 MB)? [y/N] " answer &&
        [[ $answer =~ ^[Yy]([Ee][Ss])?$ ]]; then
        piano=yes
    fi
fi
if [[ $piano == yes ]]; then
    # install_completed below reports the piano choice; the downloader stays quiet.
    SDSP_NO_STATS=1 bash "$here/get-piano-pack.sh" || echo "Piano samples not downloaded; run get-piano-pack.sh later."
elif [[ $piano == ask && ! -t 0 ]]; then
    echo "To download Piano samples later:"
    echo "curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.sh | bash"
fi

# One anonymous count per install: platform, version, formats, piano yes/no. No id, no path,
# no hostname; 3 s timeout, the answer is ignored. Opt out: --no-stats or SDSP_NO_STATS=1.
if [[ -z "${SDSP_NO_STATS:-}" || "${SDSP_NO_STATS}" == 0 ]] && command -v curl >/dev/null; then
    version="$(basename "$here")"; version="${version#SuperDuperDSP-}"; version="${version%-linux-x64}"
    formats=clap; { ! "$clap_only" && [[ -d "$here/vst3" ]]; } && formats=clap+vst3
    taken=no; [[ $piano == yes ]] && taken=yes
    curl -fsS -m 3 -o /dev/null -H 'content-type: application/json' \
        --data "{\"events\":[{\"source\":\"superduper-dsp\",\"platform\":\"linux\",\"name\":\"install_completed\",\"version\":\"${version:0:32}\",\"props\":{\"formats\":\"$formats\",\"salamander_taken\":\"$taken\"}}]}" \
        "${SDSP_STATS_URL:-https://analytics.superduperai.co/e}" 2>/dev/null || true
    echo "Sent one anonymous install count (no id). Opt out next time: SDSP_NO_STATS=1"
fi
