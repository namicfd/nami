#!/usr/bin/env python3
"""Compare a cargo-mutants baseline with the spike's runs. Throwaway."""
import json, os, re, sys

OUT = os.path.dirname(os.path.abspath(__file__))
SUMMARY = {"CaughtMutant": "caught", "MissedMutant": "missed", "Unviable": "unviable",
           "Timeout": "timeout"}


def drive_times(st):
    t = {"build": 0.0, "trace": 0.0, "rounds": 0}
    for line in open(os.path.join(st, "drive.log")):
        if m := re.search(r"round \d+: build ([\d.]+)s", line):
            t["build"] += float(m.group(1))
            t["rounds"] += 1
        if m := re.search(r"prep done in ([\d.]+)s", line):
            t["prep"] = float(m.group(1))
        if m := re.search(r"trace done: \d+ tests in ([\d.]+)s", line):
            t["trace"] = float(m.group(1))
        if m := re.search(r"run ((?:selected|full)(?:-imm)?) done: \d+ mutants in ([\d.]+)s", line):
            t[m.group(1)] = float(m.group(2))
    return t


def main(name, baseline):
    st = os.path.join(OUT, f"state-{name}")
    ms = json.load(open(os.path.join(st, "mutants.json")))
    status = {int(k): v for k, v in json.load(open(os.path.join(st, "status.json"))).items()}
    bo = json.load(open(os.path.join(OUT, baseline, "mutants.out", "outcomes.json")))
    base, secs, base_overhead = {}, {}, 0.0
    for o in bo["outcomes"]:
        dur = sum(p["duration"] for p in o["phase_results"])
        if o["scenario"] == "Baseline":
            base_overhead = dur
            continue
        n = o["scenario"]["Mutant"]["name"]
        base[n] = SUMMARY.get(o["summary"], o["summary"])
        secs[n] = dur
    runs = {}
    for how in ("selected", "full", "selected-imm", "full-imm"):
        p = os.path.join(st, f"run-{how}.json")
        if os.path.exists(p):
            runs[how] = {int(k): v for k, v in json.load(open(p)).items()}
    t = drive_times(st)
    rep = {"name": name, "mutants": len(ms), "baseline": {}, "placed": 0, "skipped": {},
           "agree": {}, "differ": {}, "fallback_secs": 0.0}
    for v in base.values():
        rep["baseline"][v] = rep["baseline"].get(v, 0) + 1
    for m in ms:
        i, n = m["id"], m["name"]
        b = base.get(n, "absent")
        if status.get(i) != "placed":
            key = f"{status.get(i)} (baseline {b})"
            rep["skipped"][key] = rep["skipped"].get(key, 0) + 1
            rep["fallback_secs"] += secs.get(n, 0.0)
            continue
        rep["placed"] += 1
        for how, r in runs.items():
            o = r[i]["outcome"]
            o = "missed" if o == "uncovered" else o
            k = "agree" if o == b else "differ"
            rep[k].setdefault(how, []).append(n if k == "differ" else 1)
    for how in runs:
        rep["agree"][how] = len(rep["agree"].get(how, []))
    base_job = base_overhead + sum(secs.values())
    rep["baseline_job_secs"] = round(base_job, 1)
    rep["spike_secs"] = {k: round(v, 1) for k, v in t.items()}
    for how in runs:
        total = t["prep"] + (t["trace"] if how.startswith("selected") else 0) + t[how]
        hybrid = total + rep["fallback_secs"]
        placed_base = sum(secs[m["name"]] for m in ms if status.get(m["id"]) == "placed")
        rep[f"{how}_total_secs"] = round(hybrid, 1)
        rep[f"{how}_speedup_all"] = round(base_job / hybrid, 2)
        rep[f"{how}_speedup_placed"] = round(placed_base / (t[how]), 2)
        rep[f"{how}_per_mutant"] = round(t[how] / max(1, len(runs[how])), 2)
    rep["baseline_per_mutant_placed"] = round(
        sum(secs[m["name"]] for m in ms if status.get(m["id"]) == "placed")
        / max(1, rep["placed"]), 2)
    rep["fallback_secs"] = round(rep["fallback_secs"], 1)
    print(json.dumps(rep, indent=1))


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
