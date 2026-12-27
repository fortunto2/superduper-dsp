#!/usr/bin/env python3
"""Where the tree repeats itself and where a file has no place: four masks over a repository.

FIXED       decided facts (`scripts/entropy.toml`). `owned`: a name from a contract is typed by the code
            that owns it; hand-typed uses elsewhere are counted and the count may only fall.
            `copy`: a copy that has to exist, with its reason; the copies must stay byte-identical.
            `--check` exits 1 when a count differs from the recorded one (cargo test runs it).
CANDIDATES  suspicions, ranked, never a failure: a literal typed in several crates, two lists that
            share most of their items, files with the same bytes, the same file name in two folders,
            a doc nobody links to, a doc naming a path that is gone. The top of the list is where to ask the five questions (CLAUDE.md).

TREE        every file git would take has a named place (`place`), with who reads it and whose it is;
            `reader` and `ext` make two of those columns checked. Folder rules, maps that must list every
            file of a kind, paths a map names, banned kinds, depth, links, empty folders.

SCRATCH     work that outlived its scratch folder. git ignores `_work/`, so the masks above are blind there: a job
            worked on for days, outside git and its project, is told and never fails (it is this machine's state).

    python3 scripts/entropy.py            the four masks, top 25 candidates
    python3 scripts/entropy.py --check    exit 1 on any failure (the Stop gate, pre-commit and a test run it)
    python3 scripts/entropy.py --explain <path>   which place takes a path and which rules judge it
    python3 scripts/entropy.py --scratch          the scratch mask alone (a session-start hook prints it)
    python3 scripts/entropy.py --selftest         plant each known disorder, expect its refusal by name
    python3 scripts/entropy.py --init             a first data file for a repository that has none
    python3 scripts/entropy.py --top 60 [--also <dir>]   more candidates; --also adds a folder (a space)

The script knows no repository: everything about this one is its data file (`entropy.toml` or `scripts/entropy.toml`) (`[repo]`, `place`, ...).

Python because it is glue over `git ls-files` and regexes on about a thousand small files (under a second).
"""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from datetime import date
from itertools import combinations
from pathlib import Path

import tomllib

# git reads GIT_DIR, GIT_WORK_TREE and GIT_INDEX_FILE before `-C` and the working directory, and a
# pre-commit hook exports them: without this the sensor would list whatever repository the caller named.
GIT_ENV = {
    k: v
    for k, v in os.environ.items()
    if k not in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE")
}

# The data file is `entropy.toml` at the repository's root, or `scripts/entropy.toml` beside a copy of this
# script. The repo is the one this script sits in (`scripts/`), or, run from elsewhere (the canonical copy, a
# hook), the checkout we are in.
HERE = Path(__file__).resolve().parent.parent


def data_file(root: Path) -> Path | None:
    return next(
        (
            c
            for c in (Path("entropy.toml"), Path("scripts/entropy.toml"))
            if (root / c).is_file()
        ),
        None,
    )


REPO = (
    HERE
    if data_file(HERE)
    else Path(
        subprocess.run(
            ["git", "rev-parse", "--show-toplevel"],
            capture_output=True,
            text=True,
            env=GIT_ENV,
        ).stdout.strip()
        or "."
    )
)
CONFIG = data_file(REPO) or (
    Path("scripts/entropy.toml")
    if (REPO / "scripts").is_dir()
    else Path("entropy.toml")
)
CODE = (".rs", ".py", ".swift", ".ts", ".tsx", ".js", ".kt", ".go")
MEDIA = (".png", ".jpg", ".svg", ".m4a", ".wav", ".mp4", ".woff2")
TEXT = {
    ".rs",
    ".py",
    ".md",
    ".toml",
    ".json",
    ".js",
    ".ts",
    ".tsx",
    ".swift",
    ".html",
    ".css",
    ".sh",
    ".astro",
    ".mjs",
    ".cjs",
    ".jsx",
    ".kt",
    ".kts",
    ".tex",
    ".txt",
    ".yaml",
    ".yml",
    "",
}
WRITTEN = {
    *CODE,
    ".sh",
    ".mjs",
    ".md",
    ".toml",
    ".tsv",
    ".tex",
}  # typed by a person or an agent
CLIPS = {".mp4", ".mov", ".wav"}
STRING = re.compile(r'"((?:[^"\\\n]|\\.){4,80})"')
LIST = re.compile(r"\[((?:\s*\"[^\"\n]{1,40}\"\s*,?){3,})\s*\]")


OVERRIDES: list[
    str
] = []  # base values a repository's data file replaced: printed, never silent


def merge(base: dict, own: dict, at: str = "") -> dict:
    """`extends`: the base first, the repository's file over it. Tables merge key by key; lists are joined
    (the base's places first, since they name exact files, a repository row with the same glob in its stead;
    any other list: the repository's items, then every base item it did not repeat);
    a value the repository sets differently replaces the base's and is recorded in OVERRIDES. Nothing of the
    base is dropped without a line saying so."""
    out = dict(base)
    for k, v in own.items():
        b = base.get(k)
        if isinstance(b, dict) and isinstance(v, dict):
            out[k] = merge(b, v, f"{at}{k}.")
        elif k == "place" and isinstance(b, list):
            # the base names exact files: its rows go first, so a broad glob of the repository (`scripts/**`)
            # cannot take them; a repository row with the same glob replaces the base row
            mine = {q["glob"] for q in v}
            out[k] = [q for q in b if q["glob"] not in mine] + v
        elif isinstance(b, list) and isinstance(v, list):
            out[k] = v + [x for x in b if x not in v]
        else:
            if k in base and b != v:
                OVERRIDES.append(f"{at}{k}: base {b!r}, here {v!r}")
            out[k] = v
    return out


def load(path: Path, seen: tuple[Path, ...] = ()) -> dict:
    """A data file, with the file it `extends` (a path beside it) merged in first."""
    data = tomllib.loads(path.read_text())
    ext = data.pop("extends", None)
    if not ext:
        return data
    base = (path.parent / ext).resolve()
    if base in seen or not base.is_file():
        sys.exit(
            f"{path.name}: extends {ext}, which is {'a loop' if base in seen else 'not there'}"
        )
    return merge(load(base, (*seen, path.resolve())), data)


OS_JUNK = {".DS_Store", "Thumbs.db", "desktop.ini"}

LINKS: dict[
    Path, list[str]
] = {}  # links git would take, per root: the tree mask refuses them


