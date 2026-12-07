#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = ["mido>=1.3"]
# ///
"""Derive per-style drum groove statistics from the Groove MIDI Dataset (GMD).

Input : the unpacked MIDI-only zip `groove-v1.0.0-midionly.zip` (info.csv + one
        folder per drummer). CC BY 4.0, NOT shipped in this repo:
        https://storage.googleapis.com/magentadata/datasets/groove/groove-v1.0.0-midionly.zip
Output: crates/soundtrack/library/grooves/gmd.stats.json
          per style (the first path component of `style` in info.csv, split into
          `beat` and `fill` takes): for every drum part and every sixteenth of a
          4/4 bar, the share of bars with an onset there (p), the mean velocity
          (v, 0..1) and the mean offset from the grid in steps (t, + = late).
          Styles with fewer than 20 bars are dropped. Aggregate numbers only: no
          take, drummer or file name is written.

Usage: uv run tools/grooves/build.py --src <dir with info.csv and drummer1/ …>
Cite : J. Gillick, A. Roberts, J. Engel, D. Eck, D. Bamman, "Learning to Groove
       with Inverse Sequence Transformations", ICML 2019. Data CC BY 4.0, Magenta.
"""

from __future__ import annotations

import argparse
import csv
import json
import sys
from collections import defaultdict
from pathlib import Path

import mido

STEPS = 16
MIN_BARS = 20
MIN_P = 0.02  # below this a step is noise, not a groove

# General MIDI drum map → our parts (crates/soundtrack/src/grooves, PARTS)
PART = {
    35: "kick",
    36: "kick",
    37: "rim",
    38: "snare",
    40: "snare",
    39: "clap",
    42: "hat",
    44: "hat",
    46: "open",
    51: "ride",
    53: "ride",
    59: "ride",
    49: "crash",
    52: "crash",
    55: "crash",
    57: "crash",
    41: "tom",
    43: "tom",
    45: "tom",
    47: "tom",
    48: "tom",
    50: "tom",
    54: "perc",
    56: "perc",
    58: "perc",
    60: "perc",
    61: "perc",
    62: "perc",
    63: "perc",
    64: "perc",
    65: "perc",
    66: "perc",
    67: "perc",
    68: "perc",
    69: "perc",
    70: "perc",
    75: "perc",
    76: "perc",
    77: "perc",
    80: "perc",
    81: "perc",
}


def onsets(path: Path):
    """(grid step number, offset in steps, velocity 0..1, part) per drum onset."""
    mid = mido.MidiFile(path)
    tpb = mid.ticks_per_beat
    out = []
    for track in mid.tracks:
        t = 0
        for msg in track:
            t += msg.time
            if msg.type == "note_on" and msg.velocity > 0 and msg.note in PART:
                pos = t / (tpb / 4)  # sixteenths from the start
                k = round(pos)
                out.append((k, pos - k, msg.velocity / 127.0, PART[msg.note]))
    return out


class Acc:
    def __init__(self):
        self.bars = 0
        self.tempo = [10**9, 0]
        # part -> step -> [bars with onset, sum v, sum t]
        self.cell = defaultdict(lambda: [[0, 0.0, 0.0] for _ in range(STEPS)])

    def add(self, hits, bpm):
        if not hits:
            return
        self.bars += max(k for k, *_ in hits) // STEPS + 1
        self.tempo = [min(self.tempo[0], bpm), max(self.tempo[1], bpm)]
        seen = set()
        for k, off, v, part in hits:
            key = (k, part)
            if key in seen:  # two onsets in one step of one bar count once
                continue
            seen.add(key)
            c = self.cell[part][k % STEPS]
            c[0] += 1
            c[1] += v
            c[2] += off

    def style(self, beat_type):
        parts = {}
        for part, cells in sorted(self.cell.items()):
            p = [c[0] / self.bars if c[0] / self.bars >= MIN_P else 0.0 for c in cells]
            if not any(p):
                continue
            v = [round(c[1] / c[0], 3) if q else 0.0 for c, q in zip(cells, p)]
            t = [round(c[2] / c[0], 3) if q else 0.0 for c, q in zip(cells, p)]
            parts[part] = {"p": [round(x, 3) for x in p], "v": v, "t": t}
        return {
            "bars": self.bars,
            "beat_type": beat_type,
            "tempo": self.tempo,
            "parts": parts,
        }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--src", required=True, type=Path)
    ap.add_argument(
        "--out",
        type=Path,
        default=Path(__file__).resolve().parents[2]
        / "crates/soundtrack/library/grooves/gmd.stats.json",
    )
    a = ap.parse_args()
    rows = list(csv.DictReader((a.src / "info.csv").open()))
    acc: dict[tuple[str, str], Acc] = defaultdict(Acc)
    skipped = 0
    for r in rows:
        if r["time_signature"] != "4-4":
            skipped += 1
            continue
        style = r["style"].split("/")[0].strip().lower().replace(" ", "-")
        kind = r["beat_type"]
        acc[(style, kind)].add(onsets(a.src / r["midi_filename"]), float(r["bpm"]))
    styles = {}
    for (style, kind), ac in sorted(acc.items()):
        if ac.bars < MIN_BARS:
            print(f"drop {style}/{kind}: {ac.bars} bars", file=sys.stderr)
            continue
        sid = style if kind == "beat" else f"{style}-{kind}"
        styles[sid] = ac.style(kind)
    doc = {
        "source": "Groove MIDI Dataset (Magenta), CC BY 4.0; Gillick et al., ICML 2019",
        "steps": STEPS,
        "styles": styles,
    }
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_text(json.dumps(doc, separators=(",", ":")) + "\n")
    print(
        f"{len(rows)} takes ({skipped} not 4/4 skipped), {len(styles)} styles -> {a.out}"
    )
    for sid, s in styles.items():
        print(f"  {sid:24} {s['bars']:5} bars  {len(s['parts'])} parts")
    return 0


if __name__ == "__main__":
    sys.exit(main())
