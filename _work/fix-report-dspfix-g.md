> **Handoff (parked 2026-12-02)**
> State: 9/9 confirmed findings fixed on `fortunto2/dspfix-g`, rebased on origin/main, pushed; not merged.
> Green before rebase: audio2midi release (unit 13, e2e 1, quality 2), granular + nam debug (all, snapshots unchanged).
> Left: re-run the checks on the rebased branch, then fast-forward main. Follow-ups: synth-core granular feedback tanh/NaN guard; NAM resampler.
> Next: `CARGO_TARGET_DIR=$PWD/target cargo test --release -p superduper-audio2midi -p superduper-granular -p superduper-nam -j2 --no-fail-fast`

# Fix report — worktree dspfix-g (2026-12-02)

Scope: superduper-audio2midi, superduper-granular, superduper-stretch, superduper-nam.
Source: `_work/plugin-review-2026-12-02.json` (confirmed findings only; `minors_unverified`
were not in scope and are listed at the end).

## Fixed

| Crate | Sev | Finding | Fix | Test |
|---|---|---|---|---|
| audio2midi | major | Capture read the input after Thru overwrote it in place | `capture_then_thru`: push to the ring first, then apply the gain | `tests::in_place_thru_zero_still_captures_the_input` (aliased buffer, Thru 0) |
| audio2midi | major | Every loop wrap / jump / empty block / dropped block fired Auto analysis | `Edge::Stopped` (transport stop or capture off: the only Auto trigger) vs `Edge::Split`; an empty block is `Edge::None` and keeps the take open | `capture::tests::only_a_stop_reports_stopped` |
| audio2midi | major | Fixed 5 s ring + 20 ms poll lost audio in offline render and at 192 kHz | ring = `max(2^18, next_pow2(8 s · sr))`; the audio thread `unpark`s the worker (`park_timeout(20 ms)`) once the ring is half full | `ring_scales_with_sample_rate`, `a_filling_ring_wakes_the_worker` |
| audio2midi | minor | `retire_slot` overwrite could drop the last `Arc<NoteSet>` on the audio thread | `Retirer`: 4 fixed slots, flushed with `try_lock` within capacity; no new set is taken while all slots are full | `tests::retirer_never_drops_a_parked_set` |
| granular | major | Feedback loop gain > 1 at Spray 0 (coherent grains) ran away to Inf/NaN | `safe_feedback`: Feedback / √overlap before it reaches the cloud, so loop gain ≤ knob ≤ 0.95 for any Density × Size | `dsp_smoke::max_feedback_with_coherent_grains_stays_bounded` (Spray 0, Fb 0.95, 100 gr/s, 200 ms, 6 s) |
| nam | major | Model hot-swap freed the old model inside `process()` | `swap_pending_model`: old model → `retired_net` (try_lock) or waits in `held_net`; freed by the next `queue_model` on the GUI/main thread | `tests::model_swap_parks_the_old_model_instead_of_dropping_it` |
| nam | major | One NaN/Inf input latched DC blocker / tilt / model state forever | non-finite input → 0; non-finite model output resets net + filters; CLAP `reset()` implemented | `tests::a_nan_input_sample_does_not_latch` (mix 1 and 0) |
| nam | major | Loaded model not saved in the project; `activate()` reverted to the default | `current_model_path` saved in state (`NamState`, flattened over `SimpleState`, `#[serde(default)]` so old projects load); `startup_model()` reuses pending → saved path → library default → built-in, name kept in sync; missing file keeps the path and says "not found" | `tests::chosen_model_survives_state_and_reactivate` (round trip, re-activate, old-format state, missing file) |
| nam | major | Model runs at host rate, no SR check | Partial: `metadata.sample_rate` is read (default 48 kHz), mismatch logged at activate and shown in the plugin window, README section added. No resampler: that is a new DSP feature with latency reporting, out of scope for a fix run | `tests::model_rate_is_read_and_mismatch_reported` |

## Skipped

- **superduper-stretch**: no confirmed findings (only unverified minors).
- **granular, the cloud-side half of the feedback finding** (tanh on the feedback tap,
  sanitising NaN written to the ring and DC blocker): lives in `synth-core/src/granular.rs`,
  outside this run's crates. With the loop gain bounded in-crate, NaN can only enter from a
  non-finite input sample. Follow-up for whoever owns synth-core.
- **nam resampling to the model rate**: see above; the mismatch is now visible instead of silent.

## Notes

- Param tables, CLAP ids and state formats unchanged except the additive NAM `model_path`
  field (omitted when unset; older builds ignore it, older projects load).
- NAM gained `serde` + `serde_json` dependencies (Cargo.lock touched for that package only).
- Commits: one per finding for audio2midi and granular (split from one working tree, so
  intermediate commits were not each compiled; the ring-overflow test in the "only a stop"
  commit uses `tx.capacity()` from the next commit). The four NAM findings are one commit:
  their hunks interleave in lib.rs and there was no time to split them.
- Red-before was checked by construction (each test exercises the exact path the finding
  describes), not by re-running against the old code: builds on this machine ran at load
  average 220-330 from parallel sessions.
- Builds used a private `CARGO_TARGET_DIR=./target` (the shared `~/.cargo-target` was locked
  by other sessions). Release bundles were built into `dist/` with `--no-install` only so the
  pre-commit clap-validator could check them; nothing was installed.

## Tests (pre-rebase tree, debug unless noted)

- `cargo test -p superduper-audio2midi --lib`: 13 passed (6 new).
- `cargo test -p superduper-granular`: unit 0, clap_e2e 1, dsp_smoke 10 (1 new), quality 3, all ok.
- `cargo test -p superduper-nam`: unit 4 (all new), quality 3 (snapshot unchanged), all ok.
- `audio2midi tests/clap_e2e.rs` in **debug** fails inside tract (`fact.rs:371`,
  `consistent().unwrap()` under `debug_assertions`) before any of our code is involved; the
  `--release` run was still compiling when credits ran out. **Not verified.**
- pre-commit clap-validator: every commit "1 validated, 0 failing" against `dist/` bundles
  built with `build_plugin_bundle.sh --no-install` (nothing installed).
- After `git rebase origin/main` (one conflict in CLAUDE.md, resolved by renumbering this
  run's lesson to 38) the checks were **not** re-run.

## Merge

Not merged: the audio2midi release e2e did not finish and the post-rebase checks were not
re-run, so "all green" is not established. Branch `fortunto2/dspfix-g` is pushed; to merge:
`CARGO_TARGET_DIR=$PWD/target cargo test --release -p superduper-audio2midi -p superduper-granular -p superduper-nam -j2`,
then fast-forward main.

## Unverified minors (not touched)

audio2midi: next Start wipes the just-closed take; takes grow without bound; no beats-only
timeline fallback; unbuffered state I/O. granular: tempo only from Transport events; Mix/Output
unsmoothed; Shape not IS_STEPPED; Sync without phase. nam: fixed-pole DC blocker; per-sample
transcendental cost; `$HOME`-only library path. stretch: bypass click/comment; Mix/Output
unsmoothed; note port prefers CLAP dialect; CC1 maps to −24 st at rest.