def tracked(root: Path) -> list[Path]:
    # tracked, and what git does not know yet but would take: a new file is seen before its first commit
    cmd = [
        "git",
        "-C",
        str(root),
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ]
    out = subprocess.run(cmd, capture_output=True, text=True, env=GIT_ENV).stdout
    LINKS[root] = [f for f in out.split("\0") if f and (root / f).is_symlink()]
    # what the OS drops in every folder it shows (`.DS_Store`) is nobody's file: not part of the tree
    return [
        root / f
        for f in out.split("\0")
        if f and (root / f).is_file() and Path(f).name not in OS_JUNK
    ]


UNITS: tuple[
    str, ...
] = ()  # top folders whose children are units of code (`[repo] units`): crates, packages


def crate_of(rel: str) -> str:
    parts = rel.split("/")
    return "/".join(parts[:2]) if parts[0] in UNITS and len(parts) > 2 else parts[0]


def braces(line: str) -> int:
    """Net `{` on a line of Rust, not counting those inside a string, a char or a line comment."""
    bare = re.sub(r'"(?:\\.|[^"\\])*"|\'\\?.\'', "", line).split("//")[0]
    return bare.count("{") - bare.count("}")


def code_lines(path: Path, attrs: bool = False):
    """Rust code without comments and test items: (line number, text before any //).
    The item after `#[cfg(test)]` is left out: a block to its closing brace (by depth), else one line.
    Attribute lines are read only when asked (`attrs`): a contract's name may sit in one, a ranking of
    repeated literals does not want `#[serde(rename_all = "snake_case")]`."""
    try:
        text = path.read_text()
    except (UnicodeDecodeError, OSError):
        return
    pending, depth = False, 0
    for i, line in enumerate(text.splitlines(), 1):
        bare = line.strip()
        if depth:
            # a `}` in the first column closes the item whatever a multi-line string did to the count
            depth = 0 if line.rstrip() == "}" else max(depth + braces(line), 0)
            continue
        if bare.startswith("#[cfg(test)]"):
            pending = True
            continue
        if pending and not bare.startswith("#["):
            pending = False
            depth = max(braces(line), 0)
            continue
        if bare.startswith("//") or (bare.startswith("#[") and not attrs):
            continue
        yield i, line.split("//")[0]


def page_lines(path: Path):
    """A page's or script's lines without `//` comment lines."""
    try:
        text = path.read_text()
    except (UnicodeDecodeError, OSError):
        return
    for i, line in enumerate(text.splitlines(), 1):
        if not line.strip().startswith("//"):
            yield i, line


def fixed(
    files: list[Path], rules: list[dict], repo: dict
) -> tuple[list[str], set[str]]:
    # the code the ratchet reads: `[repo] code` (suffixes) under `[repo] code_under`; Rust in `src/` unless said
    rust = [
        f
        for f in files
        if f.suffix in repo.get("code", [".rs"])
        and repo.get("code_under", "/src/") in "/" + f.relative_to(REPO).as_posix()
    ]
    lines, names = [], set()
    for r in rules:
        names.add(r["name"].strip('"'))
        # `pages = true`: the rule also reads what engines ship as text beside their code (.js, .html, .css)
        pages = [
            f
            for f in files
            if r.get("pages")
            and f.suffix in (".js", ".html", ".css")
            and "/src/" in f.as_posix()
        ]
        uses = [
            f"{f.relative_to(REPO)}:{i}"
            for f in rust + pages
            if not f.relative_to(REPO).as_posix().startswith(r["owner"])
            for i, line in (
                code_lines(f, attrs=True) if f.suffix == ".rs" else page_lines(f)
            )
            # the name itself, not a longer one that starts with it (`.cache-old` for `.cache`); a name that ends
            # in punctuation (`brand/`, `unwrap_or(`) is a prefix and whatever follows is a use; every use on the line
            for _ in re.finditer(
                re.escape(r["name"])
                + (r"(?![\w-])" if re.search(r"\w$", r["name"]) else ""),
                line,
            )
        ]
        state = (
            "ok"
            if len(uses) == r["allowed"]
            else ("NEW COPY" if len(uses) > r["allowed"] else "LOWER THE NUMBER")
        )
        lines.append(
            f"{state:16} {r['name']:16} {len(uses):3} typed outside {r['owner']} (recorded {r['allowed']})"
        )
        if state != "ok":
            lines += [f"                   {u}" for u in uses]
    return lines, names


def long_functions(files: list[Path], repo: dict) -> list[str]:
    """`[repo] fn_lines`: no Rust function runs longer (from its `fn` line to the closing brace at the
    same indent). One recorded in `[repo] long` ("<file>::<name>" = lines) is known debt: it may only
    shrink. Rust only: the end of a function is found by indent, which rustfmt guarantees."""
    limit = repo.get("fn_lines")
    if not limit:
        return []
    known = {k: v for k, v in repo.get("long", {}).items() if "::" in k}
    seen, out = set(), []
    for f in files:
        if f.suffix != ".rs":
            continue
        rel = f.relative_to(REPO).as_posix()
        lines = f.read_text(errors="ignore").split("\n")
        names: dict[str, int] = defaultdict(
            int
        )  # a second `fn run` in one file (a method) is `run#2`
        i = 0
        while i < len(lines):
            m = re.match(r"^(\s*)(?:pub(?:\([a-z]+\))? )?(?:async )?fn (\w+)", lines[i])
            if m:
                end = next(
                    (j for j in range(i, len(lines)) if lines[j] == m.group(1) + "}"), i
                )
                names[m.group(2)] += 1
                nth = names[m.group(2)]
                key, n = (
                    f"{rel}::{m.group(2)}" + (f"#{nth}" if nth > 1 else ""),
                    end - i,
                )
                if n > limit:
                    seen.add(key)
                    if key not in known:
                        out.append(
                            f"{'LONG FUNCTION':16} {rel}:{i + 1} `{key.split('::')[1]}` is {n} lines (at most {limit}): split it"
                        )
                    elif n != known[key]:
                        state = "NEW COPY" if n > known[key] else "LOWER THE NUMBER"
                        out.append(
                            f"{state:16} {key} is {n} lines (recorded {known[key]})"
                        )
                i = end
            i += 1
    out += [
        f"{'LOWER THE NUMBER':16} {k} is under {limit} lines now: drop it from `[repo] long`"
        for k in known
        if k not in seen
    ]
    return out or [f"{'ok':16} no function over {limit} lines"]


def copies(rules: list[dict]) -> tuple[list[str], set[str]]:
    """A copy that has to exist (a vendored set, a fixture inside another package) is recorded with its
    reason; the check is that the copies still agree, so one cannot change alone."""
    lines, paths = [], set()
    for r in rules:
        paths.update(r["files"])
        digests = {
            hashlib.sha1((REPO / f).read_bytes()).hexdigest()
            if (REPO / f).is_file()
            else "missing"
            for f in r["files"]
        }
        state = "ok" if len(digests) == 1 and "missing" not in digests else "DRIFTED"
        lines.append(f"{state:16} copy kept: {' = '.join(r['files'])}  ({r['why']})")
    return lines, paths


