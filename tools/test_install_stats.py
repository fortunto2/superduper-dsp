"""Install counts: every reporter sends one well-formed event to a mock endpoint, and the
opt-out sends nothing at all.

Reporters: installer/linux/install.sh, the macOS .pkg stats postinstall (rendered from
installer/macos/build_pkg.sh), scripts/get-piano-pack.sh and `sdsp-bus setup`. The
PowerShell pieces (get-piano-pack.ps1, send-stats.ps1, superduper.iss) cannot run here; they
get the static checks at the bottom. The plugins themselves make no network calls.

    python3 -m pytest tools/test_install_stats.py
"""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
URL = "https://analytics.superduperai.co/e"
SOURCE = "superduper-dsp"
PLATFORMS = {"macos", "windows", "linux"}  # superduper-analytics src/schema.ts Platform
REPORTERS = [
    "installer/linux/install.sh",
    "installer/macos/build_pkg.sh",
    "installer/windows/send-stats.ps1",
    "scripts/get-piano-pack.sh",
    "scripts/get-piano-pack.ps1",
    "tools/sdsp-bus/src/setup.rs",
]


class Mock:
    """A local stand-in for the ingest: records every POST body."""

    def __init__(self) -> None:
        self.bodies: list[dict] = []
        outer = self

        class H(BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                n = int(self.headers.get("content-length", 0))
                outer.bodies.append(json.loads(self.rfile.read(n)))
                self.send_response(204)
                self.end_headers()

            def log_message(self, *a) -> None:
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), H)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_port}/e"

    def events(self) -> list[dict]:
        return [e for b in self.bodies for e in b["events"]]


@pytest.fixture
def mock():
    m = Mock()
    yield m
    m.server.shutdown()


def env(mock: Mock, tmp: Path, **extra: str) -> dict:
    e = {k: v for k, v in os.environ.items() if k not in ("SDSP_NO_STATS", "SDSP_STATS_OUT")}
    e.update(HOME=str(tmp / "home"), SDSP_STATS_URL=mock.url, **extra)
    (tmp / "home").mkdir(exist_ok=True)
    return e


def well_formed(ev: dict, name: str) -> None:
    """What superduper-analytics' Event schema accepts, and nothing that identifies anyone."""
    assert ev["source"] == SOURCE and ev["name"] == name
    assert ev["platform"] in PLATFORMS
    assert set(ev) <= {"source", "platform", "name", "version", "props"}, ev
    assert all(isinstance(v, str) and len(v) <= 200 for v in ev.get("props", {}).values())
    assert len(ev.get("version", "")) <= 32


# --- install.sh ----------------------------------------------------------------------


def release(tmp: Path) -> Path:
    rel = tmp / "SuperDuperDSP-9.9.9-linux-x64"
    (rel / "clap").mkdir(parents=True)
    (rel / "clap" / "SuperDuperFoo.clap").write_text("x")
    (rel / "vst3" / "SuperDuperFoo.vst3").mkdir(parents=True)
    for f in ("installer/linux/install.sh", "scripts/get-piano-pack.sh"):
        (rel / Path(f).name).write_text((ROOT / f).read_text())
    return rel


def install(rel: Path, e: dict, *args: str) -> subprocess.CompletedProcess:
    e = dict(e, CLAP_DIR=str(rel.parent / "c"), VST3_DIR=str(rel.parent / "v"))
    return subprocess.run(["bash", str(rel / "install.sh"), *args], env=e, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, check=True)


def test_install_sh_counts_once(mock, tmp_path):
    install(release(tmp_path), env(mock, tmp_path), "--no-piano")
    [ev] = mock.events()
    well_formed(ev, "install_completed")
    assert ev["platform"] == "linux" and ev["version"] == "9.9.9"
    assert ev["props"] == {"formats": "clap+vst3", "salamander_taken": "no", "agent": "no"}


def test_install_sh_installs_and_removes_the_agent_tools(mock, tmp_path, sdsp_bus):
    """0.21.2 shipped the MCP gateway on macOS only; the Linux tarball now carries it."""
    rel, e, home = release(tmp_path), env(mock, tmp_path), tmp_path / "home"
    e.pop("XDG_DATA_HOME", None)
    (rel / "agent" / "bin").mkdir(parents=True)
    for tool in ("sdsp-bus", "sdsp-chain"):
        shutil.copy2(sdsp_bus, rel / "agent" / "bin" / tool)
    shutil.copytree(ROOT / "agent-skills/skills/sdsp-mix", rel / "agent" / "skills" / "sdsp-mix")
    (home / ".claude").mkdir(parents=True)
    install(rel, e, "--no-piano")
    server = json.loads((home / ".claude.json").read_text())["mcpServers"]["superduper-bus"]
    assert Path(server["command"]).samefile(home / ".local/bin/sdsp-bus")
    assert (home / ".claude/skills/sdsp-mix/SKILL.md").is_file()
    assert {ev["name"]: ev["props"].get("agent", ev["props"].get("clients")) for ev in mock.events()} == {
        "mcp_registered": "claude-code", "install_completed": "yes"}

    install(rel, e, "--uninstall")
    assert "superduper-bus" not in (home / ".claude.json").read_text()
    assert not (home / ".local/bin/sdsp-bus").is_symlink() and not (home / ".claude/skills/sdsp-mix").exists()
    install(rel, e, "--no-piano", "--no-agent")
    assert "superduper-bus" not in (home / ".claude.json").read_text()


