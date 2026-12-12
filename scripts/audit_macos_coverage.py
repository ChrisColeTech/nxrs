#!/usr/bin/env python3
"""Audit the macOS port coverage in docs/43-MACOS-PORT-PLAN-PART-2.md.

Read-only. Prints the census, then diffs the document's inventory tables against a
fresh scan of the tree. Exits non-zero when a host-cfg site (or a shell-gated file)
is not accounted for in the document, when a row names a file that is gone, or when
a row's site count differs from the tree.

    python3 scripts/audit_macos_coverage.py

No arguments: the paths are fixed to this checkout. Standard library only.
"""

from __future__ import annotations

import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src"
DOC = ROOT / "docs" / "43-MACOS-PORT-PLAN-PART-2.md"

# The six patterns the plan uses for "host-gated". The alternation is scanned with
# finditer (maximal, non-overlapping), so `std::os::windows` is one site, not two.
HOST_RE = re.compile(
    r"cfg\(windows\)|cfg\(unix\)|cfg\(target_os|windows_sys|windows::|std::os::windows"
)
LINUX_RE = re.compile(r'cfg\(\s*target_os\s*=\s*"linux"\s*\)')

DISPOSITIONS = {
    "portable",
    "new macos.rs sibling",
    "rewrite",
    "out of scope",
}

ROW_RE = re.compile(r"^\|\s*`?(src/[^`|]+\.rs)`?\s*\|")


def rs_files() -> list[Path]:
    out: list[Path] = []
    for base, _dirs, files in os.walk(SRC):
        for name in files:
            if name.endswith(".rs"):
                out.append(Path(base) / name)
    return sorted(out)


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8", errors="replace")


def census(files: list[Path]) -> dict[str, int]:
    sites: dict[str, int] = {}
    for path in files:
        text = read(path)
        n = sum(1 for _ in HOST_RE.finditer(text))
        if n:
            sites[path.relative_to(ROOT).as_posix()] = n
    return sites


def linux_only(files: list[Path]) -> set[str]:
    return {
        p.relative_to(ROOT).as_posix()
        for p in files
        if LINUX_RE.search(read(p))
    }


def resolve_mod(base: Path, name: str) -> list[Path]:
    """Candidates for `mod name;` declared in `base` (a lib.rs/main.rs or mod.rs)."""
    here = base.parent
    return [here / f"{name}.rs", here / name / "mod.rs"]


def shell_gated(files: list[Path]) -> dict[str, str]:
    """Files reachable only through a cfg-gated `mod`/`#[path]`/`include!`.

    These carry no host pattern inside, so the six-pattern census cannot see them:
    os/src/desk.rs and front/src/window_linux.rs are the two that matter most.
    """
    found: dict[str, str] = {}
    cfg_re = re.compile(r"#\[cfg\((.*?)\)\]")
    mod_re = re.compile(r"^\s*(?:pub\s+)?mod\s+([a-zA-Z0-9_]+)\s*;")
    path_re = re.compile(r'#\[path\s*=\s*"([^"]+)"\]')
    inc_re = re.compile(r'include!\("([^"]+)"\)')

    def attributes(lines: list[str], i: int) -> str:
        """The contiguous `#[...]`/comment/blank lines directly above line i."""
        out: list[str] = []
        j = i - 1
        while j >= 0:
            s = lines[j].strip()
            if not s or s.startswith("//"):
                j -= 1
                continue
            if s.startswith("#["):
                out.append(s)
                j -= 1
                continue
            break
        return "\n".join(reversed(out))

    def host_specific(expr: str) -> bool:
        """A gate that hides the file from macOS or selects a non-Darwin backend."""
        if "test" in expr:
            return False
        # `not(target_os = "emscripten")` keeps the file on macOS: not an exclusion.
        if re.search(r'not\(\s*(?:all\()?\s*[^)]*emscripten', expr):
            return False
        return bool(re.search(r"windows|unix|target_os|target_env|macos|linux|emscripten", expr))

    for path in files:
        lines = read(path).splitlines()
        for i, line in enumerate(lines):
            window = attributes(lines, i)

            inc = inc_re.search(line)
            if inc:
                cfg = cfg_re.search(window)
                if cfg and host_specific(cfg.group(1)):
                    target = (path.parent / inc.group(1)).resolve()
                    if target.is_file():
                        found[target.relative_to(ROOT).as_posix()] = (
                            f"{path.relative_to(ROOT).as_posix()}:{i + 1} include!"
                        )
                continue

            mod = mod_re.match(line)
            if not mod:
                continue
            cfg = cfg_re.search(window)
            if not cfg or not host_specific(cfg.group(1)):
                continue
            pat = path_re.search(window)
            if pat:
                target = (path.parent / pat.group(1)).resolve()
                if target.is_file():
                    found[target.relative_to(ROOT).as_posix()] = (
                        f"{path.relative_to(ROOT).as_posix()}:{i + 1} mod {mod.group(1)}"
                    )
                continue
            for target in resolve_mod(path, mod.group(1)):
                if target.is_file():
                    found[target.relative_to(ROOT).as_posix()] = (
                        f"{path.relative_to(ROOT).as_posix()}:{i + 1} mod {mod.group(1)}"
                    )
                    break
    return found