def prose(files: list[Path], rule: dict) -> list[str]:
    """For a repository whose docs are English (`[cyrillic] allowed`): what is left in Cyrillic in a
    Markdown file is data that is Cyrillic by nature, and that count may only fall."""
    uses = [
        f"{f.relative_to(REPO)}:{i}"
        for f in files
        if f.suffix == ".md"
        for i, line in enumerate(f.read_text(errors="ignore").splitlines(), 1)
        if re.search("[\u0400-\u04ff]", line)
    ]
    state = (
        "ok"
        if len(uses) == rule["allowed"]
        else "NEW COPY"
        if len(uses) > rule["allowed"]
        else "LOWER THE NUMBER"
    )
    out = [
        f"{state:16} {'Cyrillic in .md':18} {len(uses)} lines (recorded {rule['allowed']})"
    ]
    return out + (
        [f"                     {u}" for u in uses] if state == "NEW COPY" else []
    )


def candidates(
    files: list[Path], known: set[str], kept: set[str], repo: dict
) -> list[tuple[float, str, str]]:
    global UNITS
    UNITS = tuple(repo.get("units", []))
    out = []
    rel = {
        f: f.relative_to(REPO).as_posix() if f.is_relative_to(REPO) else f.as_posix()
        for f in files
    }

    # 1. a path-like or key-like literal typed in the code of several crates
    where = defaultdict(set)
    for f in files:
        if (
            f.suffix in repo.get("code", [".rs"])
            and repo.get("code_under", "/src/") in "/" + rel[f]
        ):
            for _, line in code_lines(f) if f.suffix == ".rs" else page_lines(f):
                for s in STRING.findall(line):
                    # a path or a key, not a fragment of code between two strings, and not one command-line flag
                    if (
                        re.search(r"[/._-]", s)
                        and not re.search(r"[ {}%\\()\[\]=<>,;]", s)
                        and not s.startswith("-")
                        and s not in known
                    ):
                        where[s].add(rel[f])
    for s, fs in where.items():
        crates = {crate_of(f) for f in fs}
        if len(crates) > 1:
            out.append(
                (
                    len(crates) * 3 + len(fs) + min(len(s), 20) / 10,
                    "literal in several crates",
                    f'"{s}"  ' + ", ".join(sorted(fs)[:4]),
                )
            )
        elif len(fs) >= 4:
            out.append(
                (
                    len(fs) + min(len(s), 20) / 10,
                    "literal in many files",
                    f'"{s}"  {len(fs)} files of {next(iter(crates))}',
                )
            )

    # 2. two lists that share most of their items (Jaccard >= 0.6, at least 3 in common)
    lists = []
    for f in files:
        if f.suffix in (".rs", ".py", ".ts", ".swift") and "/tests/" not in rel[f]:
            try:
                text = f.read_text()
            except (UnicodeDecodeError, OSError):
                continue
            for m in LIST.finditer(text):
                items = frozenset(re.findall(r'"([^"\n]+)"', m.group(1)))
                if len(items) >= 3:
                    lists.append((rel[f], text.count("\n", 0, m.start()) + 1, items))
    for (fa, la, a), (fb, lb, b) in combinations(lists, 2):
        common = a & b
        # the flags every ffmpeg call starts with are not a shared list of anything
        if sum(not c.startswith("-") and len(c) > 1 for c in common) < 3:
            continue
        if fa != fb and len(common) >= 3 and len(common) / len(a | b) >= 0.6:
            out.append(
                (
                    len(common) * 2 * (2 if crate_of(fa) != crate_of(fb) else 1),
                    "two lists, same items",
                    f"{fa}:{la} ~ {fb}:{lb}  {sorted(common)[:6]}",
                )
            )

    # 3. the same bytes twice; 4. the same file name in two folders. A snapshot (`[repo] snapshots`, globs:
    # an approved release kept with the files it was made from) is a copy on purpose and is left out.
    frozen = [glob_re(g) for g in repo.get("snapshots", [])]
    by_hash, by_name = defaultdict(list), defaultdict(list)
    for f in files:
        if any(rx.match(rel[f]) for rx in frozen):
            continue
        if f.stat().st_size > 200:
            by_hash[hashlib.sha1(f.read_bytes()).hexdigest()].append(rel[f])
        if f.name not in (
            "README.md",
            "mod.rs",
            "lib.rs",
            "main.rs",
            "Cargo.toml",
            "engine.toml",
            "index.html",
            "Package.swift",
            ".gitignore",
            "plan.md",
            "spec.md",
        ):
            by_name[f.name].append(rel[f])
    for same in by_hash.values():
        if len(same) > 1 and not set(same) <= kept:
            out.append((10 + len(same), "same bytes", ", ".join(same[:4])))
    for same in by_name.values():
        # a module and the test file named after it are a convention, not a suspicion
        in_src = any("/src/" in x for x in same)
        same = [
            x
            for x in same
            if not (in_src and "/tests/" in x)
            and x.rsplit("/", 1)[-1]
            not in ("package.json", "tsconfig.json", "pnpm-lock.yaml")
        ]
        if len({str(Path(s).parent) for s in same}) > 1 and len(same) <= 4:
            out.append((3 + len(same), "same file name", ", ".join(same)))

    # 6. a doc that names a path of this repo that is gone (a move that was not tidied everywhere)
    tracked = set(rel.values())
    folders = {str(a) for t in tracked for a in Path(t).parents}
    tops = tuple(sorted({t.split("/")[0] + "/" for t in tracked if "/" in t}))
    as_written, maps = tuple(repo.get("as_written", [])), repo.get("maps", [])
    for f in files:
        # plans stay as written; a map's gone path is a failure of the tree mask, not a suspicion
        if (
            f.suffix == ".md"
            and not (as_written and rel[f].startswith(as_written))
            and rel[f] not in maps
        ):
            out += [
                (7, "doc names a path that is gone", f"{rel[f]}:{i}  {name}")
                for i, name in gone_paths(f, tracked, folders, tops)
            ]

    # 5. a doc that nothing links to (who reads it?)
    corpus = {
        f: f.read_text(errors="ignore")
        for f in files
        if f.suffix in TEXT and f.stat().st_size < 400_000
    }
    for f in files:
        if (
            rel[f].startswith("docs/")
            and f.suffix == ".md"
            and not any(f.name in t for g, t in corpus.items() if g != f)
        ):
            out.append((6, "doc nobody links to", rel[f]))
    return sorted(out, reverse=True)