def test_every_installer_carries_the_agent_tools():
    """One staging script, called by all three release jobs, and an installer that uses its output."""
    workflow = (ROOT / ".github/workflows/release.yml").read_text()
    assert workflow.count("bash scripts/stage_agent_tools.sh") == 3
    iss = (ROOT / "installer/windows/superduper.iss").read_text()
    assert re.search(r"dist\\agent\\\*.*Components: agent", iss) and re.search(r"sdsp-bus\.exe' setup.*runasoriginaluser", iss)


@pytest.mark.parametrize("how", ["env", "flag"])
def test_install_sh_opt_out_sends_nothing(mock, tmp_path, how):
    e = env(mock, tmp_path, **({"SDSP_NO_STATS": "1"} if how == "env" else {}))
    install(release(tmp_path), e, "--no-piano", *(["--no-stats"] if how == "flag" else []))
    assert mock.bodies == []


# --- get-piano-pack.sh ---------------------------------------------------------------


def piano(tmp: Path, e: dict, present: bool) -> subprocess.CompletedProcess:
    pack = tmp / "sfz" / "SalamanderGrandPiano"
    pack.mkdir(parents=True)
    if present:
        (pack / "Salamander Grand Piano V3.sfz").write_text("x")
    e = dict(e, SUPERDUPER_PIANO_ROOT=str(tmp / "sfz"))
    return subprocess.run(["bash", str(ROOT / "scripts/get-piano-pack.sh")], env=e, capture_output=True, text=True)


@pytest.mark.parametrize(("present", "result", "code"), [(True, "present", 0), (False, "failed", 1)])
def test_piano_sh_reports_result(mock, tmp_path, present, result, code):
    assert piano(tmp_path, env(mock, tmp_path), present).returncode == code
    [ev] = mock.events()
    well_formed(ev, "pack_downloaded")
    assert ev["props"] == {"pack": "salamander-grand-v3", "result": result}


def test_piano_sh_opt_out_sends_nothing(mock, tmp_path):
    assert piano(tmp_path, env(mock, tmp_path, SDSP_NO_STATS="1"), True).returncode == 0
    assert mock.bodies == []


# --- macOS .pkg stats postinstall ----------------------------------------------------


def pkg_stats_script(tmp: Path) -> tuple[Path, Path]:
    """Render the stats postinstall exactly as build_pkg.sh writes it, markers in `tmp`."""
    text = (ROOT / "installer/macos/build_pkg.sh").read_text()
    block = re.search(r'^scriptd="\$WORK/scripts-stats".*?^STATS$', text, re.S | re.M)
    assert block, "stats block moved in build_pkg.sh"
    marks = tmp / "marks"
    script = tmp / "render.sh"
    script.write_text(block.group(0))
    subprocess.run(["bash", "-c", f'WORK="{tmp}" V=9.9.9 STATS_DIR="{marks}" ; set -e; source "{script}"'], check=True)
    return tmp / "scripts-stats" / "postinstall", marks


def test_pkg_stats_counts_chosen_parts(mock, tmp_path):
    post, marks = pkg_stats_script(tmp_path)
    marks.mkdir()
    for m in ("clap", "au", "agent"):
        (marks / m).touch()
    (marks / "mcp.json").write_text(json.dumps({"source": SOURCE, "platform": "macos", "name": "mcp_registered",
                                                "version": "9.9.9", "props": {"clients": "cursor"}}))
    subprocess.run(["bash", str(post)], env=env(mock, tmp_path), check=True)
    done, mcp = mock.events()
    well_formed(done, "install_completed")
    well_formed(mcp, "mcp_registered")
    assert done["props"] == {"formats": "clap+au", "salamander_taken": "no", "agent": "yes"}
    assert not marks.exists(), "markers are removed after the count"


def test_pkg_stats_opt_out_sends_nothing(mock, tmp_path):
    post, marks = pkg_stats_script(tmp_path)
    marks.mkdir()
    (marks / "clap").touch()
    subprocess.run(["bash", str(post)], env=env(mock, tmp_path, SDSP_NO_STATS="1"), check=True)
    assert mock.bodies == []


# --- sdsp-bus setup ------------------------------------------------------------------


@pytest.fixture(scope="module")
def sdsp_bus() -> Path:
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    subprocess.run(["cargo", "build", "-j2", "-p", "sdsp-bus"], cwd=ROOT, check=True, capture_output=True)
    return target / "debug" / "sdsp-bus"


def bus_setup(bus: Path, e: dict, *args: str) -> None:
    subprocess.run([str(bus), "setup", "--no-skills", *args], env=e, check=True, capture_output=True)


