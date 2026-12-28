#!/usr/bin/env python3
"""Compares what Orson says about models (engine/src/models.rs) with the current figures.

Prices come from models.dev, which collects what makers publish. Intelligence comes from
the Epoch Capabilities Index by Epoch AI, https://epoch.ai/benchmarks/eci, CC BY 4.0.
Changes nothing. Also lists good new models Orson doesn't know yet.

    python3 scripts/models.py                      get the figures from the web
    python3 scripts/models.py prices.json eci.csv  use copies
"""
import csv, io, json, re, sys, urllib.request
from pathlib import Path

def read(at, url):
    if len(sys.argv) > at: return Path(sys.argv[at]).read_text()
    return urllib.request.urlopen(urllib.request.Request(url, headers={"user-agent": "models-check"}), timeout=40).read().decode()
prices = json.loads(read(1, "https://models.dev/api.json"))
index = {r["Display name"]: float(r["eci"]) for r in csv.DictReader(io.StringIO(read(2, "https://epoch.ai/data/eci_scores.csv"))) if r["eci"]}

# Written differently there.
THERE = {"Qwen3.8 27B": "Qwen 3.8 27B", "Gemma 4 31B": "Gemma 4 31B IT", "Mistral 5 Flash": "Mistral 5 Flash Preview", "Hy4": "Tencent Hy4"}
plain = lambda s: re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")
# The maker's own price, not what somebody else sells it for.
MAKERS = ["anthropic", "openai", "google", "xai", "meta", "moonshotai", "zai", "z-ai", "deepseek", "alibaba", "mistral", "tencent", "tencent-tokenhub", "thinkingmachines"]
cost = {}
for m in [m for m in MAKERS if m in prices]:
    for id, x in prices[m]["models"].items():
        if "cost" in x: cost.setdefault(plain(id.split("/")[-1]), (x["cost"]["input"], x["cost"]["output"]))
smart = {plain(re.sub(r"^Claude ", "", n)): v for n, v in index.items()}

known = [(i, n, float(e), float(a), float(b)) for i, n, e, a, b in re.findall(r'^    k\("([^"]+)", "([^"]+)", ([\d.]+), \d, ([\d.]+), ([\d.]+),', Path(__file__).parent.parent.joinpath("engine/src/models.rs").read_text(), re.M)]
wrong = 0
for id, name, eci, i, o in known:
    now, price = smart.get(plain(THERE.get(name, name))) or smart.get(plain(id)), cost.get(plain(id))
    if now is None or abs(now - eci) > 0.06: wrong += 1; print(f"{name}: intelligence is {eci} here and {now} at Epoch")
    if price is None: print(f"{name}: no price to compare {i}/{o} with")
    elif max(abs(price[0] - i), abs(price[1] - o)) > 0.006: wrong += 1; print(f"{name}: ${i}/{o} here, ${price[0]}/{price[1]} now")
have = {plain(THERE.get(n, n)) for _, n, *_ in known}
new = sorted(((v, n) for n, v in index.items() if v >= 157 and plain(re.sub(r"^Claude ", "", n)) not in have), reverse=True)
print(f"\n{len(known)} models, {wrong} out of date. Not known to Orson yet: {', '.join(f'{n} ({v:g})' for v, n in new) or 'nothing notable'}")