def glob_re(glob: str) -> re.Pattern:
    """`*` stays inside one folder, `**` crosses folders."""
    out = ""
    for part in re.split(r"(\*\*|\*)", glob):
        out += ".*" if part == "**" else "[^/]*" if part == "*" else re.escape(part)
    return re.compile(out + r"\Z")


def text_under(path: Path) -> str:
    """A reader's text: the file, or every text file under the folder."""
    files = (
        [path]
        if path.is_file()
        else [f for f in path.rglob("*") if f.is_file() and f.suffix in TEXT]
    )
    return "".join(
        f.read_text(errors="ignore") for f in files if f.stat().st_size < 400_000
    )


def gone_paths(
    f: Path, known: set[str], folders: set[str], tops: tuple[str, ...]
) -> list[tuple[int, str]]:
    """Paths of this repo a Markdown file names in backticks that are not there (a move not tidied
    everywhere). Another repository's path is written `<repo>:<path>` and is not ours to check."""
    out = []
    for i, line in enumerate(f.read_text(errors="ignore").splitlines(), 1):
        for name in re.findall(r"`([^`\s]+)`", line):
            name = re.sub(r":\d+$", "", name).rstrip(
                "/.,:;"
            )  # `file.rs:12` names file.rs
            if (
                name.startswith(tops)
                and not re.search(r"[<>*{}$…|#:]", name)
                and name not in known
                and name not in folders
                and not (REPO / name).exists()
            ):
                out.append((i, name))
    if not out:
        return out
    # a path git ignores (a local config, a build output) is there on one machine and not on another:
    # the answer must not depend on the checkout
    names = "\n".join(n for _, n in out)
    cmd = ["git", "-C", str(REPO), "check-ignore", "--stdin"]
    ignored = set(
        subprocess.run(
            cmd, input=names, capture_output=True, text=True, env=GIT_ENV
        ).stdout.split("\n")
    )
    return [(i, n) for i, n in out if n not in ignored]


