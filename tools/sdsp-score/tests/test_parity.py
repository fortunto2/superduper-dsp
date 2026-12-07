"""The checked-in parity fixtures still say what the Python arrange core makes.

`crates/soundtrack/tests/parity.rs` holds the Rust port to the same files, so
both sides answer to one recording. Regenerate on purpose with
`uv run python scripts/parity_fixtures.py`.
"""

import importlib.util
import json
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("parity_fixtures", HERE.parent / "scripts" / "parity_fixtures.py")
pf = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pf)


@pytest.mark.parametrize("name", sorted(pf.CASES))
def test_fixture_matches_the_python(name):
    path = pf.OUT / f"{name}.json"
    assert path.exists(), f"{path} missing: run scripts/parity_fixtures.py"
    want = json.loads(path.read_text())
    got = json.loads(json.dumps(pf.fixture(name), ensure_ascii=False))
    assert got == want
