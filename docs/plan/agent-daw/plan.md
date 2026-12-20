# SuperDuper Studio

Use eframe for a standalone native window with the same egui version as the plugin kit. Share its paint function with egui_kittest. Keep device I/O outside the session model.

1. Expose sdsp-chain renders in memory. Load restem grids and plain TOML with tracks, notes, chains and take discovery. Verify both forms.
2. Mix on the device clock with atomic controls. Verify null residual below -60 dB, take continuity, loudness within 0.2 LU and no callback allocations.
3. Build the window and deterministic shot path. Inspect both themes where an adapter exists.
4. Connect agents to live controls and telemetry. Exercise on demo and trailer, check in small stems, document usage and run release, tests and clippy.

Git metadata is outside writable roots. Each milestone below records its intended commit. Append this trailer to each commit:

    Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>

Swarm second-opinion failed to initialize its app server (Operation not permitted). Use acceptance self-review per milestone.

## 1 · Let agents audition the same render as sdsp-chain

Self-review found two boundary issues. Reused opt_spec path resolution for file-relative inputs and sidechains. Changed the instrument text parser to return an error instead of exiting the host. CLI release built and rendered both demo variants. The fixture includes two drum renders and their source TOMLs. Shared library retains the registry source path used by repo tools. Git staging failed creating index.lock outside the sandbox.

## 2 · Keep audition controls and metering on one sample clock

Three seam tests passed, including sdsp-test-kit allocation counting, independent check LUFS, and a muted solo group compared with a separate chain render. Self-review caught an exact-buffer loop boundary that would reset integrated history. Wrap the cursor at block end too. Native stereo f32 output requests the session rate. Preserve the exact master while the written balance holds, switch to pre-master stems for changed balances. Demo stems are 48 kHz rendered by the CLI and converted to PCM16 with SoX.

## 3 · Show what is sounding in one shared native and headless view

Self-review of a real egui_kittest frame caught a clipped arrangement caused by a zero-height column. Reserved the column height, matched meter and slider proportions and checked the new frame with five lanes and active MIDI. Native wgpu reported No adapter found. README uses the same egui mesh rendered with temporary CPU tooling. Shipping shot follows ui-gallery's wgpu path. Removed library progress output so an agent can use stdio safely and large sessions skip redundant analysis.

## 4 · Let agents hear and inspect the same take as the listener

Self-review found that the first two section names overlapped on the real restem grid. Keep marker times exact and advance label text past the previous name. The rmcp macro otherwise built its own router, so explicitly bind the stored router and verify a client handshake, control and read over a duplex transport. Clippy flagged stereo slice iteration. Use fixed-size pairs. Reuse chain levels for render readouts and consume track buffers after rendering to lower memory use. No plugin parameter tables changed.

- Demo totals 3,076,043 bytes. Independent CLI check of take B gave −22.5865 LUFS-I versus −22.6216 in Studio at eight seconds, a difference of 0.0351 LU.
- Opened the existing 125.2 s Kubiz bed from the trailer project's out/tmp/kubiz-bed. Release inspect saw 22 tracks and bar 5 beat 1 at 8.1 s, −13.35 LUFS-I and −1.08 dBTP for the complete render. Reviewed daylight via temporary CPU capture. No trailer media is included.
- Four Studio tests passed, including the mastered reference, pre-master mute, level matching, both loop boundaries and a real MCP exchange. The null tests require relative RMS error under −60 dB and the counting allocator checks both normal playback and a switch.
- GPU capture and audible device playback remain Mac checks. Run the guide's shot commands and listen on stereo hardware at 48 kHz for the demo and 44.1 kHz for the trailer.

## Commit handoff

Use the four milestone headings as subjects, omitting their numbers. The complete messages follow in order. Stage the shared renderer and session model first, then the audio engine and fixtures, the window, and finally agent access, tests and documentation. No push.

```
Let agents audition the same render as sdsp-chain

Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>
```

```
Keep audition controls and metering on one sample clock

Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>
```

```
Show what is sounding in one shared native and headless view

Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>
```

```
Let agents hear and inspect the same take as the listener

Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>
```

Final checks passed with four Cargo jobs and a private target directory. Ran `cargo build --release -p sdsp-studio`, `cargo test -p sdsp-studio`, `cargo clippy -p sdsp-studio --all-targets --no-deps -- -D warnings`, `cargo fmt --check -p sdsp-studio`, `git diff --check`, and release inspect for both sessions. Existing dependencies emit warnings. Removed the private target directory.