def tree(files: list[Path], config: dict) -> tuple[list[str], list[str]]:
    """The tree mask. Failures name the file and the rule; suspicions: a folder that holds one file,
    a folder whose names mix `-` and `_`."""
    places, folders, maps, crowded = (
        config["place"],
        config.get("folder", []),
        config.get("listed", []),
        config.get("crowded", []),
    )
    repo = config.get("repo", {})
    # kept as made: neither depth nor crowding judged
    written = tuple(repo.get("as_written", []))
    banned, flat = repo.get("banned", {}), repo.get("flat", 30)
    theirs = [glob_re(g) for g in repo.get("theirs", [])]
    deep, docs_deep = repo.get("deep", 8), repo.get("docs_deep", 3)
    file_lines = repo.get(
        "file_lines", 0
    )  # no module of ours runs longer; 0 = not checked
    pats = [(glob_re(p["glob"]), p) for p in places]
    taken: list[list[Path]] = [[] for _ in pats]
    bad, soft = [], []
    by_dir: dict[str, list[str]] = defaultdict(list)
    foreign: set[Path] = set()
    place_of: dict[Path, dict] = {}
    for f in files:
        r = f.relative_to(REPO).as_posix()
        i = next((i for i, (rx, _) in enumerate(pats) if rx.match(r)), None)
        if i is None:
            bad.append(
                f"NO PLACE  {r}: name its place in {CONFIG} (five questions first) or move it"
            )
            continue
        taken[i].append(f)
        p = pats[i][1]
        place_of[f] = p
        kind = (
            ".env"
            if f.name.startswith(".env") and not f.name.endswith(".example")
            else f.suffix
        )
        if kind in banned and not any(rx.match(r) for rx in theirs):
            bad.append(
                f"NOT IN GIT  {r}: {banned[kind]} does not enter this repository"
            )
        if (
            r.count("/") > deep or (r.startswith("docs/") and r.count("/") > docs_deep)
        ) and not (written and r.startswith(written)):
            bad.append(
                f"TOO DEEP  {r}: docs go {docs_deep} folders down at most, anything else {deep}"
            )
        if "ext" in p and f.suffix not in p["ext"]:
            bad.append(
                f"WRONG KIND  {r}: `{p['glob']}` takes only {' '.join(p['ext'])}"
            )
        side = p.get("with")
        if (
            side
            and f.suffix != side
            and f.name != "README.md"
            and not f.with_suffix(side).exists()
        ):
            bad.append(
                f"NO SIDECAR  {r}: files in `{p['glob']}` carry a `{side}` beside them"
            )
        if file_lines and p["whose"] != "foreign" and f.suffix in CODE:
            # a module recorded in `[repo] long` ("<file>" = lines) is known debt: it may not grow
            n, debt = (
                f.read_text(errors="ignore").count("\n"),
                repo.get("long", {}).get(r),
            )
            if n > file_lines and (debt is None or n > debt):
                bad.append(
                    f"LONG FILE  {r}: {n} lines (at most {file_lines}"
                    + (f", recorded {debt}" if debt else "")
                    + "): split the module"
                )
            elif debt is not None and n <= file_lines:
                bad.append(
                    f"LONG FILE  {r}: under {file_lines} lines now, drop it from `[repo] long`"
                )
        if p["whose"] == "foreign":
            foreign.add(f)
        else:
            by_dir[str(Path(r).parent)].append(f.name)
    rels = [f.relative_to(REPO).as_posix() for f in files]
    # `reader`: the code or page the `who` column means. It has to exist and to name each file of the
    # place (by name, stem or folder), so "who reads it" is checked, not taken on trust.
    for got, (_, p) in zip(taken, pats, strict=False):
        if "reader" not in p or not got:
            continue
        reader = REPO / p["reader"]
        if not reader.exists():
            bad.append(
                f"NO SUCH READER  `{p['glob']}`: its reader {p['reader']} is gone"
            )
            continue
        text = text_under(reader)
        bad += [
            f"READER SILENT  {f.relative_to(REPO).as_posix()}: {p['reader']} does not name it"
            for f in got
            if f != reader
            and not any(k in text for k in (f.name, f.stem, f.parent.name))
        ]
    # a folder with no file at all: left behind by a move, or made and never filled. What git ignores
    # (build output, caches) is not walked: it is not part of the tree.
    skip = {".git", *repo.get("skip_folders", [])}
    cmd = [
        "git",
        "-C",
        str(REPO),
        "ls-files",
        "-z",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
    ]
    listed_ignored = subprocess.run(
        cmd, check=False, capture_output=True, text=True, env=GIT_ENV
    ).stdout
    ignored = {x.rstrip("/") for x in listed_ignored.split("\0") if x.endswith("/")}
    # a submodule not checked out (a fresh worktree or clone) is an empty folder git knows as a gitlink
    staged = subprocess.run(
        ["git", "-C", str(REPO), "ls-files", "-s"],
        capture_output=True,
        text=True,
        env=GIT_ENV,
    ).stdout
    ignored |= {
        ln.split("\t", 1)[1] for ln in staged.splitlines() if ln.startswith("160000 ")
    }
    seen, filled = [], set()
    for root, dirs, names in os.walk(REPO):
        r = Path(root).relative_to(REPO).as_posix()
        here = "" if r == "." else r + "/"
        # a link to a folder is content: os.walk lists it with the folders, and it is not walked
        linked = any((Path(root) / d).is_symlink() for d in dirs)
        # a folder that holds only what git ignores (a build cache, `.wrangler/`) or other checkouts
        # (`.claude/worktrees/`, with branches nobody merged yet) is not empty: removing it would delete them
        holds_unseen = any(
            here + d in ignored or d in skip or (Path(root) / d / ".git").exists()
            for d in dirs
        )
        dirs[:] = [
            d
            for d in dirs
            if d not in skip
            and here + d not in ignored
            and not (Path(root) / d).is_symlink()
            and not (
                Path(root) / d / ".git"
            ).exists()  # another repository (a submodule) keeps its own order
        ]
        if here:
            seen.append(r)
            if names or linked or holds_unseen:
                filled.update([r, *(str(a) for a in Path(r).parents)])
    empty = [r for r in sorted(seen) if r not in filled]
    if empty:
        cmd = ["git", "-C", str(REPO), "check-ignore", "--stdin"]
        gone = subprocess.run(
            cmd,
            check=False,
            input="\n".join(e + "/" for e in empty),
            capture_output=True,
            text=True,
            env=GIT_ENV,
        ).stdout
        bad += [
            f"EMPTY FOLDER  {r}/: nothing in it; remove it"
            for r in empty
            if r + "/" not in gone.split("\n")
        ]
    # a link git would take is refused unless the repo names it (`[repo] links`: one file under several names)
    bad += [
        f"LINK  {r}: a link is not tracked here (name it in `[repo] links` if it is meant)"
        for r in LINKS.get(REPO, [])
        if r not in repo.get("links", [])
    ]
    # a base's place (`optional = true`) names a file most repositories have, not one this one must
    bad += [
        f"EMPTY PLACE  `{p['glob']}` takes no file: drop the rule"
        for got, (_, p) in zip(taken, pats, strict=False)
        if not got and not p.get("optional")
    ]
    bad += [
        f"MISSING  {need}: every repository here holds one (`[repo] required`)"
        for need in repo.get("required", [])
        if not (REPO / need).is_file()
    ]
    every = {
        "/".join(r.split("/")[:n]) for r in rels for n in range(1, r.count("/") + 1)
    }
    for rule in folders:
        rx = glob_re(rule["each"])
        hit = sorted(d for d in every if rx.match(d))
        bad += [
            f"NO {rule['has']}  {d}/: every `{rule['each']}` holds one"
            for d in hit
            if not (REPO / d / rule["has"]).is_file()
        ]
        bad += [
            f"EMPTY PLACE  folder rule `{rule['each']}` matches nothing: drop it"
        ] * (not hit and not rule.get("optional"))
    for rule in maps:
        rx, text = glob_re(rule["each"]), (REPO / rule["in"]).read_text()
        for r in rels:
            if rx.match(r) and r != rule["in"]:
                name = (
                    Path(r).parent.name + "/"
                    if rule.get("by") == "folder"
                    # a path relative to the map's folder; a map at the root keeps the whole path
                    else os.path.relpath(r, Path(rule["in"]).parent)
                )
                before = (
                    r"(?<![\w.-])" if rule.get("by") == "folder" else r"(?<![\w./-])"
                )
                after = "" if rule.get("by") == "folder" else r"(?![\w-])"
                if not re.search(before + re.escape(name) + after, text):
                    bad.append(f"NOT LISTED  {r}: {rule['in']} does not name `{name}`")
    # the maps people navigate by: a path one of them names has to be there, and every owner of the
    # fixed mask has to be in one of them (the owner table and the ratchet say the same thing)
    known = set(rels)
    parents = {str(a) for t in known for a in Path(t).parents}
    tops = tuple(sorted({t.split("/")[0] + "/" for t in known if "/" in t}))
    mapped = [REPO / m for m in repo.get("maps", []) if (REPO / m).is_file()]
    for m in mapped:
        bad += [
            f"GONE PATH  {m.relative_to(REPO).as_posix()}:{i}  names `{name}`, which is not there"
            for i, name in gone_paths(m, known, parents, tops)
        ]
    atlas = "".join(m.read_text(errors="ignore") for m in mapped)
    if mapped:
        owners = sorted({r["owner"].rstrip("/") for r in config.get("owned", [])})
        bad += [
            f"OWNER NOT IN MAP  {o}: a contract's owner that {' / '.join(repo['maps'])} does not name"
            for o in owners
            if not any(k in atlas for k in (o, "/" + Path(o).name, "::" + Path(o).stem))
        ]
    # a picture, a sound or a font that no text names: by its file name, or by its name without the
    # render's suffix (`-dark`, `-light`, `-1280` are renders of one named sheet or page). The sensor's
    # own files do not count as a reader.
    ours = [f for f in files if f not in foreign]
    words = "".join(
        f.read_text(errors="ignore")
        for f in ours
        if f.suffix in TEXT | set(repo.get("text", []))
        and f.suffix
        and f.stat().st_size < 400_000
        and f.parent / f.stem != REPO / CONFIG.with_suffix("")
    )
    for f in ours:
        if (
            f.suffix in MEDIA
            and not any(
                k in words
                for k in (
                    f.name,
                    re.sub(r"-(dark|light|\d{3,4})$", "", f.stem),
                    f"{f.parent.name}/*{f.suffix}",  # a folder read as a set: `patterns/*.svg`
                    # or the words the place says name its set (a file no place takes has none: NO PLACE says so)
                    place_of.get(f, {}).get("named_as", "\0"),
                )
            )
        ):
            bad.append(
                f"NO READER  {f.relative_to(REPO).as_posix()}: no file names it; say where it is shown, or it is not part of the tree"
            )
    bad = sorted(set(bad))
    over = {c["dir"]: c["allowed"] for c in crowded}
    # material kept as it was written (`[repo] as_written`) keeps its own folders, however full
    for d, names in by_dir.items():
        if written and (d + "/").startswith(written):
            continue
        if len(names) > over.get(d, flat):
            bad.append(
                f"CROWDED  {d}/: {len(names)} files in one flat folder (at most {over.get(d, flat)}): group them by what they do"
            )
        elif d in over and len(names) < over[d]:
            bad.append(
                f"LOWER  {d}/ holds {len(names)} now: record it in `crowded` ({over[d]} there), or drop the line at {flat}"
            )
    dirs = set(by_dir)
    own, kept_as_is = (
        tuple(repo.get("own_layout", [])),
        tuple(repo.get("as_written", [])),
    )
    for d, names in sorted(by_dir.items()):
        kids = [x for x in dirs if x.startswith(d + "/")]
        # only where we choose the layout: a crate, a package, a skill, a project and a plan track have theirs
        ours_ = (
            bool(own)
            and d.startswith(own)
            and not (kept_as_is and d.startswith(kept_as_is))
            and d.count("/") != 1
        )
        if ours_ and len(names) == 1 and not kids:
            soft.append(f"one file in a folder: {d}/{names[0]}")
        for ext in {Path(n).suffix for n in names}:
            stems = [
                Path(n).stem for n in names if Path(n).suffix == ext and n[0].islower()
            ]
            if any("-" in s for s in stems) and any("_" in s for s in stems):
                soft.append(
                    f"names mix `-` and `_` among `{ext or 'no extension'}` files: {d}/"
                )
    return bad, soft


