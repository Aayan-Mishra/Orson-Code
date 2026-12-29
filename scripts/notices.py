#!/usr/bin/env python3
"""Writes THIRD-PARTY.txt: the licenses of everything that ships inside the app on this kind of computer.
scripts/release.sh runs it too, because each system needs some libraries of its own.

Fails if something with a license that could restrict Orson's own code sneaks in.
Run it after adding or updating a library: python3 scripts/notices.py
"""
import json, os, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
os.chdir(ROOT)
FINE = {"MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "0BSD", "Unlicense", "CC0-1.0", "BSL-1.0", "Unicode-3.0", "Unicode-DFS-2016", "OFL-1.1", "CDLA-Permissive-2.0"}
# Fine to use unchanged in any app: only changes to the library's own files must be shared.
FILE_LEVEL = {"MPL-2.0"}

def allowed(expr):
    """Can we pick licenses from this expression that are all fine? OR needs one side, AND both."""
    expr = expr.replace("/", " OR ").strip()
    parts, depth, cur = [], 0, ""
    for tok in re.findall(r"\(|\)|\bOR\b|[^()\s]+|\s+", expr):
        depth += (tok == "(") - (tok == ")")
        if tok == "OR" and depth == 0: parts.append(cur); cur = ""
        else: cur += tok
    parts.append(cur)
    def every(p):
        p = p.strip()
        if p.startswith("(") and p.endswith(")") and p.count("(") == 1: return allowed(p[1:-1])
        if " OR " in p and "(" in p: return all(allowed(x.strip().strip("()")) for x in re.split(r"\bAND\b", p))
        return all(x.strip().strip("()") in FINE | FILE_LEVEL for x in re.split(r"\bAND\b", p))
    return any(every(p) for p in parts)

def texts(folder):
    out = []
    for f in sorted(Path(folder).iterdir()):
        if f.is_file() and re.match(r"(licen[cs]e|copying|notice|unlicense|ofl)", f.name, re.I) and f.suffix not in (".js", ".ts"):
            out.append(f.read_text(errors="replace").strip())
    return out

items = []
host = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout.split("host: ")[1].split()[0]
meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", host], capture_output=True, text=True, check=True).stdout)
pkgs, nodes = {p["id"]: p for p in meta["packages"]}, {n["id"]: n for n in meta["resolve"]["nodes"]}
todo, seen = [p["id"] for p in meta["packages"] if p["name"] in ("orson-code", "orson-cli", "orson-hands")], set()
while todo:  # Only what's linked in: build and test tools don't ship.
    i = todo.pop()
    if i in seen: continue
    seen.add(i)
    todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
for i in seen:
    p = pkgs[i]
    if p["source"]: items.append((p["name"], p["version"], p["license"] or "", p["repository"] or "", texts(Path(p["manifest_path"]).parent)))

lock = json.loads(Path("package-lock.json").read_text())["packages"]
for path, p in lock.items():
    if not path or p.get("dev") or p.get("devOptional") or not Path(path).exists(): continue
    j = json.loads((Path(path) / "package.json").read_text()); repo = j.get("repository") or ""
    items.append((j["name"], j["version"], p.get("license") or j.get("license") or "", repo if isinstance(repo, str) else repo.get("url", ""), texts(path)))
# Copied in as pictures, so npm doesn't list them.
items += [("lucide (icons)", "", "ISC", "https://github.com/lucide-icons/lucide", [(ROOT / "ui/src/icons/LICENSE").read_text()] if Path("ui/src/icons/LICENSE").exists() else []),
          ("@lobehub/icons-static-svg (agent logos)", "", "MIT", "https://github.com/lobehub/lobe-icons", [(ROOT / "ui/src/logos/LICENSE").read_text()] if Path("ui/src/logos/LICENSE").exists() else [])]

bad = [i for i in items if not i[2] or not allowed(i[2])]
items.sort(key=lambda i: (i[0].lower(), i[1]))
bytext = {}
for n, v, l, r, t in items:
    for x in t or [f"(No license file included. Declared license: {l}. See {r})"]: bytext.setdefault(x, []).append(f"{n} {v}".strip())
with open("THIRD-PARTY.txt", "w", encoding="utf-8") as f:
    f.write("Orson Code includes the libraries below. Thank you to everyone who made them.\nAgent names and logos are trademarks of their owners. Orson Code isn't affiliated with or endorsed by them.\n\nThe intelligence scores of models are based on the Epoch Capabilities Index by Epoch AI, https://epoch.ai/benchmarks/eci,\nused under CC BY 4.0, https://creativecommons.org/licenses/by/4.0/. Orson turns the index into a score out of 5.\n\n")
    for n, v, l, r, _ in items: f.write(f"{n} {v}  {l}  {r}\n".replace("   ", "  "))
    for x, who in bytext.items(): f.write("\n" + "=" * 78 + "\n" + ", ".join(who) + "\n" + "-" * 78 + "\n" + x + "\n")
count = {}
for i in items: count[i[2]] = count.get(i[2], 0) + 1
for l, n in sorted(count.items(), key=lambda x: -x[1]): print(f"{n:4} {l}")
print(len(items), "libraries;", sum(not i[4] for i in items), "without a license file;", "file-level copyleft:", [i[0] for i in items if any(m in i[2] for m in FILE_LEVEL)])
if bad: print("CHECK THESE:", [(i[0], i[2]) for i in bad]); sys.exit(1)
