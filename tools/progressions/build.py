#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Derive chord-progression statistics from the McGill Billboard annotations.

Input : the unpacked `billboard-2.0-salami_chords` dataset (CC0), one folder
        per song, each with `salami_chords.txt`. NOT shipped in this repo.
Output: crates/soundtrack/library/progressions/billboard.ngram.json
          order-2 / order-1 chord-per-bar transition counts per (mode, role),
          plus a role-agnostic table (`_any`);
        crates/soundtrack/library/progressions/billboard.loops.json
          the most common aligned 4-bar loops per (mode, role): candidates for
          named entries in common.toml (reviewed by a person, not shipped to
          the generator).

Only aggregate counts leave this script; no song, title or artist is written.

Usage: uv run tools/progressions/build.py --src <dir with the 0003/, 0004/ … folders>
Cite: J. A. Burgoyne, J. Wild, I. Fujinaga, "An expert ground truth set for
audio chord recognition and music analysis", ISMIR 2011.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

PC = {"C": 0, "D": 2, "E": 4, "F": 5, "G": 7, "A": 9, "B": 11}
NUM = ["I", "II", "III", "IV", "V", "VI", "VII"]
SCALE = {"major": [0, 2, 4, 5, 7, 9, 11], "minor": [0, 2, 3, 5, 7, 8, 10]}
# quality of the triad on each diatonic degree, for chords annotated without one (5, 1)
DIATONIC = {
    "major": ["maj", "min", "min", "maj", "maj", "min", "maj"],
    "minor": ["min", "min", "maj", "min", "min", "maj", "maj"],
}
# Billboard section labels → soundtrack vocab role ids; anything else is skipped
ROLE = {
    "verse": "verse",
    "chorus": "chorus",
    "refrain": "chorus",
    "intro": "intro",
    "intro-a": "intro",
    "intro-b": "intro",
    "pre-intro": "intro",
    "outro": "outro",
    "coda": "outro",
    "ending": "outro",
    "out": "outro",
    "bridge": "bridge",
    "pre-chorus": "pre",
    "prechorus": "pre",
    "pre-verse": "pre",
    "interlude": "interlude",
    "instrumental": "interlude",
    "solo": "interlude",
    "trans": "interlude",
    "transition": "interlude",
}
MIN_COUNT = 2
REPEAT_CAP = (
    2  # a line marked `x8` counts twice: a held pedal must not drown the statistics
)
LOOP_BARS = 4
TOP_LOOPS = 12

CHORD = re.compile(r"^([A-G][#b]*):([^/\s]*)(?:/(\S+))?$")
LABEL_LETTER = re.compile(r"^[A-Z]'*$")
BASS_IV = {
    "1": 0,
    "2": 2,
    "3": 4,
    "4": 5,
    "5": 7,
    "6": 9,
    "7": 11,
    "9": 2,
    "11": 5,
    "13": 9,
}


def norm(label: str) -> str:
    """«Pre chorus», «chorus b», «verse two» -> the base label."""
    x = label.lower().replace(" ", "-")
    return re.sub(r"-(a|b|c|one|two|three|four|five|\d+)$", "", x)


def root_pc(name: str) -> int:
    pc = PC[name[0]]
    for c in name[1:]:
        pc += 1 if c == "#" else -1
    return pc % 12


def bass_semis(tok: str) -> int | None:
    m = re.fullmatch(r"([b#]*)(\d+)", tok)
    if not m or m.group(2) not in BASS_IV:
        return None
    return (BASS_IV[m.group(2)] + sum(1 if c == "#" else -1 for c in m.group(1))) % 12


def degree_of(rel: int, mode: str) -> tuple[int, int]:
    """Semitones above the tonic → (scale degree 1..7, accidental) in the key's own scale."""
    sc = SCALE[mode]
    if rel in sc:
        return sc.index(rel) + 1, 0
    i = max(j for j, x in enumerate(sc) if x < rel)
    # a flat spelling of the next degree reads better than a sharp on the one below
    # when it is one semitone below it (bII, bIII, bVI, bVII), else sharp (#IV)
    nxt = sc[i + 1] if i + 1 < 7 else 12
    if nxt - rel == 1 and i + 1 < 7:
        return i + 2, -1
    return i + 1, rel - sc[i]


def acc_str(a: int) -> str:
    return "b" * -a if a < 0 else "#" * a


def numeral(rel: int, quality: str, mode: str, bass: int | None) -> str:
    d, a = degree_of(rel, mode)
    n = NUM[d - 1]
    if quality in ("min", "dim"):
        n = n.lower()
    out = acc_str(a) + n + ("°" if quality == "dim" else "")
    if bass is not None and bass != rel:
        bd, ba = degree_of(bass, mode)
        out += f"/{acc_str(ba)}{bd}"
    return out


