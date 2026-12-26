# sdsp-chain

`sdsp-chain check mix.wav` shows the sample peak in dBFS and the renderer’s 4× oversampled true peak in dBTP. In JSON these are `peak_db` and `true_peak_dbtp`. Crest still uses the sample peak.

Older renders used different filter coefficients and gated individual 100 ms blocks. That could give −15.70 LUFS where `check` read −15.96. Both now gate 400 ms windows every 100 ms. The renderer uses a streaming histogram before file encoding. The file check uses the decoded samples and exact window energies. A mono file counts once. For mono input `check` also measures `lufs_as_stereo` with both channels active. Use that value when setting the gain for a stereo render. `check --ref` compares mono and stereo as stereo (`reference.compared_as_stereo`). `opt` treats mono references as stereo.

`sdsp-chain check mix.wav --ref ref.wav --bpm 120 --bars 4,8 --json` includes `reference` with integrated LUFS, relative band levels and mix-minus-reference differences (`delta_lu`, `delta_db`). The `bars` array gives RMS in dB for each 4/4 section from the selected start, with change from the previous section or null for the first. Use `--ref-start` and `--ref-end` to choose the reference passage in seconds.

## Find overlapping stems

`sdsp-chain clash kick.wav bass.wav chords.wav --json` compares each suspect with the first file at the exported level. The four analysis commands are `check`, `clash`, `verify` and `opt`. Clash only reads the WAVs. It checks sample rate and Broadcast WAV start stamps (a missing stamp counts as zero) and ignores an extra tail below −80 dBFS beyond the shortest file. Export untagged files from the same start. Their first sound can come later.

Like `opt --loss masking`, it folds to mono and compares 32 bands in 4096-sample frames every 2048 samples. Both levels must exceed −50 dB and differ by less than 6 dB. `suspects` are sorted by `score`, the sum of the band shares. `worst` gives the earliest window with the highest summed overlap, in seconds from file start. It covers six seconds or stops at the end of the file. `band_hz`, `share` (fraction of frames in that band) and `worst_score` describe this window. Replay the printed times with `--span` to check them. With `--span 42:48` every reading covers just that interval. With no overlap the score and share are zero, and band and time are null.
