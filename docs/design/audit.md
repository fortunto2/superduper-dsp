# Plugin UI audit — 2026-12-02

37 GUIs under `effects/*/src/gui.rs` (12.5k lines; example-passthrough has none), all on
egui 0.33 + egui-baseview, all styled by `synth-core/src/gui.rs` (1810 lines, over the
1000-line module limit already).

## What every GUI duplicates

Every `gui.rs` carries the same ~70 lines before its first control: `DEFAULT/MIN/MAX_*`
size consts, `ResizeBridge` re-export, `GuiState {shared, resize, applied_size,
selected_preset, preset_names}`, `open_window` with the resize poll, then
`top_bar_mix(...)` (8 args) + `ab_init_bar(...)` (5 args) + a 60 px spectrum strip.
Then each control is one 230-character line:
`core_gui::dirty_param_row_g(ui, &s.params[P_X], &PARAMS[P_X], &s.dirty_params[P_X],
GestureBridge { begin: &s.gesture_begin, end: &s.gesture_end }, P_X)` — the index is
written 4 times per row, so a copy-paste slip silently drives the wrong param.
Reverb: 15 such lines; Pad: 14 (`learn_param_row_g` variant); Vocal: 20.
`fn apply_preset` exists in 18 crates, in two shapes (`presets::apply(&shared, p)` +
`active_preset.store` in the GUI, or `crate::apply_preset(&inner, i)` which also
reflects the `P_PRESET` selector param).

## Inconsistencies

| | values seen |
|---|---|
| default window | 14 different sizes: 460x340 (Saturator, MidSide, Denoise) … 900x720 (Drum), Wave 760x720 |
| header | 35 use `top_bar[_mix]`; Drum and Spectrum draw their own; Spectrum has no A/B |
| control | horizontal slider rows everywhere (label 90 px in `param_row`, 120 px in `dirty_param_row_g` → two label columns in one window); no knobs; enum params are sliders in some plugins, radio chips in others |
| colours | the theme is 7 phosphor-green consts; 23 files also hardcode `Color32::from_rgb` (Looper 15, Audio2midi 14, Sampler 8, Compressor 7, Drum 7, Piano 7) → meters and overlays each pick their own red/amber/cyan |
| typography | monospace 12 px for everything, incl. 104 explicit `.monospace()` calls — values, labels and headings have the same weight |
| section header | `══ TITLE ═════` text padded to 56 chars; wraps or stops short depending on width |
| help | `help_block` in 21 places, placement varies (top, bottom, per section) |

## Presets today

- **Factory**: `define_preset!(PARAMS)` → `static PRESETS: &[Preset {name, values}]`,
  sparse `from_overrides`. 4–20 per plugin (Vocoder 20, Reverb 13, Formant 13). Some
  plugins have a stepped `Preset` label param (recall never runs from it — CLAP param
  independence, see sdk/src/preset_load.rs); recall doors are GUI list, `preset` mailbox
  doc, `clap.preset-load/2`.
- **Picker**: one flat `ComboBox`, 180 px. No prev/next, no search, no categories, no
  favourites. The combo keeps showing the preset name after you edit a knob — nothing
  says the sound no longer is that preset.
- **User presets**: only Wave and Kubyz (`synth_core::user_preset::PresetRepo`, with
  `last.json` auto-save and plugin-specific `extra`). `gui.rs` also has an older
  `save_user_preset/list_user_presets/load_user_preset` trio that **no plugin calls**.
  The other 33 plugins cannot save a sound at all, except through the host's FX-chain preset.
- **A/B**: `AbSnapshot` (two `Mutex<Vec<f32>>`, GUI thread only — fine). Buttons render
  as `[A] B copy → init`; "copy →" copies into the other slot without telling you which.
- **Init**: resets every param, **no undo**; a misclick on `init` loses the patch.
- **Undo/redo**: none.

## Pain points, ranked

1. A sound you made can't be saved in 33 of 37 plugins.
2. `init` is destructive and one click away from `A`.
3. No "modified" state: you can't tell whether you're hearing the preset or your edit.
4. Browsing 13–20 presets = open combo, click, open again. No prev/next.
5. Two label widths + slider rows make every window a tall scrolling list; the
   important knob (Mix, Decay, Threshold) looks the same as a rarely-used one.
6. 300+ direct uses of the green consts mean any restyle must alias them, not delete them.

## Consequence for the redesign

- Restyle at the shared layer first (`install_default_style`, `section`, row helpers,
  `top_bar`) — that alone changes all 37 windows.
- One `preset_header` replaces `top_bar_mix` + `ab_init_bar` (same inputs + the slug),
  so migrating a plugin is a mechanical call-site swap.
- A `Ctl` bundle (params, defs, dirty, gesture, learn) so a control is `ctl.knob(ui, P_X)`.
- Legacy colour consts kept as aliases onto the new dark tokens; light theme is fully
  correct only for plugins whose GUI uses the token functions.
