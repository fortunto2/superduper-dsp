#!/usr/bin/env python3
"""Regenerate the limiter's 4x polyphase inter-sample-peak coefficients.

Usage: uv run --with scipy python scripts/gen_os_coefs.py [taps_per_phase]
Paste the printed table over OS_COEFS in effects/superduper-limiter/src/lib.rs.
"""
import sys
from scipy.signal import firwin

F = 4
TPF = int(sys.argv[1]) if len(sys.argv) > 1 else 24
# Odd length puts phase zero on a raw sample. Check that sample directly.
print(f"const OS_TAPS_PER_PHASE: usize = {TPF};")
print("const OS_COEFS: [[f32; OS_TAPS_PER_PHASE]; 6] = [")
# Match TruePeakDetector at meter bandwidth. Keep the full-band guard.
for bandwidth, window in [(0.92, "hann"), (1.0, ("kaiser", 7.0))]:
    h = firwin(F * TPF + 1, bandwidth / F, window=window)
    for p in range(1, F):
        taps = h[p::F]
        row = ", ".join(f"{c:.8f}" for c in taps / taps.sum())
        print(f"    [{row}],")
print("];")