def scratch(root: Path, config: dict) -> list[str]:
    """Jobs in a scratch folder (`[scratch] dirs`) that stopped being scratch: written on `days` different days of
    the last `within`, with `files` hand-written files or `clips` media files of 3 MB or more. A checkout of its own,
    a link (the job already lives elsewhere) and a path in `[scratch.stays]` ("<path>" = "why") are not counted."""
    rule = config.get("scratch", {})
    skip = set(config.get("repo", {}).get("skip_folders", [])) - set(
        rule.get("dirs", [])
    )
    stays = {(root / p).as_posix() for p in rule.get("stays", {})}
    since = time.time() - rule.get("within", 14) * 86400
    told = []
    for job in sorted(j for d in rule.get("dirs", []) for j in (root / d).glob("*/")):
        if job.is_symlink() or job.parent.is_symlink():
            continue
        made, clips, days = 0, 0, set()
        for at, dirs, names in os.walk(job):
            if at in stays or ".git" in dirs or ".git" in names:
                dirs[:] = []
                continue
            dirs[:] = [d for d in dirs if d not in skip]
            for name in names:
                kind = Path(name).suffix.lower()
                if kind not in WRITTEN and kind not in CLIPS:
                    continue
                s = (Path(at) / name).lstat()
                if s.st_mtime < since or (kind in CLIPS and s.st_size < 3 << 20):
                    continue
                made, clips = made + (kind in WRITTEN), clips + (kind in CLIPS)
                days.add(date.fromtimestamp(s.st_mtime))
        if len(days) >= rule.get("days", 3) and (
            made >= rule.get("files", 10) or clips >= rule.get("clips", 3)
        ):
            told.append(
                f"OUTLIVED SCRATCH  {job.relative_to(root).as_posix()}: {len(days)} days of work, {made} written files, {clips} clips "
                f"outside git: move it to its project, or say why it stays ([scratch.stays] in {CONFIG})"
            )
    return told


def scratch_missed() -> list[str]:
    """The scratch mask on planted jobs: only the one worked on for days, in no other home, is told."""
    rule = {"scratch": {"dirs": ["_work"], "stays": {"_work/kept": "why"}}}
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        for job, days in (("film", 3), ("test", 1), ("kept", 3), ("clone", 3)):
            (root / "_work" / job).mkdir(parents=True)
            for i in range(12):
                f = root / "_work" / job / f"s{i}.py"
                f.touch()
                at = time.time() - i % days * 86400
                os.utime(f, (at, at))
        (root / "_work/clone/.git").mkdir()
        (root / "_work/moved").symlink_to(root / "_work/film")
        told = [line.split()[2] for line in scratch(root, rule)]
    return [] if told == ["_work/film:"] else [f"scratch mask told {told}"]


