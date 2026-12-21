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

## Round 2 · 2026-12-21

Reviewed b1cc2b6 against each original finding. Retained its audio and session policies.

| Finding | Code review and regression coverage |
| --- | --- |
| A1 | Preview validates the selected bank's inclusive time range, seeks to the start of the meter window and plays into the rounded frame. `shot_lands_on_at_with_live_meters` checks B at 36,000 frames, exact EOF and invalid times. |
| A2 | Equal sample rates preserve seconds. `mix_switch_and_realtime` checks the first B sample and cursor. `shorter_take_stops_even_when_looping` checks silence and stop at shorter EOF. |
| A3 | The public stem contract describes processed audio available for audition. `session_ranges_and_muted_stem` checks that a written mute preserves that audio and contributes silence. |
| A4 | Engine, snapshot and UI use the same master bypass rule. `snapshot_mirrors_engine_master_bypass` compares samples and flags for mute, trim, solo and reset. |
| A5 | Control resolves gains, bank, seek and unique track before any store. `invalid_control_is_atomic` checks rejected requests leave controls untouched. Separate atomic stores do not guarantee simultaneous observation across threads. |
| A6 | `session_ranges_and_muted_stem` covers gain, pan, automation and legal hold points. `grid_rejects_invalid_times` covers beat origin, downbeats and section bounds. |
| A7 | `grid_uses_actual_intervals_and_meter` checks unequal bar lengths and generated three-beat bars. One meter per take and uniform beats within each bar are documented. |
| A8 | `device_selects_rate_format_and_channels` covers format negotiation, unsupported rates and extra channels. Startup propagates device errors before opening the window. |

C is covered by these tests plus `mute_solo_gain_against_chain` (relative error power below 1e-6), and the LUFS and allocation checks in `mix_switch_and_realtime` (under 0.2 LU, zero allocations during playback and switching).

### Critic log

1. Ran `git diff | swarm second-opinion`. Swarm selected Codex but the in-process app server failed with EPERM. Written review found the missing-take hint assumed a directory session. A direct TOML opens only A. Changed the hint to explain opening a session folder and added a headless canvas and transport regression.
2. Retried the same command after that change. Same sandbox error. B1 uses the full central panel for both paths, avoiding the harness's content-sized frame. B2 identifies render and live output separately. B3 reads state after handling Space and names the action in the tooltip. B4 keeps unavailable buttons disabled and provides both accepted layouts. No serious issue found in source review.

### Verification and handoff

The sandbox exposed no wgpu adapter for the lead's shot command. Used a temporary CPU rasterizer on the same egui meshes for B at 4.12 s. Inspected the 1440 × 900 composition and verified every pixel on the last row and column had the dark background. The button read PAUSED, the render measured −13.6 dBTP and live output measured −14.3 dBTP. Removed temporary test code. GPU output and hardware playback remain unverified here.

Git refused a write probe in the linked worktree metadata directory (EPERM). No commit or push. Suggested milestone messages for `git commit --no-verify` follow.

```
Keep Studio shots consistent with the desktop transport

Share the full-window panel, distinguish render levels from live output,
show playback state and explain how to load missing takes. Correct the
guide's meter window and automation timing.

Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>
```

```
Catch uncovered Studio edges and stale playback labels without a GPU

Check full-frame paint coverage and Space toggling in the headless view.
Record the review and regression checks in the plan.

Co-Authored-By: GPT-6.3 Astra <noreply@openai.com>
```

Final checks passed with locked dependencies. Studio passed 13/13 tests. Chain passed 42/42 after building the CLI required by seven end-to-end tests. Studio fmt and Clippy (all targets, no dependencies, warnings denied) and git diff --check passed. Existing dependencies emit warnings.
