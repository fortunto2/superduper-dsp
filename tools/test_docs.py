"""Counts typed by hand in the documents against the lists they count."""
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def test_the_marketplace_entry_counts_no_skills():
    # a typed count is wrong after the next skill; agent-skills/README.md lists them by name
    text = json.dumps(json.loads((ROOT / ".claude-plugin/marketplace.json").read_text()))
    assert not re.findall(r"\b\d+ (?:agent )?skills\b", text)