def selftest(config: dict) -> int:
    """The tree mask on known-bad cases: plant each, expect its refusal by name, take every plant away.
    A rule that cannot fail is not a rule (two of these were first written so that they could not).
    The repo's own plants are `[selftest] plant` in the data file; the ones below hold in any repo."""
    plants = dict(config.get("selftest", {}).get("plant", {}))
    plants |= {
        "zz-selftest/x.txt": "NO PLACE",
        "zz-selftest-kind/a.txt": "WRONG KIND",
        "zz-selftest-reader/a.md": "NO SUCH READER",
        "zz-selftest-silent/qq7x.md": "READER SILENT",
        "zz-selftest-map.md": "GONE PATH",
        "zz-selftest-empty/": "EMPTY FOLDER",
        "zz-selftest-kind/long.py": "LONG FILE",
        "zz-selftest-kind/debt.py": "LONG FILE",  # recorded debt that grew
        "zz-selftest-base/a.zzb": "NOT IN GIT",  # a kind only the base bans
        "zz-selftest-listed/qq8y.md": "NOT LISTED",  # a map at the root names the whole path
    }
    trial = dict(config)
    trial["place"] = [
        {
            "glob": "zz-selftest-kind/*",
            "who": "selftest",
            "whose": "tool",
            "ext": [".md", ".py"],
        },
        {
            "glob": "zz-selftest-reader/*",
            "who": "selftest",
            "whose": "tool",
            "reader": "zz-selftest-gone.rs",
        },
        {
            "glob": "zz-selftest-silent/*",
            "who": "selftest",
            "whose": "tool",
            "reader": str(CONFIG),
        },
        {"glob": "zz-selftest-map.md", "who": "selftest", "whose": "tool"},
        {"glob": "zz-selftest-listed/*", "who": "selftest", "whose": "tool"},
    ] + config["place"]
    # the map at the root names `zz-selftest-listed/qq8x.md` (listed) and not `qq8y.md` (refused)
    trial["listed"] = [
        *config.get("listed", []),
        {"each": "zz-selftest-listed/*.md", "in": "zz-selftest-map.md"},
    ]
    trial["repo"] = dict(
        config.get("repo", {}),
        file_lines=30,
        maps=[*config.get("repo", {}).get("maps", []), "zz-selftest-map.md"],
        long={**config.get("repo", {}).get("long", {}), "zz-selftest-kind/debt.py": 35},
    )
    # `extends`: the base's rules survive the repository's file (a kind it bans, a file it requires, a list
    # item the repository did not repeat); a base place no file takes is not an empty place
    base = {
        "place": [
            {"glob": "zz-selftest-base/*", "who": "selftest", "whose": "tool"},
            {
                "glob": "zz-selftest-never/*",
                "who": "selftest",
                "whose": "tool",
                "optional": True,
            },
        ],
        "repo": {
            "banned": {".zzb": "a kind the selftest base bans"},
            "required": ["zz-selftest-required.md"],
            "skip_folders": ["zz-selftest-base-only"],
        },
    }
    # two functions of one name in one file are two debts, not one key written twice
    two = REPO / "zz-selftest-two.rs"
    two.write_text(("fn run() {\n" + "    x;\n" * 3 + "}\n") * 2)
    said = long_functions([two], {"fn_lines": 2})
    two.unlink()
    keyed = (
        len({re.sub(r"^.*`(\S+)`.*$", r"\1", x) for x in said if "LONG FUNCTION" in x})
        == 2
    )
    kept = len(OVERRIDES)
    trial = merge(base, trial)
    del OVERRIDES[kept:]
    merged_ok = "zz-selftest-base-only" in trial["repo"].get(
        "skip_folders", []
    ) and any(p["glob"] == "zz-selftest-base/*" for p in trial["place"])
    made: list[Path] = []

    # a folder rule and a reader that is gone name the folder or the place, every other refusal the file
    def named(rel: str, label: str) -> str:
        own_file = label in (
            "NO PLACE",
            "NO SIDECAR",
            "NO READER",
        ) or not label.startswith("NO ")
        return rel.rstrip("/") if own_file else str(Path(rel).parent)

    try:
        for rel in plants:
            p = REPO / rel
            for parent in reversed([q for q in p.parents if not q.exists()]):
                parent.mkdir()
                made.append(parent)
            if rel.endswith("/"):
                p.mkdir()
            else:
                p.write_text(
                    "selftest\n" * (40 if p.name in ("long.py", "debt.py") else 1)
                )
            made.append(p)
        top = next(
            f.relative_to(REPO).parts[0]
            for f in tracked(REPO)
            if len(f.relative_to(REPO).parts) > 1 and not f.name.startswith("zz-")
        )
        (REPO / "zz-selftest-map.md").write_text(
            f"`{top}/zz-selftest-gone.rs`\n`zz-selftest-listed/qq8x.md`\n"
        )
        for extra in ("zz-selftest-listed/qq8x.md", "zz-selftest-listed/.DS_Store"):
            (REPO / extra).write_text("selftest\n")
            made.append(REPO / extra)
        for held in (
            "zz-selftest-held",
            "zz-selftest-held/wt",
            "zz-selftest-held/wt/.git",
        ):
            (REPO / held).mkdir()
            made.append(REPO / held)
        link = REPO / "zz-selftest-link"
        link.symlink_to(CONFIG)
        made.append(link)
        plants["zz-selftest-link"] = "LINK"
        bad, _ = tree(tracked(REPO), trial)
        missed = [
            f"{rel} was not refused as {label}"
            for rel, label in plants.items()
            if not any(b.startswith(label) and named(rel, label) in b for b in bad)
        ]
        missed += ["a base list item was dropped by the merge"] * (not merged_ok)
        missed += ["two functions of one name share a debt key"] * (not keyed)
        missed += [
            f"{what} was not refused" if "optional" not in what else f"{what}"
            for what, ok in (
                (
                    "a file the base requires",
                    any(b.startswith("MISSING  zz-selftest-required.md") for b in bad),
                ),
                (
                    "an optional base place (refused as empty)",
                    not any("zz-selftest-never" in b for b in bad),
                ),
                (
                    "a file the root map names (refused as not listed)",
                    not any("qq8x" in b for b in bad),
                ),
                (
                    "a folder that holds only another checkout (refused as empty)",
                    not any("zz-selftest-held" in b for b in bad),
                ),
                (
                    "the OS's .DS_Store (refused)",
                    not any(".DS_Store" in b for b in bad),
                ),
            )
            if not ok
        ]
    finally:
        for p in reversed(made):
            p.rmdir() if p.is_dir() and not p.is_symlink() else p.unlink()
    missed += scratch_missed()
    print(
        "\n".join(missed)
        or f"selftest ok: {len(plants)} planted disorders, each refused by name"
    )
    return 1 if missed else 0


def explain(path: str, files: list[Path], config: dict) -> int:
    """Which place takes a path and which rules judge it: the answer to "where does this go and why"."""
    p = Path(path).resolve() if Path(path).exists() else REPO / path
    r = p.relative_to(REPO).as_posix()
    place = next((q for q in config["place"] if glob_re(q["glob"]).match(r)), None)
    if place is None:
        print(f"{r}\n  no place takes it. Places in the same folder:")
        print(
            "\n".join(
                f"    {q['glob']}  ({q['who']})"
                for q in config["place"]
                if q["glob"].startswith(r.split("/")[0])
            )
            or "    none: a new top folder is one `place` line"
        )
    else:
        print(
            f"{r}\n  place   `{place['glob']}`\n  read by {place['who']}"
            + (
                f" (checked against {place['reader']})"
                if "reader" in place
                else " (not checked: the place has no `reader`)"
            )
        )
        print(
            f"  whose   {place['whose']}"
            + "".join(f"\n  {k:7} {place[k]}" for k in ("ext", "with") if k in place)
        )
    up = ["/".join(r.split("/")[:n]) for n in range(1, r.count("/") + 1)]
    for rule in config.get("folder", []):
        print(
            "".join(
                f"  folder  {d}/ must hold {rule['has']}\n"
                for d in up
                if glob_re(rule["each"]).match(d)
            ),
            end="",
        )
    for rule in config.get("listed", []):
        if glob_re(rule["each"]).match(r):
            print(f"  listed  {rule['in']} must name it")
    said = [b for b in tree(files, config)[0] if r in b]
    print(
        "\n".join("  FAILS   " + b for b in said)
        or (
            "  ok      nothing is refused about it"
            if place
            else "  FAILS   NO PLACE once the file is there"
        )
    )
    return 1 if said or place is None else 0


