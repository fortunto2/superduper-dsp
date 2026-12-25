# Installing SuperDuper DSP plugins

37 plugins (30 effects, 7 instruments); what each one does is in the
[README](README.md#the-plugins).

## One click

| Platform | Installer | What it installs |
|---|---|---|
| macOS (Apple Silicon) | [SuperDuperDSP-macos-arm64.pkg](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-macos-arm64.pkg) | CLAP, VST3, AU (choose in the installer) into `/Library/Audio/Plug-Ins/`, agent tools (MCP) |
| Windows x64 | [SuperDuperDSP-windows-x64-Setup.exe](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-windows-x64-Setup.exe) | CLAP + VST3 into `C:\Program Files\Common Files\`, agent tools (MCP) |
| Linux x64 | [SuperDuperDSP-linux-x64.tar.gz](https://github.com/fortunto2/superduper-dsp/releases/latest/download/SuperDuperDSP-linux-x64.tar.gz) | unpack, run `./install.sh`: CLAP into `~/.clap`, VST3 into `~/.vst3` (`--clap` for CLAP only, `--uninstall` to remove), agent tools (MCP; `--no-agent` to skip) |

The Windows and Linux installers carry the agent tools from the release after 0.21.2; the macOS one has them now.

From a terminal:

```bash
brew install --cask fortunto2/tap/superduper-dsp      # macOS: the same .pkg; brew uninstall removes it
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/installer/linux/install.sh | bash   # Linux: latest release; add `-s -- --clap` for CLAP only
```

Then rescan plugins in your DAW. The rest of this page is the manual route
(per-plugin zips) and troubleshooting.

### The system refuses to open the installer

Neither installer is signed yet, so a downloaded one is stopped once:

- **macOS**: open the `.pkg` and close the warning. Then go to System Settings →
  Privacy & Security, scroll down to the message about the file and press **Open Anyway**.
- **Windows**: in "Windows protected your PC" press **More info**, then **Run anyway**.

The macOS plugins are Apple Silicon only. The `.pkg` opens on an Intel Mac too, but
what it installs there does not load.

**If you once installed by hand into `~/Library`**, remove those copies before you run the
`.pkg` (first block under [Uninstall](#uninstall)). It installs into `/Library`, and the
VST3 and AU wrappers look for their CLAP in `~/Library` first: they would keep playing the
old version.

## Piano samples

Samples are not bundled. One command fetches [Salamander Grand V3](https://github.com/sfzinstruments/SalamanderGrandPiano)
by Alexander Holm ([CC-BY 3.0](https://creativecommons.org/licenses/by/3.0/), ~715 MB).

**macOS and Linux**

```bash
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.sh | bash
```

**Windows PowerShell**

```powershell
irm https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/scripts/get-piano-pack.ps1 | iex
```

In an open Piano instance, click **Rescan** and select **Salamander Grand Piano V3**.

The macOS and Windows installers also offer an unchecked **Piano samples**
option. Linux asks on interactive installs. Use `--piano` to download or
`--no-piano` to skip. Piped installs skip by default.

The scripts install into `~/Music/SFZ/SalamanderGrandPiano` (under
`%USERPROFILE%` on Windows). To change the library folder, set
`SUPERDUPER_PIANO_ROOT` for both the downloader and your DAW.
Rerun the command after an interruption to resume where supported.

## What we count

No plugin connects on its own. Only **Download** or **Refresh list** in **Get piano**,
NAM's **Download**, and **Check for updates** can connect when clicked. An explicit
Piano download request over the agent mailbox also counts as a click. Plugins send no analytics.

The installers, the command-line piano-sample downloaders and
`sdsp-bus setup` each send one anonymous request to our own counter
([superduper-analytics](https://github.com/fortunto2/superduper-analytics)), so we know how many
people install and which parts they use:

| Sent by | Event | What it carries |
|---|---|---|
| macOS `.pkg`, Windows `Setup.exe`, Linux `install.sh` | `install_completed` | OS, version, chosen formats (CLAP/VST3/AU), piano samples yes/no, agent tools yes/no |
| `get-piano-pack.sh` / `.ps1` | `pack_downloaded` | OS, pack name, ok / already present / failed |
| `sdsp-bus setup` | `mcp_registered` | OS, version, which agent apps got the MCP server (e.g. `cursor,codex`) |

We send no id of any kind, no name, no path, no machine name, and nothing is stored on your
computer to recognise you later. The server notes the country and, as for every visitor to our
sites, a salted hash of IP and user agent that changes at midnight UTC; the IP itself is not kept.
The request has a 3 s timeout and its answer is ignored, so offline installs work the same.

**Opting out:** untick "Send an anonymous install count" in the macOS or Windows installer
(silent Windows install: `/MERGETASKS="!stats"`), or set `SDSP_NO_STATS=1` for any script
(`SDSP_NO_STATS=1 ./install.sh`, or `./install.sh --no-stats`). With it set, nothing is sent.

## Plugin formats

- **CLAP** — native for REAPER 7+, Bitwig 4.3+, Studio One 6.5+, FL Studio 21+, MultitrackStudio. Ships for macOS arm64, Windows x64 and Linux x64.
- **VST3** (macOS, Windows, Linux) — for Ableton Live, Cubase, FL Studio, Studio One, DaVinci Resolve.
- **Audio Unit v2** (macOS only) — for Logic Pro, GarageBand, MainStage and any AU host.

VST3 and AU wrappers dynamically load the matching `.clap` from
`~/Library/Audio/Plug-Ins/CLAP/`. **You must install the CLAP zip
alongside the VST3/AU zip** — the wrappers are pure CLAP loaders, not
copies of the DSP.

Each plugin's display name includes a build number tag like
`SuperDuper Reverb [b75109]`. That confirms which build is loaded
without digging through plugin info.

---

## macOS (Apple Silicon)

> ⚠️ Intel Macs are not supported yet. Apple Silicon (M1/M2/M3/M4) only.
> macOS 12.0 (Monterey) or newer.

### 1. Download

From the latest [GitHub release](https://github.com/fortunto2/superduper-dsp/releases)
grab whatever formats you want:

- `superduper-dsp-<version>-macos-arm64.zip` — all CLAP plugins (**always download this one**)
- `superduper-dsp-<version>-macos-arm64-vst3.zip` — all VST3 wrappers (optional)
- `superduper-dsp-<version>-macos-arm64-au.zip` — all Audio Unit wrappers (optional)

Or grab individual plugins (e.g. `SuperDuperReverb-<version>-macos-arm64-vst3.zip`)
if you only want a subset.

### 2. Unzip and install

Unzip each archive and drag the bundles into the matching system
folders. Create directories if they don't exist:

```bash
# Moves the unzipped bundles, replacing an older copy of the same plugin.
# The old copy goes only after the new one is in place next to it.
put() {
  mkdir -p "$2"
  find . -maxdepth 1 -name "SuperDuper*.$1" | while read -r b; do
    b="$2/${b#./}"
    rm -rf "$b.new"
    mv "${b##*/}" "$b.new" && rm -rf "$b" && mv "$b.new" "$b"
  done
}

put clap      ~/Library/Audio/Plug-Ins/CLAP         # required for all formats
put vst3      ~/Library/Audio/Plug-Ins/VST3         # optional
put component ~/Library/Audio/Plug-Ins/Components   # optional, Audio Unit
```

For an all-users install drag the bundles into `/Library/Audio/Plug-Ins/...`
in Finder instead; it asks for an administrator password.

### 3. Bypass Gatekeeper quarantine

The bundles aren't notarised yet, so on first download macOS treats
them as "downloaded from the internet" and refuses to load them.
Strip the quarantine attribute in one shot:

```bash
xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/CLAP/SuperDuper*.clap
xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/VST3/SuperDuper*.vst3 2>/dev/null
xattr -dr com.apple.quarantine ~/Library/Audio/Plug-Ins/Components/SuperDuper*.component 2>/dev/null
```

(The `2>/dev/null` silences errors when a folder is empty because
you didn't install that format.)

### 4. Rescan in your DAW

- **REAPER**: Options → Preferences → Plug-ins → CLAP → **Clear cache and re-scan**.
  Same flow under VST3 if you installed those.
- **Bitwig Studio**: Settings → Locations → Plug-in Locations → **Rescan**.
- **Studio One**: Studio One → Options → Locations → VST Plug-ins → **Reset Blocklist** + **Locations** rescan.
- **Logic Pro / GarageBand**: launches the AU validator on next start —
  may take 30-60 s. Reopen the project.
- **DaVinci Resolve / Fusion**: Preferences → Audio → Plugin Path
  Rescan. If the plugin is rejected, see the Troubleshooting section.
- **Ableton Live 11+**: Preferences → Plug-ins → Use VST3 plug-in system folders → toggle ON, then **Rescan**.

### 5. Verify

The plugins should appear in the FX / instrument browser. Drop one
on a track:

- Effects (Reverb, Delay, Comp, …) — pass audio through, hear the effect.
- Instruments (Pad, Wave, Kubyz, Ambient) — Wave/Kubyz/Pad respond to MIDI; Ambient generates autonomously.
- Spectrum — pass-through analyser; the GUI shows live FFT.

If the wrapper format shows `[b…]` ID but produces silence, the most
common cause is that you forgot the CLAP zip — see step 2.

---

## Windows

> Easiest: the Setup.exe above installs CLAP and VST3. Manual route below;
> VST3 is in `superduper-dsp-<version>-windows-x64-vst3.zip` (copy the
> `.vst3` folders into `C:\Program Files\Common Files\VST3\`).

### 1. Download

`superduper-dsp-<version>-windows-x64.zip` from the
[releases page](https://github.com/fortunto2/superduper-dsp/releases).

### 2. Unzip and install

Unzip. Each `.clap` is a single file on Windows (not a directory).
Copy them into one of:

```
C:\Program Files\Common Files\CLAP\          (all users, needs admin)
%LOCALAPPDATA%\Programs\Common\CLAP\         (current user only)
```

### 3. Rescan

**REAPER**: Options → Preferences → Plug-ins → CLAP → **Clear cache and re-scan**.

---

## Linux

Use the one-line `curl … | bash` above, or the tarball: `tar xzf SuperDuperDSP-linux-x64.tar.gz && cd SuperDuperDSP-*-linux-x64 && ./install.sh`.
By hand: copy `clap/*.clap` into `~/.clap/` and `vst3/*.vst3` into `~/.vst3/`.
The VST3 wrappers load the matching `.clap`, so install both.

---

## Uninstall

```bash
# macOS, installed by hand
rm -rf ~/Library/Audio/Plug-Ins/CLAP/SuperDuper*.clap
rm -rf ~/Library/Audio/Plug-Ins/VST3/SuperDuper*.vst3
rm -rf ~/Library/Audio/Plug-Ins/Components/SuperDuper*.component

# macOS, installed with the .pkg
sudo rm -rf /Library/Audio/Plug-Ins/CLAP/SuperDuper*.clap
sudo rm -rf /Library/Audio/Plug-Ins/VST3/SuperDuper*.vst3
sudo rm -rf /Library/Audio/Plug-Ins/Components/SuperDuper*.component
# only if you took the agent tools: the MCP entries, then the two links the .pkg made
"/Library/Application Support/SuperDuperDSP/bin/sdsp-bus" setup --uninstall
sudo rm -f /usr/local/bin/sdsp-bus /usr/local/bin/sdsp-chain
# last: the agent tools themselves and the piano-sample downloader
sudo rm -rf "/Library/Application Support/SuperDuperDSP"

# Windows
del "C:\Program Files\Common Files\CLAP\SuperDuper*.clap"
rmdir /s "C:\Program Files\Common Files\VST3\SuperDuper*.vst3"   (or uninstall from Settings → Apps)

# Homebrew (macOS)
brew uninstall --cask superduper-dsp

# Linux
curl -fsSL https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/installer/linux/install.sh | bash -s -- --uninstall
```

Then rescan in your DAW.

---

## Troubleshooting

**Wrapper VST3/AU shows up in the host but plays silence.**
The wrapper couldn't find its CLAP. Install the CLAP zip into
`~/Library/Audio/Plug-Ins/CLAP/` and rescan.

**REAPER doesn't see the plugin after install.**
Plug-ins panel → CLAP (or VST3) → Clear cache + Re-scan. If still
missing, verify the path is in the search list — REAPER scans the OS
standard paths by default but the list is editable.

**macOS says "plugin is damaged and can't be opened".**
You missed step 3 — run the `xattr` commands above and rescan.

**Logic Pro rejects the AU during validation.**
Open Terminal and run `auval -v aufx <subtype> SDsp` (or `aumu`
for instruments). The output explains exactly which validation step
failed. Most common: missing CLAP companion — see the silence case
above.

**Plugin loads but no audio (CLAP).**
Confirm the host track has stereo I/O. For Ambient/Pad/Wave/Kubyz
also confirm there's a MIDI source feeding it (or for Ambient, just
that the playback head is moving).

**GUI window is blank / crashes on open.**
Check `~/.superduper-dsp/<plugin>.log` for the last messages —
each plugin writes its own log file. Tail before opening the UI:

```bash
tail -F ~/.superduper-dsp/reverb.log
```

**Bypass plugin shows the host's automation lane recording random values.**
That's the legacy CC → param mapping for synths (Pad/Wave/Kubyz).
Disable CC mapping in the DAW's MIDI routing or block specific CCs.
Bug reports welcome — we may switch this to opt-in.

**REAPER cache problems after rebuild.**
Preferences → Plug-ins → CLAP → **Clear cache and re-scan**. The
build-number tag in the plugin name (`[b…]`) tells you which build
is loaded — if it doesn't update, the cache is stale.
