# OpenSoundtrack: what is next (written 2026-12-21)

State on 2026-12-21: the crate is the package `opensoundtrack` (library
`soundtrack`, binaries `soundtrack` and `soundtrack-restem`), publish-ready,
not published. The format is `crates/soundtrack/SPEC.md` (OpenSoundtrack 0.1)
with `schema/opensoundtrack.json`, checked against every shipped example by
`tests/schema.rs`.

**Metric this plan works toward:** people outside this repository who use the
format or the tool. Measured as crates.io downloads of `opensoundtrack` and
GitHub stars/issues that mention it, read 30 days after publishing. Inside:
films cut on a soundtrack plan (Life2Film, Studio), counted from Studio's
project folders. No baseline yet: the first reading is the day of publishing.

## 0. Publish (needs Rustam's word: irreversible)

One command, from the repository root on main:

```bash
CARGO_TARGET_DIR=~/.cargo-target cargo publish -p opensoundtrack
```

Checked 2026-12-21: `cargo publish -p opensoundtrack --dry-run` passes on a
clean tree (71 files, 820 KiB, 211 KiB compressed); `soundtrack`,
`opensoundtrack` and `open-soundtrack` were all free on crates.io. A
published version can be yanked but never deleted, and the name stays taken.

Known limit of the published crate: `soundtrack render` and
`soundtrack-restem` call the `sdsp-chain` binary, which is not on crates.io.
Without it they fail with a clear error; everything else (realise, plan,
fit-music, fit-cuts, MIDI, OTIO, REAPER) works alone. Step 2 removes the
limit.

## 1. Own repository or not (Rustam decides)

| | stay in superduper-dsp | own repo `opensoundtrack` |
|---|---|---|
| for | one `cargo test` covers the crate and the plugins it renders with; render changes and style changes land in one commit; no second CI, no sync | the format gets its own issues, stars and releases; readers do not wade through 37 plugins; a spec repo is what other tools link to |
| against | the format looks like a plugin side project; crates.io `repository` points at a DSP repo | render tests need sdsp-chain from the other repo (git dependency or a binary download in CI); two places to change when a style needs a plugin fix |
| cost | none | about 1 day: `git filter-repo` keeping history, CI, cross-repo render test |

Recommendation: stay until step 2 lands. The crate's only tie to this repo is
the render path; once `sdsp-render` is a library on crates.io, the move costs
a day and loses nothing. Moving earlier means the render tests run against a
binary from another repo. Probability that a split before step 2 needs
undoing or a workaround in its first month: about 0.6 (lesson from
`tools/sdsp-score`, whose parity fixtures had to be written from both sides).

## 2. Render core in pure Rust (wasm and iOS)

Decided 2026-12-07 in `docs/soundtrack-engine.md`; this is its order, unchanged.

1. `synth-core::engine` trait (params, presets, set, note, process, latency).
2. Move the engines of wave, pad, drum, kubyz, piano, then reverb, delay,
   filter, saturator, compressor, limiter, space behind it. Gate per plugin:
   null test against the render from before the move, residual under −90 dBFS.
3. `sdsp-render` library with a cargo feature per engine; sdsp-chain becomes
   a CLI over it.
4. `soundtrack render` calls it in process: `render(arrangement, style, seed)
   -> PCM` is the uniffi and wasm surface.

Cost: about a week of agent time for step 1-3 on the first style (Life2Film's).
Risk: piano needs a sample source that is not the filesystem.

## 3. More styles from real tracks

- `style-from-snapshot` exists: a REAPER snapshot of a finished mix becomes a
  style. Next: run it on three reference tracks Rustam picks, and keep a style
  only if `sdsp-chain check` puts its render within 2 LU and 3 dB per band of
  the reference.
- Fix `piano-warm` in the style, not in post: L/R correlation measured
  0.03-0.12 on nine carols (2026-12-20 capture); mono the low end and narrow
  the room reverb until correlation is above 0.5.
- `sketch` is 4/4 only; a waltz groove (3/4) unlocks the carols that wait.

## 4. Format 0.2

- Schemas for `arrangement`, `grid` and `plan` (today defined by the Rust
  types), checked by `tests/schema.rs` against a realised example of each.
- The shared library (`lib:soundtrack/{themes,templates}/…`, added 2026-12-21
  from the 2026-12-15 Studio session's WIP) described in SPEC.md once Studio
  and soundtrack agree on its layout.

## Small, no decision needed

- The workspace `repository` in the root `Cargo.toml` points at
  `github.com/superduperai/superduper-dsp`; the repository is
  `github.com/fortunto2/superduper-dsp`.
- `cargo publish` warns that tests are not packaged (on purpose: fixtures are
  244 KiB and parity tests need `tools/sdsp-score`).
