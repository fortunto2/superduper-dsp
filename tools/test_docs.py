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