def quality_of(q: str) -> str | None:
    """Collapse to a triad; None = the annotation has no quality (power chord, unison)."""
    q = q.strip()
    if q in ("5", "1") or q.startswith(("5(", "1(")):
        return None
    if q.startswith(("dim", "hdim")):
        return "dim"
    if q.startswith("min"):
        return "min"
    return "maj"  # maj, 7, 9, sus4, sus2, aug, 6, 11, 13, …


class Stats:
    def __init__(self) -> None:
        self.songs = 0
        self.sections_kept = 0
        self.sections_skipped = Counter()
        self.chords_used = 0
        self.chords_skipped = Counter()
        self.collapsed = Counter()  # what was simplified


def parse_song(text: str, st: Stats):
    """Yield (tonic_pc, role, [bar chords as (root_pc, quality|None, bass_semis|None) or None])."""
    tonic = None
    seg = -1
    tonics: dict[int, int] = {}
    cur = None
    sections = []
    for raw in text.splitlines():
        line = raw.rstrip()
        if line.startswith("# tonic:"):
            name = line.split(":", 1)[1].strip()
            if re.fullmatch(r"[A-G][#b]*", name):
                tonic = root_pc(name)
                seg += 1
                tonics[seg] = tonic
            continue
        if not line or line.startswith("#") or "|" not in line:
            continue
        t = line.split("\t", 1)
        body = t[1] if len(t) == 2 else line
        head, _, rest = body.partition("|")
        rest = "|" + rest
        labels = [x.strip() for x in head.split(",") if x.strip()]
        labels = [
            x for x in labels if not LABEL_LETTER.match(x) and not x.startswith("(")
        ]
        new_section = bool(head.strip())
        if new_section:
            role = next((ROLE[n] for n in map(norm, labels) if n in ROLE), None)
            only_fade = labels and all(x.startswith("fade") for x in labels)
            if only_fade:
                new_section = False  # `fadeout,` only decorates the running section
            else:
                if role is None:
                    st.sections_skipped[labels[0] if labels else "(letter only)"] += 1
                cur = {"seg": seg, "role": role, "bars": []}
                sections.append(cur)
        if cur is None or tonic is None:
            continue
        rep = re.search(r"\|\s*x(\d+)", rest)
        bars = []
        for b in rest.split("|")[1:-1]:
            b = re.sub(r"\(\d+/\d+\)", " ", b)
            toks = b.split()
            if not toks:
                continue
            weights = []
            for tok in toks:
                if tok == ".":
                    if weights:
                        weights[-1][1] += 1
                    continue
                m = CHORD.match(tok)
                if m:
                    weights.append([m, 1])
                else:
                    weights.append([None, 1])  # N, *, anything unreadable
            if not weights:
                continue
            best = max(weights, key=lambda w: w[1])  # first of the longest
            bars.append(
                best[0] and (best[0].group(1), best[0].group(2), best[0].group(3))
            )
        n = min(int(rep.group(1)), REPEAT_CAP) if rep else 1
        cur["bars"].extend(bars * n)
    return sections, tonics


def song_mode(sections, seg: int, tonic: int) -> str:
    """Major or minor for one tonic segment: the tonic chord's own quality, else the scale fit."""
    maj = mino = 0
    fit = {"major": 0, "minor": 0}
    for s in sections:
        if s["seg"] != seg:
            continue
        for c in s["bars"]:
            if not c:
                continue
            q = quality_of(c[1])
            rel = (root_pc(c[0]) - tonic) % 12
            if rel == 0:
                if q == "maj":
                    maj += 1
                elif q == "min":
                    mino += 1
            for mode in fit:
                if rel in SCALE[mode]:
                    fit[mode] += 1
    if maj != mino:
        return "major" if maj > mino else "minor"
    return "major" if fit["major"] >= fit["minor"] else "minor"


def song_sequences(text: str, st: Stats):
    """-> list of (mode, role, [numerals or None per bar])."""
    sections, tonics = parse_song(text, st)
    modes = {seg: song_mode(sections, seg, tn) for seg, tn in tonics.items()}
    out = []
    for s in sections:
        seg, role, bars = s["seg"], s["role"], s["bars"]
        if role is None or not bars or seg not in tonics:
            continue
        mode, tn = modes[seg], tonics[seg]
        seq = []
        for c in bars:
            if c is None:
                st.chords_skipped["no chord (N, *)"] += 1
                seq.append(None)
                continue
            name, q, bass = c
            q2 = quality_of(q)
            rel = (root_pc(name) - tn) % 12
            if q2 is None:
                d, a = degree_of(rel, mode)
                q2 = DIATONIC[mode][d - 1] if a == 0 else "maj"
                st.collapsed["power chord / unison given the diatonic quality"] += 1
            elif q not in ("maj", "min", "dim", ""):
                st.collapsed["extension or seventh dropped to the triad"] += 1
            b = None
            if bass:
                bs = bass_semis(bass)
                if bs is None:
                    st.chords_skipped["unreadable slash bass kept as plain chord"] += 1
                elif q.startswith("maj6") and bass == "9":
                    pass  # 6/9 chord, not a bass
                else:
                    b = (root_pc(name) + bs - tn) % 12
            seq.append(numeral(rel, q2, mode, b))
            st.chords_used += 1
        out.append((mode, role, seq))
        st.sections_kept += 1
    return out


