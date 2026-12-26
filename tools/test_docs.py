"""Counts typed by hand in the documents against the lists they count."""
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def test_the_marketplace_entry_counts_no_skills():
    # a typed count is wrong after the next skill; agent-skills/README.md lists them by name
    text = json.dumps(json.loads((ROOT / ".claude-plugin/marketplace.json").read_text()))
    assert not re.findall(r"\b\d+ (?:agent )?skills\b", text)


def test_plugin_counts_match_the_plugin_list():
    plugins = len(re.findall(r'^\s+"superduper-', (ROOT / "cmake/plugin_list.cmake").read_text(), re.M))
    # "37 plugins", "all 13 VST3 wrappers", "17 × `.vst3`", "any of the 17", "All 37 share"
    count = re.compile(
        r"\b(\d\d+)(?= (?:plugins|(?:CLAP|VST3|Audio Unit) (?:plugins|wrappers)|(?:× )?`?\.(?:clap|vst3|component)\b))"
        r"|\bAll (\d\d+) (?:share|ship)|\bany of the (\d\d+)"
    )
    wrong = [
        f"{doc}:{n}: {m[0]}"
        for doc in ("README.md", "INSTALL.md", "CLAUDE.md")
        for n, line in enumerate((ROOT / doc).read_text().splitlines(), 1)
        for m in count.finditer(line)
        if int(m[1] or m[2] or m[3]) != plugins
    ]
    assert wrong == [], f"cmake/plugin_list.cmake has {plugins}"


def test_no_document_says_windows_ships_clap_only():
    release = (ROOT / ".github/workflows/release.yml").read_text()
    assert "windows-x64-vst3.zip" in release, "Windows no longer ships VST3: say so in the documents"
    for doc in ("README.md", "INSTALL.md", "CLAUDE.md"):
        text = " ".join((ROOT / doc).read_text().split())
        assert not re.search(r"[Ww]indows(?:-latest)?(?: currently)? (?:builds|ships) CLAP only", text), doc


PARAM = re.compile(r'ParamDef \{[^}]*?name: b"([^"]+)",\s*min: ([-\d.]+),\s*max: ([-\d.]+),\s*default: ([-\d.]+)')
NUMBER = re.compile(r"([-+−]?)(\d+(?:\.\d+)?)\s*(k?)")


def _numbers(cell: str) -> list[float]:
    # "200..5k Hz" -> [200, 5000]; "2..18 kHz" -> [2000, 18000]; "±15 dB" -> [-15, 15]
    cell = re.sub(r"\([^)]*\)", "", cell).replace("–", "..").replace(",", "")
    all_k = "kHz" in cell
    sign = -1 if cell.strip().startswith("±") else None
    found = []
    for s, digits, k in NUMBER.findall(cell):
        value = float(digits) * (1000 if k or all_k else 1) * (-1 if s in ("-", "−") else 1)
        found += [-value, value] if sign else [value]
    return found


def _wrong_rows(page: str, source: str) -> tuple[list[str], int]:
    """Rows of a `| Param | Range | Default |` table that disagree with the plugin's ParamDef."""
    params = {name: tuple(map(float, rest)) for name, *rest in PARAM.findall(source)}
    wrong, checked, columns = [], 0, None
    for n, line in enumerate(page.splitlines(), 1):
        cells = [c.strip().strip("*`") for c in line.replace("\\|", "").strip().strip("|").split("|")]
        if not line.startswith("|"):
            columns = None
        elif "range" in (header := [c.lower() for c in cells]) and {"param", "name"} & set(header):
            columns = header
            name = header.index("param" if "param" in header else "name")
        elif columns and len(cells) == len(columns) and cells[name] in params:
            low, high, default = params[cells[name]]
            if not re.search(r"\.\.|–|±", cells[columns.index("range")]):
                continue  # a switch: the page names its positions, the code numbers them
            shown = _numbers(cells[columns.index("range")])
            start = _numbers(cells[columns.index("default")]) if "default" in columns else []
            scales = (1, 100) if "%" in line else (1,)
            if len(shown) == 2:
                checked += 1
                if not any(abs(shown[0] - low * s) + abs(shown[1] - high * s) < 0.01 * s for s in scales):
                    wrong.append(f"{n}: {cells[name]} is {low:g}..{high:g}, the page says {cells[columns.index('range')]}")
            if len(start) == 1 and not any(abs(start[0] - default * s) < 0.01 * s for s in scales):
                wrong.append(f"{n}: {cells[name]} starts at {default:g}, the page says {cells[columns.index('default')]}")
    return wrong, checked


def test_plugin_pages_give_the_ranges_and_defaults_of_the_code():
    wrong, checked = [], 0
    for page in sorted(ROOT.glob("effects/*/README.md")):
        rows, count = _wrong_rows(page.read_text(), (page.parent / "src/lib.rs").read_text())
        wrong += [f"{page.relative_to(ROOT)}:{row}" for row in rows]
        checked += count
    assert checked > 50, "the tables are no longer found: this check has stopped checking"
    assert wrong == []


def test_a_wrong_range_or_default_is_caught():
    source = 'ParamDef { id: 0, name: b"Mid Freq", min: 200.0, max: 5000.0, default: 1000.0, unit: "Hz" },'
    table = "| Param | Range | Default |\n|---|---|---|\n| Mid Freq | {} | {} |"
    assert _wrong_rows(table.format("200..5k Hz", "1 kHz"), source) == ([], 1)
    assert len(_wrong_rows(table.format("200..10000 Hz", "1000"), source)[0]) == 1
    assert len(_wrong_rows(table.format("200..5000 Hz", "700"), source)[0]) == 1
