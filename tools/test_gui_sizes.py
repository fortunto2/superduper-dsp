"""Every plugin window must open inside a laptop screen.

macOS shrinks a window taller than the screen, REAPER does not tell the plugin,
and the egui view then loses its top (header and preset bar) off the window.
Measured 2026-12-20 on a 14-inch MacBook (982 pt tall): REAPER windows were cut
to 899 pt, so Compressor, Kubyz, Sampler, Vocal and Wave lost their header.
Content beyond the default height scrolls.
"""

import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[1]
MAX_DEFAULT_HEIGHT = 800


def sizes():
    for gui in sorted(ROOT.glob("effects/*/src/gui.rs")):
        text = gui.read_text()
        h = re.search(r"pub const DEFAULT_HEIGHT: u32 = (\d+);", text)
        lo = re.search(r"pub const MIN_HEIGHT: u32 = (\d+);", text)
        if h:
            yield gui.parent.parent.name, int(h.group(1)), int(lo.group(1)) if lo else 0


def test_default_window_fits_a_laptop_screen():
    found = list(sizes())
    assert len(found) >= 30, "the size constants moved; update this test"
    too_tall = [(n, h) for n, h, _ in found if h > MAX_DEFAULT_HEIGHT]
    assert not too_tall, f"default height over {MAX_DEFAULT_HEIGHT} pt: {too_tall}"


def test_min_height_not_above_default():
    bad = [(n, lo, h) for n, h, lo in found_sizes() if lo > h]
    assert not bad, f"MIN_HEIGHT above DEFAULT_HEIGHT: {bad}"


def found_sizes():
    return list(sizes())