def test_bus_setup_counts_clients(mock, tmp_path, sdsp_bus):
    e = env(mock, tmp_path)
    (tmp_path / "home" / ".cursor").mkdir(parents=True)
    bus_setup(sdsp_bus, e)
    [ev] = mock.events()
    well_formed(ev, "mcp_registered")
    assert ev["props"] == {"clients": "cursor"}


@pytest.mark.parametrize("how", ["env", "dry-run", "uninstall"])
def test_bus_setup_sends_nothing_when_told(mock, tmp_path, sdsp_bus, how):
    e = env(mock, tmp_path, **({"SDSP_NO_STATS": "1"} if how == "env" else {}))
    bus_setup(sdsp_bus, e, *({"env": [], "dry-run": ["--dry-run"], "uninstall": ["--uninstall"]}[how]))
    assert mock.bodies == []


def test_bus_setup_defers_to_installer(mock, tmp_path, sdsp_bus):
    out = tmp_path / "mcp.json"
    bus_setup(sdsp_bus, env(mock, tmp_path, SDSP_STATS_OUT=str(out)))
    assert mock.bodies == []
    well_formed(json.loads(out.read_text()), "mcp_registered")


@pytest.mark.skipif(os.geteuid() == 0, reason="root ignores folder permissions")
def test_pkg_agent_postinstall_hands_over_the_client_count(tmp_path, sdsp_bus):
    """The marker folder belongs to root, setup runs as the user: 0.23.0 lost every macOS count there.

    The real script, its fixed paths moved into tmp_path. The stub sudo closes the marker
    folder only while a command runs as "the user", which is what root's 0755 folder does to
    one, and opens it again for the lines root runs itself (the mv). Run as root, chmod stops
    nobody and the test proves nothing, so it is skipped there.
    """
    text = (ROOT / "installer/macos/build_pkg.sh").read_text()
    post = re.search(r"<<'EOF2'\n(.*?)^EOF2$", text, re.S | re.M)
    assert post, "agent postinstall moved in build_pkg.sh"
    app, marks, stubs = tmp_path / "app", tmp_path / "superduper-dsp-install", tmp_path / "stubs"
    script = post.group(1)
    for old, new in {"/Library/Application Support/SuperDuperDSP": app, "/usr/local/bin": tmp_path / "bin",
                     "/tmp/superduper-": f"{tmp_path}/superduper-"}.items():
        assert old in script, old
        script = script.replace(old, str(new))
    (app / "bin").mkdir(parents=True)
    shutil.copy2(sdsp_bus, app / "bin" / "sdsp-bus")
    stubs.mkdir()
    for name, body in {"stat": "echo someone", "xattr": "exit 0",
                       "sudo": f'[ "$1" = -u ] && shift 2; [ "$1" = -H ] && shift\n'
                               f'chmod 555 "{marks}"; "$@"; code=$?; chmod 755 "{marks}"; exit $code'}.items():
        (stubs / name).write_text(f"#!/bin/bash\n{body}\n")
        (stubs / name).chmod(0o755)
    home = tmp_path / "home"
    (home / ".cursor").mkdir(parents=True)
    e = {k: v for k, v in os.environ.items() if k not in ("SDSP_NO_STATS", "SDSP_STATS_OUT")}
    e.update(HOME=str(home), PATH=f"{stubs}:{e['PATH']}", SDSP_STATS_URL="http://127.0.0.1:9/e")
    subprocess.run(["bash", "-c", script], env=e, check=True)
    assert "superduper-bus" in (home / ".cursor/mcp.json").read_text()
    ev = json.loads((marks / "mcp.json").read_text())
    well_formed(ev, "mcp_registered")
    assert ev["props"] == {"clients": "cursor"}
    assert not list(tmp_path.glob("superduper-mcp.*")), "no stray file is left behind"


# --- what cannot run here ------------------------------------------------------------


@pytest.mark.parametrize("path", REPORTERS)
def test_every_reporter_agrees_on_endpoint_source_and_opt_out(path):
    text = (ROOT / path).read_text()
    assert URL in text and SOURCE in text and "SDSP_NO_STATS" in text and "SDSP_STATS_URL" in text


def test_windows_installer_box_is_ticked_and_piano_quiet():
    iss = (ROOT / "installer/windows/superduper.iss").read_text()
    task = re.search(r'^Name: "stats";.*$', iss, re.M)
    assert task and "unchecked" not in task.group(0)
    assert re.search(r"send-stats\.ps1.*Tasks: stats", iss)
    assert re.search(r"SDSP_NO_STATS='1'.*get-piano-pack\.ps1.*Tasks: piano", iss)


def test_plugins_make_no_network_calls():
    """The rule: plugins never call home. No HTTP client crate and no URL to the ingest in them."""
    for crate in (ROOT / "effects").iterdir():
        toml = crate / "Cargo.toml"
        if toml.exists():
            assert not re.search(r"^(reqwest|ureq|hyper|attohttpc|isahc)\b", toml.read_text(), re.M), crate
        for src in crate.glob("src/**/*.rs"):
            assert "analytics.superduperai.co" not in src.read_text(), src
