# sdsp-chain

`sdsp-chain check mix.wav --json` gives sample peak (`peak_db`, dBFS), 4× true peak (`true_peak_dbtp`) and crest from the sample peak. `band_rms_db` measures each band of the mono sum (L+R)/2 across the selection in dBFS. Zero energy gives null. Compare the same seconds in both files. `bands_db` samples frames and sets the strongest band to 0 dB (silence reads −120).

Old renders gated single 100 ms blocks with different filters (−15.70 vs −15.96 LUFS). Both tools now gate 400 ms every 100 ms. Rendering uses a histogram before encoding, `check` exact decoded energies. Mono counts once. Use `lufs_as_stereo` for stereo gain. `check --ref` compares mixed channel counts as stereo (`reference.compared_as_stereo`). `opt` treats mono references as stereo. Save mono JSON profiles again if they have no `lufs_as_stereo`.

`sdsp-chain check mix.wav --ref ref.wav --bpm 120 --bars 4,8 --json` gives reference LUFS, relative bands and mix minus reference (`reference.delta_lu`, `reference.delta_db`). Choose reference seconds with `--ref-start` and `--ref-end`. `bars` gives RMS in dB per 4/4 section from the selected start and change from the previous section (null for the first).

## Find overlapping stems

`sdsp-chain clash kick.wav bass.wav chords.wav --json` compares each suspect with the first file at the exported level. The four analysis commands are `check`, `clash`, `verify` and `opt`. Clash only reads the WAVs. It checks sample rate and Broadcast WAV start stamps (a missing stamp counts as zero) and ignores an extra tail below −80 dBFS beyond the shortest file. Export untagged files from the same start. Their first sound can come later.

Like `opt --loss masking`, it folds to mono and compares 32 bands in 4096-sample frames every 2048 samples. Both levels must exceed −50 dB and differ by less than 6 dB. `suspects` are sorted by `score`, the sum of the band shares. `worst` gives the earliest window with the highest summed overlap, in seconds from file start. It covers six seconds or stops at the end of the file. `band_hz`, `share` (fraction of frames in that band) and `worst_score` describe this window. Replay the printed times with `--span` to check them. With `--span 42:48` every reading covers just that interval. With no overlap the score and share are zero, and band and time are null.