def init() -> int:
    """A first data file for a repository that has none: it extends the shared base (copied beside the
    script, like the script), one place per top-level name the base does not already take, and today's
    crowded folders and long modules recorded as debt. It passes at once; the work is replacing each `**`
    and each "?" with what is true."""
    target = REPO / CONFIG
    if target.exists():
        print(f"{CONFIG} is already there")
        return 1
    here = Path(__file__).resolve().parent
    source = next(
        (
            c
            for c in (
                here / "entropy-base.toml",
                here.parent / "templates/entropy-base.toml",
            )
            if c.is_file()
        ),
        None,
    )
    base_copy = REPO / "scripts/entropy-base.toml"
    if source and source.resolve() != base_copy.resolve():
        base_copy.parent.mkdir(exist_ok=True)
        base_copy.write_bytes(source.read_bytes())
    base = load(base_copy) if base_copy.is_file() else {"place": [], "repo": {}}
    taken = [glob_re(p["glob"]) for p in base["place"]]
    files = [f.relative_to(REPO).as_posix() for f in tracked(REPO)]
    files += [CONFIG.as_posix()] * (
        CONFIG.as_posix() not in files
    )  # the file being written is one of them
    tops: dict[str, bool] = {}
    for r in files:
        if not any(rx.match(r) for rx in taken):
            tops[r.split("/")[0]] = "/" in r
    rows = [
        f'  {{ glob = "{name}/**", who = "?", whose = "?" }},'
        if folder
        else f'  {{ glob = "{name}", who = "?", whose = "tool" }},'
        for name, folder in sorted(tops.items())
    ]
    flat, limit = base["repo"].get("flat", 30), base["repo"].get("file_lines", 0)
    by_dir: dict[str, int] = defaultdict(int)
    foreign = [glob_re(p["glob"]) for p in base["place"] if p["whose"] == "foreign"]
    for r in files:
        if not any(
            rx.match(r) for rx in foreign
        ):  # another party's files do not crowd a folder of ours
            by_dir[str(Path(r).parent)] += 1
    crowded = [
        f'{{ dir = "{d}", allowed = {n} }}'
        for d, n in sorted(by_dir.items())
        if n > flat
    ]
    long = [
        f'"{r}" = {n}'
        for r in files
        if limit
        and not any(rx.match(r) for rx in foreign)
        and Path(r).suffix in CODE
        and (n := (REPO / r).read_text(errors="ignore").count("\n")) > limit
    ]
    for line in long_functions([REPO / r for r in files], {**base["repo"], "long": {}}):
        if m := re.match(r"LONG FUNCTION\s+(\S+):\d+ `([\w#]+)` is (\d+) lines", line):
            long.append(f'"{m[1]}::{m[2]}" = {m[3]}')
    ext = (
        base_copy.relative_to((REPO / CONFIG).parent)
        if base_copy.is_relative_to((REPO / CONFIG).parent)
        else base_copy
    )
    text = "# The structure sensor's data (scripts/entropy.py). First match wins: narrow each `**`, answer each `?`.\n"
    text += (
        f'extends = "{ext.as_posix()}"   # the shared base: what every repository holds; only this repository\'s own rules below\n\n'
        if base_copy.is_file()
        else ""
    )
    text += (
        "place = [\n"
        + "\n".join(sorted(rows, key=lambda r: "**" in r))
        + "\n]\nfolder = []\nlisted = []\n"
        + f"crowded = [{', '.join(crowded)}]\nowned = []\n\n[repo]\nmaps = []\n"
        + (
            f"links = {json.dumps(sorted(LINKS[REPO]))}   # links git tracks today: name why, or remove them\n"
            if LINKS.get(REPO)
            else ""
        )
        + (
            "\n[repo.long]   # modules over the line limit today: debt that may not grow\n"
            + "\n".join(long)
            + "\n"
            if long
            else ""
        )
    )
    target.parent.mkdir(exist_ok=True)
    target.write_text(text)
    print(f"wrote {CONFIG}: run --check, then narrow the places")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true")
    ap.add_argument(
        "--selftest",
        action="store_true",
        help="plant known-bad files and expect each refusal",
    )
    ap.add_argument(
        "--explain",
        metavar="PATH",
        help="which place takes a path and which rules judge it",
    )
    ap.add_argument("--top", type=int, default=25)
    ap.add_argument("--also", type=Path, action="append", default=[])
    ap.add_argument(
        "--init",
        action="store_true",
        help="write a first data file for this repository",
    )
    ap.add_argument(
        "--scratch", action="store_true", help="only jobs that outlived scratch"
    )
    args = ap.parse_args()
    if args.init:
        return init()
    config = load(REPO / CONFIG)
    told = scratch(REPO, config)
    if args.scratch:
        print("\n".join(told))
        return 0
    files = tracked(REPO)
    if args.selftest:
        return selftest(config)
    if args.explain:
        return explain(args.explain, files, config)
    lines, known = fixed(files, config.get("owned", []), config.get("repo", {}))
    more, kept = copies(config.get("copy", []))
    lines += more + (prose(files, config["cyrillic"]) if "cyrillic" in config else [])
    lines += long_functions(files, config.get("repo", {}))
    # another party's files (place `whose = "foreign"`) are not ours to tidy: they stay out of the suspicions
    foreign = [glob_re(p["glob"]) for p in config["place"] if p["whose"] == "foreign"]
    unplaced, odd = tree(files, config)
    own = [
        f
        for f in files
        if not any(rx.match(f.relative_to(REPO).as_posix()) for rx in foreign)
    ]
    found = candidates(own, known, kept, config.get("repo", {}))
    found = sorted(found + [(6.0, "tree", line) for line in odd], reverse=True)
    # the suspicions as one number: it may fall; a rise is looked at before it is recorded
    if "suspicions" in config:
        was = config["suspicions"]["recorded"]
        state = (
            "ok"
            if len(found) == was
            else "NEW SUSPICION"
            if len(found) > was
            else "LOWER THE NUMBER"
        )
        lines.append(
            f"{state:16} {'suspicions':16} {len(found):3} ranked candidates (recorded {was}): run without --check, fix the new one or record it"
        )
    lines += [f"{'ok':16} base overridden: {o}" for o in OVERRIDES]
    print("FIXED (a count may only fall)")
    print("\n".join("  " + line for line in lines))
    bad = any(not line.startswith(("ok", " ")) for line in lines)
    print(f"\nTREE ({len(files)} files, {len(config['place'])} places)")
    print(
        "\n".join("  " + line for line in unplaced)
        or "  ok  every file has a named place"
    )
    bad = bad or bool(unplaced)
    if told:  # told, never a failure: what git ignores differs from machine to machine
        print("\nSCRATCH\n" + "\n".join("  " + line for line in told))
    if args.check:
        return 1 if bad else 0
    if args.also:
        for extra in args.also:
            files += tracked(extra.resolve())
        found = sorted(
            candidates(files, known, kept, config.get("repo", {}))
            + [(6.0, "tree", line) for line in odd],
            reverse=True,
        )
    print(f"\nCANDIDATES (ranked, {len(found)} in all; top {args.top})")
    for score, kind, what in found[: args.top]:
        print(f"  {score:5.1f}  {kind:26} {what[:210]}")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
