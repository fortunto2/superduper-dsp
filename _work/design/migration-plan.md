# Plugin UI migration plan — green Winamp design (v2 approved)

Estimate only, written 2026-12-02 from reading the code (no builds). Branch
`fortunto2/dsp-ui-redesign`, rebased on main `8a6b5cb`. Concept:
`_work/design/plugin-ui-redesign.html`.

## Total

**≈ 57 h ≈ 8 sessions** (one session ≈ 7 h). With 3 parallel Orca worktrees
after the shared step: **≈ 3 days wall-clock**.

| Block | Count | Each | Hours |
|---|---|---|---|
| Shared pieces (do first) | 6 items | — | 4 |
| S plugins | 14 | 0.5 h | 7 |
| M plugins | 13 | 1.5 h | 19.5 |
| L plugins | 6 | 3.5 h | 21 |
| REAPER pass (resize, 20 instances, automation, light theme) | — | — | 4 |
| Review fixes | — | — | 1.5 |

## Already on the branch

- `synth-core`:
  - `ui_kit` holds the tokens (dark plus daylight), `Ctl` (knob, toggle, chips and slider, each with dirty, gesture, MIDI learn and double-click-to-default), plus `card`, LCD readouts, meters and the VT323 font.
  - `preset_bar` holds the browser (search, categories, ★), user presets as files, A/B, undo/redo and Init.
  - `displays` holds the analyzer with peak hold, the phosphor scope, the GR `History` and the `Waterfall`.
- The shared `gui` helpers (`section`, `param_row`, toggles, chips, scope, strip) are restyled. So **every** plugin already has the green look, but with its old row layout.
- **33 of 37** draw the new header and preset bar through `header_compat`. Drum, Spectrum, Wave and Kubyz still use their own header.
- **Fully migrated (4):**
  - EQ: curve over the live analyzer, knob cards.
  - Reverb: decay waterfall, knobs.
  - Compressor: GR history, knobs, chips.
  - Pad: scope, DAHDSR shape, knobs, MIDI learn.
- `tools/ui-gallery` renders the kit to PNG headless.
- Verified before the rebase:
  - `cargo test --release` on all effects plus synth-core: 227 binaries, 0 failures.
  - clap-validator: 37/37.
- After the rebase:
  - The workspace build is green.
  - The test re-run was stopped by the plan change, so **re-run it before any merge**.
  - Merge conflicts: main had fixed the "A/B bar only after a preset pick" bug in 7 GUIs. Resolved by keeping main's brace and dropping `ab_init_bar`, because the bar now owns A/B.

## Shared pieces first (4 h): they make every S plugin ~20 lines

1. **`Ctl` reads the plugin's `display_text`.** Pass the same function the host uses, so knob readouts and the host agree (stepped divisions, On/Off, mode names). Today each plugin passes a `with_display` closure by hand.
2. **Declarative layout** (`ui_kit::layout(&[Card{title, lead, knobs, toggles, chips}])`). 80 % of the plugins are "N cards of knobs". One table per plugin then replaces 100+ lines of `dirty_param_row_g`.
3. **User-preset extra payload in `PresetBar`.**
   - Today the bar saves params only.
   - Wave (drawn wavetable) and Kubyz (harmonics, formants) need a `PresetExtra` hook (save/load callbacks). Their `PresetRepo` presets then appear in the same browser.
   - Keep the file format (`UserPreset`) so existing user files load.
4. **Legacy colours → tokens** in custom painters (`core_gui::GREEN*` → `ui_kit::legacy::*()`). Without this the daylight theme is wrong inside custom displays. It is a mechanical sed with a review.
5. **Window sizes**: one table of default/min sizes per family. There are 14 different sizes today; the new card grid needs about 560 px of width.
6. **Gallery per plugin**: `ui-gallery --plugin <name>` renders the real `draw()` with a fake `SharedParams`. This is the cheap review loop: no DAW, a PNG per plugin, diffable.

## Per plugin

Size: **S** ≤ 0.5 h (knob cards only), **M** ~1.5 h (a custom display or a dynamic section to restyle), **L** 3–4 h (big custom UI, a browser or user-preset payload).

