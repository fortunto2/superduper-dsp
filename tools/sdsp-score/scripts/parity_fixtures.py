"""Arrange-core parity fixtures for the Rust `soundtrack` crate.

Each fixture holds its input (theme, optional second theme, form) and what the
Python arrange core makes of it: notes per part in order, phrases, drum hits,
808 sub notes. `crates/soundtrack/tests/parity.rs` runs the Rust port on the
same input and must produce the same output; `tests/test_parity.py` checks the
checked-in files still match the Python.

    uv run python scripts/parity_fixtures.py            # rewrite the fixtures
"""

import json
import sys
from pathlib import Path

from sdsp_score import drums as td
from sdsp_score import form as fm
from sdsp_score.arrange import build_score
from sdsp_score.music import Theme

OUT = Path(__file__).resolve().parents[3] / "crates" / "soundtrack" / "tests" / "fixtures" / "parity"

DM = {
    "name": "dm",
    "key": "D",
    "mode": "minor",
    "bpm": 72,
    "chords": ["Dm", "Dm", "A#", "Dm", "Dm", "A#", "A#", "Dm"],
    "motif": [
        {"deg": 1, "beats": 1},
        {"deg": 3, "beats": 0.5},
        {"deg": 4, "beats": 0.5},
        {"deg": 5, "beats": 1},
        {"deg": 4, "beats": 0.5},
        {"deg": 3, "beats": 0.5},
    ],
    "style": {"kit": "kubyz", "under_motif": "ostinato"},
}
AM = {
    "name": "am",
    "key": "A",
    "mode": "minor",
    "bpm": 86,
    "chords": ["Am", "Am", "Em", "Am", "C", "G", "Em", "Am"],
    "motif": [
        {"deg": 1},
        {"deg": 1},
        {"deg": 0},
        {"deg": 1, "beats": 0.5},
        {"deg": 1, "beats": 0.5},
        {"deg": 2},
        {"deg": 1, "beats": 1.5},
        {"deg": 0, "beats": 1.5},
    ],
    "style": {"lead": ["kubyz", 1], "under_motif": "arp"},
}
G = {
    "name": "g",
    "key": "G",
    "mode": "major",
    "bpm": 120,
    "chords": ["G", "G", "Em", "G", "G", "Am", "Em", "G"],
    "motif": [
        {"deg": 1, "beats": 2},
        {"deg": 4, "beats": 0.5},
        {"deg": 2, "beats": 1.5},
        {"deg": 1},
        {"deg": 3},
        {"deg": 1, "beats": 0.5},
        {"deg": 1},
    ],
    "style": {"kit": "909", "feel": "straight"},
}
FILM_THEME = {k: v for k, v in DM.items() if k != "style"}
SECOND = {**FILM_THEME, "key": "A", "bpm": 86, "chords": ["Am", "Em", "G", "Am"], "name": "b"}


def form_dict(form: fm.Form) -> dict:
    return {
        "length": form.length,
        "sections": [
            {"start": s.start, "end": s.end, "kind": s.kind, "name": s.name, "bars": s.bars, "bpm": s.bpm}
            for s in form.sections
        ],
        "cuts": form.cuts,
        "speech": [list(x) for x in form.speech],
        "holes": [list(x) for x in form.holes],
        "accents": form.accents,
        "theme2_for": form.theme2_for,
        "tempo_map": [list(x) for x in form.tempo_map],
    }


def film(speech=((10.0, 40.0), (50.0, 70.0)), holes=(), accents=(), theme2_for=(), tempo_map=()):
    secs = [{"start": 0, "end": 3, "kind": "card", "name": "01-morning"}]
    t = 3.0
    for a, b in speech:
        if a > t:
            secs.append({"start": t, "end": a, "kind": "view", "name": "01-morning"})
        secs.append({"start": a, "end": b, "kind": "talk", "name": "01-morning"})
        t = b
    secs.append({"start": t, "end": 83, "kind": "view", "name": "01-morning"})
    secs += [
        {"start": 83, "end": 86, "kind": "card", "name": "02-view"},
        {"start": 86, "end": 146.3, "kind": "view", "name": "02-view"},
    ]
    return {
        "length": 146.3,
        "sections": secs,
        "cuts": [3.0, 83.0, 86.0, 106.0, 123.3],
        "speech": [list(x) for x in speech],
        "holes": [list(x) for x in holes],
        "accents": list(accents),
        "theme2_for": list(theme2_for),
        "tempo_map": [list(x) for x in tempo_map],
    }


def song(theme: dict, spec: str) -> dict:
    return form_dict(fm.song_form(fm.parse_spec(spec), float(theme["bpm"])))


CASES = {
    "song-dm-default": (DM, None, lambda: song(DM, fm.DEFAULT_FORM)),
    "song-am-short": (AM, None, lambda: song(AM, "intro:4,verse:8,chorus:8,outro:4")),
    "song-g-long-chorus": (G, None, lambda: song(G, "intro:8,chorus:32,bridge:16,chorus:16,outro:8")),
    "film-speech": (FILM_THEME, None, lambda: film()),
    "film-two-themes-hole": (FILM_THEME, SECOND, lambda: film(speech=(), holes=((100.0, 130.0),), theme2_for=("02",))),
    "film-long-talk-accent": (
        FILM_THEME,
        None,
        lambda: {
            "length": 120,
            "sections": [
                {"start": 0, "end": 75, "kind": "talk", "name": "01"},
                {"start": 75, "end": 120, "kind": "view", "name": "01"},
            ],
            "cuts": [],
            "speech": [[5.0, 75.0]],
            "holes": [],
            "accents": [30.0],
            "theme2_for": [],
            "tempo_map": [],
        },
    ),
    "film-tempo-map": (FILM_THEME, None, lambda: film(tempo_map=((0, 60, 60), (60, 300, 84)))),
}


def load_form(d: dict) -> fm.Form:
    secs = [
        fm.FormSection(
            float(s["start"]),
            float(s["end"]),
            s["kind"],
            s.get("name", ""),
            int(s.get("bars", 0)),
            float(s.get("bpm", 0.0)),
        )
        for s in d["sections"]
    ]
    return fm.Form(
        float(d["length"]),
        secs,
        [float(x) for x in d["cuts"]],
        [tuple(map(float, x)) for x in d["speech"]],
        [tuple(map(float, x)) for x in d["holes"]],
        [float(x) for x in d["accents"]],
        theme2_for=list(d["theme2_for"]),
        tempo_map=[tuple(map(float, x)) for x in d["tempo_map"]],
    )


def run(theme: dict, theme2: dict | None, form: dict) -> dict:
    t1 = Theme.from_dict(theme)
    t2 = Theme.from_dict(theme2) if theme2 else None
    score = build_score(load_form(form), t1, t2)
    hits, subs = td.drum_score(score.phrases, holes=load_form(form).holes)
    return {
        "phrases": [[p.start, p.end, p.texture, p.var, 60.0 / p.beat] for p in score.phrases],
        "notes": [[t, ns] for t, ns in score.notes.items()],
        "hits": [list(h) for h in hits],
        "subs": [list(s) for s in subs],
    }


def fixture(name: str) -> dict:
    theme, theme2, mk = CASES[name]
    form = mk()
    return {"input": {"theme": theme, "theme2": theme2, "form": form}, "output": run(theme, theme2, form)}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    for name in CASES:
        (OUT / f"{name}.json").write_text(json.dumps(fixture(name), ensure_ascii=False) + "\n")
        print(OUT / f"{name}.json")
    return 0


if __name__ == "__main__":
    sys.exit(main())
