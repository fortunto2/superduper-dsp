# sdsp-chain

`sdsp-chain check mix.wav` shows the sample peak in dBFS and the renderer’s 4× oversampled true peak in dBTP. In JSON these are `peak_db` and `true_peak_dbtp`. Crest still uses the sample peak.

Older renders used different filter coefficients and gated individual 100 ms blocks. That could give −15.70 LUFS where `check` read −15.96. Both now gate 400 ms windows every 100 ms. The renderer uses a streaming histogram before file encoding. The file check uses the decoded samples and exact window energies. A mono file counts once, a stereo render counts both channels.

`sdsp-chain check mix.wav --ref ref.wav --bpm 120 --bars 4,8 --json` includes `reference` with integrated LUFS, relative band levels and mix-minus-reference differences (`delta_lu`, `delta_db`). The `bars` array gives RMS in dB for each 4/4 section from the selected start, with change from the previous section or null for the first. Use `--ref-start` and `--ref-end` to choose the reference passage in seconds.
