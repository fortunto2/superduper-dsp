#!/usr/bin/env bash
# Install SuperDuper DSP for the current user: CLAP into ~/.clap, VST3 into ~/.vst3.
# The VST3 wrappers load the matching .clap at runtime, so CLAP is always installed.
#   ./install.sh            CLAP + VST3
#   ./install.sh --clap     CLAP only
#   ./install.sh --uninstall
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

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -rf "$clap_dir"/SuperDuper*.clap "$vst3_dir"/SuperDuper*.vst3
    echo "Removed SuperDuper plugins from $clap_dir and $vst3_dir"
    exit 0
fi

mkdir -p "$clap_dir"
cp -f "$here"/clap/*.clap "$clap_dir"/
echo "CLAP: $(ls "$here"/clap/*.clap | wc -l) plugins -> $clap_dir"

if [[ "${1:-}" != "--clap" && -d "$here/vst3" ]]; then
    mkdir -p "$vst3_dir"
    for v in "$here"/vst3/*.vst3; do
        rm -rf "${vst3_dir:?}/$(basename "$v")"
        cp -R "$v" "$vst3_dir"/
    done
    echo "VST3: $(ls -d "$here"/vst3/*.vst3 | wc -l) plugins -> $vst3_dir"
fi
echo "Done. Rescan plugins in your DAW."
