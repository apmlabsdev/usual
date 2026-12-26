#!/usr/bin/env python3
"""Writes the licenses of everything inside the program: scripts/licenses.py <target> <out>"""
import json
import os
import re
import subprocess
import sys
from pathlib import Path

target, out_path = sys.argv[1], Path(sys.argv[2])
meta = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
        text=True,
    )
)
tree = subprocess.check_output(
    ["cargo", "tree", "--edges", "normal", "--prefix", "none", "--format", "{p}", "--locked", "--target", target],
    text=True,
)
used = {" ".join(line.split()[:2]) for line in tree.splitlines() if line.strip()}
pat = re.compile(r"^(LICEN[CS]E|COPYING|NOTICE|OFL|UFL)|(OFL|UFL|LICENSE)\.txt$", re.IGNORECASE)

chunks = []
count = 0
for pkg in sorted(meta["packages"], key=lambda p: p["name"]):
    if pkg["name"] == "usual" or f"{pkg['name']} v{pkg['version']}" not in used:
        continue
    count += 1
    chunks.append(f"==== {pkg['name']} {pkg['version']} ({pkg.get('license')}) {pkg.get('repository') or ''}\n")
    root = Path(pkg["manifest_path"]).parent
    for dirpath, _, filenames in os.walk(root):
        for fn in sorted(filenames):
            if pat.search(fn):
                p = Path(dirpath) / fn
                chunks.append(f"---- {fn}\n")
                chunks.append(p.read_text(encoding="utf-8", errors="replace") + "\n")

if count < 10:
    raise SystemExit(f"only {count} packages found")
out_path.write_text("".join(chunks), encoding="utf-8")
print(f"{count} packages")