| Plugin | gui.rs lines | Header | What has to change | Size |
|---|---|---|---|---|
| ambient | 101 | done | 10 rows → 2 knob cards | S |
| chorus | 101 | done | 7 rows → knobs; scope instead of strip | S |
| delay | 125 | done | 9 rows → knobs; Sync/Div via display_text; ping-pong chips | S |
| denoise | 129 | done | Mode chips; Learn button styled; knobs | S |
| double | 248 | done | voices/drift knobs; Key Open picker card | S |
| harmonic | 235 | done | knobs; f0 readout → LCD; reduction meter → `meter_gr` | S |
| lineq | 123 | done | same card grid as EQ; curve overlay reused from EQ | S |
| midside | 125 | done | Mode chips; width knob lead | S |
| morph | 204 | done | Source chips; capture button; knobs | S |
| pitch | 263 | done | Mode chips (Voice/Track/Auto); key readout → LCD; Match button | S |
| saturator | 129 | done | Type chips; drive lead knob; transfer-curve mini display (optional) | S |
| supermass | 113 | done | knob cards; waterfall from Reverb | S |
| tune | 221 | done | Target/Engine chips; Hz + cents → LCD | S |
| wind | 224 | done | 17 params → 3 cards; Mode chips | S |
| audio2midi | 285 | done | note roll painter → tokens; controls → Ctl | M |
| filter | 224 | done | 13 rows; filter response curve over analyzer (EQ pattern) | M |
| formant | 429 | done | IPA vowel pad painter → LCD glass + glow; 18 params → cards | M |
| granular | 299 | done | grain cloud painter → tokens; Freeze switch prominent | M |
| limiter | 176 | done | GR `History` (Compressor pattern); loudness row → LCD | M |
| looper | 220 | done | 4 track lanes restyled (bevel, LED states); no factory presets | M |
| multiband | 251 | done | band editor with crossovers over analyzer; per-band cards | M |
| piano | 231 | done | instrument browser → same list style as preset browser | M |
| soothe | 210 | done | per-band cut bars over analyzer → segmented LCD bars | M |
| space | 160 | done | its painter → tokens; knobs | M |
| stretch | 270 | done | window/freeze display → tokens; knobs | M |
| vocal | 309 | done | 23 params, 6 toggles → 4 cards; overlays keep their colours on LCD | M |
| vocoder | 377 | done | band-level meters → segmented bars; 6 choice rows → chips | M |
| drum | 537 | **no** | own header plus kit dropdown → preset_bar (kits as a category); 6 pad cards with Src/Smp browse | L |
| kubyz | 724 | **no** | `PresetRepo` → bar (needs shared item 3); harmonic bars and mouth trajectory painters → tokens | L |
| nam | 760 | done | model library browser (search, delete, download) → shared list style | L |
| sampler | 799 | done | waveform editor plus sample browser → tokens; 17 rows → cards | L |
| spectrum | 660 | **no** | it *is* the analyzer: move to `displays` (palettes become LCD-ink variants), LUFS row → LCD; header → bar | L |
| wave | 1816 | **no** | `PresetRepo` → bar (item 3); curve editor plus 11-transform toolbar restyled; 28 rows → cards | L |
| eq / reverb / compressor / pad | — | done | **done** | — |

## Order

1. Shared items 1–2, 4 and 6 (one session). Then re-run the full test suite and clap-validate, and merge the branch as it stands. The look is already consistent, and every later step is a small per-plugin PR.
2. The 14 S plugins in one pass (they are table rewrites once item 2 exists).
3. M plugins with a curve or meter first (filter, lineq, limiter, soothe, multiband), because they reuse the EQ and Compressor patterns. Then the painter ones.
4. Shared item 3 (preset payload), then Wave and Kubyz.
5. Drum, Spectrum, NAM and Sampler last: they are the biggest and the most individual.
6. A REAPER pass after steps 2, 3 and 5, not only at the end.

## Risks

- **Parallel sessions edit the same `gui.rs` files.** Today's rebase hit 7 conflicts from the dspfix runs. Migrate in short PRs and merge each one quickly; don't let a long branch drift.
- **Undo vs automation.** `PresetBar::track` records an undo step when params change while the pointer is up. Host automation playback also changes params with the pointer up, so it would fill the undo stack and mark the preset "modified". Fix before the merge: record only changes caused by the GUI (dirty-bit or gesture driven), not every diff.
- **CPU with many instances.** The analyzer and waterfall each run a 1024-point FFT per frame per open window. That is fine for one window but should be measured with 20 open in REAPER; throttle to 30 Hz when the window is unfocused.
- **The theme is global per process.** Switching it in one plugin repaints all of them on the next frame. That is intended, but say so in Help.
- **Wave/Kubyz preset folders.** `slug_of` must give "wave"/"kubyz" (it does) so existing user files show up. Test with a real `~/.superduper-dsp/wave/presets`.
- **Window resize.** New minimum sizes must stay inside what each host allows; REAPER clamps differently from Bitwig. Check `adjust_size` per plugin during the REAPER pass.
- **Quality snapshots are unaffected** (GUI only), but `clap_e2e` opens no GUI. GUI bugs show up only in the gallery or a DAW, which is why shared item 6 matters.
