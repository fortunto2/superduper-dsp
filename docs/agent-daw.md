# SuperDuper Studio

Studio opens an agent's arrangement as a local player. Listen, switch takes at the current sample, and check which tracks compete. Edits to the balance last for the life of the window. Recording and region editing stay in REAPER.

![Studio during the answer in demo take B](agent-daw.png)

## Try the demo

Build from the repository root. The examples below use Cargo's default target directory.

```sh
cargo build --release -p sdsp-studio -j4
target/release/sdsp-studio examples/agent-daw
target/release/sdsp-studio inspect examples/agent-daw --at 4.12 --take B
target/release/sdsp-studio shot examples/agent-daw studio.png --at 4.12 --take B
```

Space toggles playback. Click or drag in the overview or lanes to seek. Loop repeats the take. Double-click a fader to reset its trim. Mute overrides solo. Switch takes with A–F and enable LUFS Match to compare against the first loaded render, with correction limited to ±18 dB. Trims and solos belong to each take. Lower OUT before comparing loud material. The theme button uses the shared plugin theme preference.

The header shows whole-render integrated loudness and true peak. The master panel measures playback after OUT, restarting on seek or take change. The playhead follows frames sent to the device. The overview shows the original render. The MIDI monitor shows the written keys at the playhead.

## Write a session

Pass a restem directory with `mix.toml`, or a single sdsp-chain TOML with `[[track]]` entries. A direct file opens as A. For variants use `takeA/mix.toml` through `takeF/mix.toml` or `takeA.toml` through `takeF.toml`. A root `mix.toml` takes priority for A. Use a common sample rate and aligned starts. A stereo f32 device supporting that rate is required for playback.

Studio renders instruments and processes WAV inputs in memory through sdsp-chain. Input and sidechain files resolve relative to each TOML. It ignores `out` and leaves the session files untouched. All takes load before playback. Allow about eight bytes per stereo frame per stem plus the mixes and temporary rendering buffers.

Track effects, ducking, gain automation and pan are printed into the stems. A session with master stages plays the exact mastered mix at the written balance. Changing a track trim, mute or solo switches to **Pre-master audition**. Restoring the original settings restores the master. To judge changed limiter or sidechain behavior, write a new take and reopen.

Optional `grid.json` and `notes.md` or `notes.txt` live beside the TOML or in the parent session folder. The grid accepts restem downbeats in seconds, section IDs and start times, and a key string or tonic/mode pair. Without downbeats Studio infers 4/4 from beat0 and BPM, defaulting to 120 BPM.

```json
{"bpm":120,"beat0":0,"key":"D minor","sections":[{"id":"Call","t0":0},{"id":"Answer","t0":4}]}
```

The [demo](../examples/agent-daw) includes two 48 kHz PCM16 stems. To regenerate, run sdsp-chain on Pulse.toml and Glass.toml from that directory and convert each float WAV to PCM16. The other three instruments render on open.

## Drive a live window

Configure a local stdio MCP client to launch Studio with an absolute session path and `--mcp`. The process opens the window and serves the same deck through rmcp, following sdsp-bus. No network listener is needed.

```json
{
  "mcpServers": {
    "studio": {
      "command": "/absolute/path/to/sdsp-studio",
      "args": ["/absolute/path/to/examples/agent-daw", "--mcp"]
    }
  }
}
```

Call `studio_read` with `{}` for take letters, position, notes, track names, peaks, trims, render and live loudness, true peak and masking. Then call `studio_control` with any subset of these fields.

```json
{"take":"B","track":"Signal","solo":true,"mute":false,"trim_db":-2,"matched":true,"volume_db":-6,"seek_seconds":4.12,"looping":true,"playing":true}
```

Track names must be exact and unique in the selected take. Gains range from −60 to +12 dB. Read again after playback advances. Masking is an instantaneous mixmap estimate from the latest 4096 samples in the 32 logarithmic bus bands spanning 20 Hz to 20 kHz. Pause holds the last meter readings.

For automation without a display or device, `inspect` advances the same mixer from zero to the requested time and prints one JSON snapshot. `shot` does the same and paints the window via egui_kittest at 1440 × 900. It needs a wgpu adapter.