def add_sequence(tables, mode: str, role: str, seq: list[str | None]) -> None:
    for r in (role, "_any"):
        t = tables[mode][r]
        run: list[str] = []
        runs = []
        for c in seq + [None]:
            if c is None:
                if run:
                    runs.append(run)
                run = []
            else:
                run.append(c)
        for run in runs:
            t["start"][run[0]] += 1
            for i in range(1, len(run)):
                t["o1"][run[i - 1]][run[i]] += 1
                if i >= 2:
                    t["o2"][run[i - 2] + ">" + run[i - 1]][run[i]] += 1


def prune(d: dict) -> dict:
    out = {}
    for k, v in d.items():
        if isinstance(v, dict):
            p = prune(v)
            if p:
                out[k] = p
        elif v >= MIN_COUNT:
            out[k] = v
    return out


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--src", required=True, type=Path, help="dir holding the per-song folders"
    )
    ap.add_argument(
        "--out",
        type=Path,
        default=Path(__file__).resolve().parents[2]
        / "crates/soundtrack/library/progressions",
    )
    a = ap.parse_args()
    files = sorted(a.src.glob("*/salami_chords.txt"))
    if not files:
        print(f"no */salami_chords.txt under {a.src}", file=sys.stderr)
        return 1
    st = Stats()
    tables = defaultdict(
        lambda: defaultdict(
            lambda: {
                "start": Counter(),
                "o1": defaultdict(Counter),
                "o2": defaultdict(Counter),
            }
        )
    )
    loops: dict = defaultdict(lambda: defaultdict(lambda: defaultdict(set)))
    for f in files:
        st.songs += 1
        sid = f.parent.name
        for mode, role, seq in song_sequences(f.read_text(errors="replace"), st):
            add_sequence(tables, mode, role, seq)
            for i in range(0, len(seq) - LOOP_BARS + 1, LOOP_BARS):
                w = seq[i : i + LOOP_BARS]
                if None in w or len(set(w)) < 2:
                    continue
                loops[mode][role][tuple(w)].add(sid)
    model: dict = {
        "version": 1,
        "source": "McGill Billboard 2.0 salami_chords (CC0), derived counts; see tools/progressions/build.py",
        "cite": "Burgoyne, Wild & Fujinaga, ISMIR 2011",
        "min_count": MIN_COUNT,
        "songs": st.songs,
        "modes": {},
    }
    for mode, roles in sorted(tables.items()):
        model["modes"][mode] = {}
        for role, t in sorted(roles.items()):
            p = prune({"start": t["start"], "o1": t["o1"], "o2": t["o2"]})
            if p:
                model["modes"][mode][role] = p
    a.out.mkdir(parents=True, exist_ok=True)
    (a.out / "billboard.ngram.json").write_text(
        json.dumps(model, separators=(",", ":"), sort_keys=True, ensure_ascii=False)
        + "\n"
    )
    cand = {}
    for mode, roles in sorted(loops.items()):
        cand[mode] = {}
        for role, ls in sorted(roles.items()):
            top = sorted(ls.items(), key=lambda kv: (-len(kv[1]), kv[0]))[:TOP_LOOPS]
            cand[mode][role] = [
                {"numerals": list(k), "songs": len(v)}
                for k, v in top
                if len(v) >= MIN_COUNT
            ]
    (a.out / "billboard.loops.json").write_text(
        json.dumps(cand, indent=1, ensure_ascii=False) + "\n"
    )
    print(
        f"songs {st.songs}; sections kept {st.sections_kept}, skipped {sum(st.sections_skipped.values())}"
    )
    print("skipped section labels:", dict(st.sections_skipped.most_common(12)))
    print(f"bar-chords used {st.chords_used}; skipped/noted {dict(st.chords_skipped)}")
    print("simplified:", dict(st.collapsed))
    for p in sorted(a.out.glob("billboard.*.json")):
        print(f"{p.name}: {p.stat().st_size} bytes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