def parse_doc() -> tuple[dict[str, tuple[int, str]], dict[str, int]]:
    """Return (inventory rows -> (sites, disposition), extended rows -> sites)."""
    if not DOC.is_file():
        return {}, {}
    rows: dict[str, tuple[int, str]] = {}
    extended: dict[str, int] = {}
    section = ""
    for line in read(DOC).splitlines():
        if line.startswith("#"):
            section = line.lower()
        m = ROW_RE.match(line)
        if not m:
            continue
        cells = [c.strip().strip("`") for c in line.strip().strip("|").split("|")]
        path = cells[0]
        if not path.startswith("src/"):
            continue
        sites = 0
        if len(cells) > 1:
            digits = re.search(r"\d+", cells[1])
            sites = int(digits.group()) if digits else 0
        if "extended" in section or "shell-gated" in section:
            extended[path] = sites
        else:
            disposition = cells[3] if len(cells) > 3 else ""
            rows[path] = (sites, disposition)
    return rows, extended


def main() -> int:
    files = rs_files()
    sites = census(files)
    linux = linux_only(files)
    gated = shell_gated(files)

    print("nxrs macOS coverage audit")
    print(f"  root                 {ROOT}")
    print(f"  .rs files under src  {len(files)}")
    print(f"  host-gated files     {len(sites)}")
    print(f"  host-cfg sites       {sum(sites.values())}")
    print(f"  Linux-only files     {len(linux)}")
    print(f"  union (host + linux) {len(set(sites) | linux)}")
    print(f"  shell-gated extra    {len(set(gated) - set(sites))}")
    print(f"  document             {DOC}")

    rows, extended = parse_doc()
    if not rows:
        print("\nNo inventory table found yet (document missing or not written).")
        print("Tree census above is authoritative.")
        return 1

    print(f"  inventory rows       {len(rows)}")
    print(f"  extended rows        {len(extended)}")

    problems: list[str] = []

    for path, n in sorted(sites.items()):
        if path not in rows:
            problems.append(f"UNACCOUNTED  {path} ({n} sites)")
        elif rows[path][0] != n:
            problems.append(
                f"SITES        {path}: doc {rows[path][0]}, tree {n}"
            )

    for path in sorted(rows):
        if path not in sites:
            if (ROOT / path).is_file():
                problems.append(f"NOT HOST-GATED {path}: in the doc's 118 but not in the census")
            else:
                problems.append(f"MISSING FILE {path}: doc row, no file")

    for path in sorted(linux):
        if path not in rows:
            problems.append(f"UNACCOUNTED LINUX {path}")

    for path in sorted(set(gated) - set(sites)):
        if path not in extended:
            problems.append(f"UNACCOUNTED EXTENDED {path} ({gated[path]})")

    for path in sorted(extended):
        if path not in gated:
            if (ROOT / path).is_file():
                problems.append(f"NOT SHELL-GATED {path}: doc row, but no cfg-gated mod/path/include")
            else:
                problems.append(f"MISSING FILE {path}: extended doc row, no file")

    for path, (n, disposition) in sorted(rows.items()):
        if disposition and not any(
            disposition == d or disposition.startswith(d + " ") for d in DISPOSITIONS
        ):
            problems.append(f"DISPOSITION  {path}: {disposition!r}")

    print("\nUnaccounted / mismatched:")
    if problems:
        for p in problems:
            print(f"  {p}")
    else:
        print("  0 unaccounted; 0 site mismatches")

    print("\nPer crate (host-gated files / sites):")
    by_crate: dict[str, list[int]] = {}
    for path, n in sites.items():
        crate = path.split("/")[1]
        acc = by_crate.setdefault(crate, [0, 0])
        acc[0] += 1
        acc[1] += n
    for crate, (count, n) in sorted(by_crate.items(), key=lambda kv: -kv[1][1]):
        print(f"  {crate:<12} {count:>3} files {n:>4} sites")

    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
