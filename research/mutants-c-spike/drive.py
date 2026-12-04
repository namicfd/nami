#!/usr/bin/env python3
"""Throwaway driver for the Mutants C spike (#405). Not production code.

prep  <name> <pkg> <cargo-mutants filter args...>  build the schema copy
trace <name>                                       record which mutants each test reaches
run   <name> full|selected                         test every placed mutant
"""
import json, os, re, shutil, signal, subprocess, sys, time

WT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(WT, "target", "spike")
TOOL = os.path.join(OUT, "schemata", "target", "release", "spike-schemata")


def sh(cmd, **kw):
    return subprocess.run(cmd, check=True, text=True, capture_output=True, **kw).stdout


def paths(name):
    b = f"/tmp/spike-B-{name}"
    st = os.path.join(OUT, f"state-{name}")
    os.makedirs(st, exist_ok=True)
    return b, st


def log(st, msg):
    line = f"{time.strftime('%H:%M:%S', time.gmtime())} {msg}"
    print(line, flush=True)
    with open(os.path.join(st, "drive.log"), "a") as f:
        f.write(line + "\n")


def prep(name, pkg, filt):
    b, st = paths(name)
    t0 = time.time()
    if os.path.exists(b):
        shutil.rmtree(b)
    os.makedirs(b)
    subprocess.run(f"git -C {WT} archive HEAD | tar -x -C {b}", shell=True, check=True)
    ms = json.loads(sh(["cargo", "mutants", "--list", "--json", *filt], cwd=WT))
    for i, m in enumerate(ms, 1):
        m["id"] = i
    json.dump(ms, open(os.path.join(st, "mutants.json"), "w"))
    files = sorted({m["file"] for m in ms})
    excluded = set()
    status = {}
    for rnd in range(12):
        status = {}
        for f in files:
            rows = [m for m in ms if m["file"] == f and m["id"] not in excluded]
            tsv = os.path.join(st, "in.tsv")
            with open(tsv, "w") as fh:
                for m in rows:
                    s = m["span"]["start"]
                    fh.write(f"{m['id']}\t{m['genre']}\t{s['line']}\t{s['column']}\t{m['replacement']}\n")
            orig = os.path.join(WT, f)
            dst = os.path.join(b, f)
            rep = os.path.join(st, "report.tsv")
            sh([TOOL, orig, tsv, dst, rep])
            subprocess.run(["rustfmt", "--edition", "2024", dst], capture_output=True)
            for line in open(rep):
                i, s = line.split()
                status[int(i)] = s
        for i in excluded:
            status[i] = "skip:build-error"
        root = os.path.join(b, pkg_root(pkg), "src", "lib.rs")
        rt = open(os.path.join(OUT, "spike_rt.rs")).read().replace(
            "@CONTROL@", os.path.join(b, "spike-control"))
        open(os.path.join(os.path.dirname(root), "__spike.rs"), "w").write(rt)
        lib = open(os.path.join(WT, pkg_root(pkg), "src", "lib.rs")).read()
        open(root, "w").write(lib + "\n#[doc(hidden)]\npub mod __spike;\n")
        open(os.path.join(b, "spike-control"), "w").write("off\n")
        tb = time.time()
        r = subprocess.run(["cargo", "nextest", "run", "--no-run", f"--package={pkg}", "--locked"],
                           cwd=b, text=True, capture_output=True)
        log(st, f"round {rnd}: build {time.time() - tb:.1f}s rc={r.returncode}")
        if r.returncode == 0:
            break
        open(os.path.join(st, f"build-{rnd}.err"), "w").write(r.stderr)
        bad = blame(b, r.stderr)
        log(st, f"round {rnd}: excluding {sorted(bad)}")
        if not bad - excluded:
            sys.exit("build failed and no mutant to blame")
        excluded |= bad
    else:
        sys.exit("too many rounds")
    bm = sh(["cargo", "nextest", "list", f"--package={pkg}", "--locked", "--list-type",
             "binaries-only", "--message-format", "json"], cwd=b)
    open(os.path.join(st, "binaries.json"), "w").write(bm)
    cm = sh(["cargo", "metadata", "--format-version", "1", "--locked", "--no-deps"], cwd=b)
    open(os.path.join(st, "cargo-metadata.json"), "w").write(cm)
    tl = sh(["cargo", "nextest", "list", f"--package={pkg}", "--locked", "--message-format",
             "json"], cwd=b)
    open(os.path.join(st, "tests.json"), "w").write(tl)
    # Put the original text back on disk: tests that read sources must see what cargo-mutants
    # shows them (the original plus one mutant's diff). Cargo is never run again here.
    for f in files:
        shutil.copy(os.path.join(WT, f), os.path.join(b, f))
    json.dump(status, open(os.path.join(st, "status.json"), "w"))
    placed = sum(1 for s in status.values() if s == "placed")
    log(st, f"prep done in {time.time() - t0:.1f}s: {placed}/{len(ms)} placed; "
            f"skips {sorted(set(s for s in status.values() if s != 'placed'))}")


def pkg_root(pkg):
    return {"xtask": "xtask", "kernels": "crates/kernels", "base": "crates/base"}[pkg]


def blame(b, err):
    bad = set()
    # Only error diagnostics, and only each one's primary location: warnings and notes point
    # at innocent code.
    blocks = [blk for blk in re.split(r"\n(?=(?:error|warning)(?:\[|:))", err)
              if blk.startswith("error[") or (blk.startswith("error:") and "-->" in blk)]
    locs = [re.search(r"--> ([^\s:]+):(\d+):(\d+)", blk) for blk in blocks]
    for m in [x for x in locs if x]:
        path, line = os.path.join(b, m.group(1)), int(m.group(2))
        if not os.path.exists(path):
            continue
        lines = open(path).read().split("\n")
        for k in range(line - 1, max(-1, line - 40), -1):
            ids = re.findall(r"__spike::(?:m\((\d+)(?:u32)?\)|sel\(&\[([\du, ]+)\]\))", lines[k])
            if ids:
                for a, c in ids:
                    bad |= {int(x.strip().removesuffix("u32")) for x in (a or c).split(",") if x.strip()}
                break
    return bad


def nextest(b, st, filt, timeout, imm=False):
    cmd = ["cargo", "nextest", "run", "--binaries-metadata", os.path.join(st, "binaries.json"),
           "--cargo-metadata", os.path.join(st, "cargo-metadata.json"), "--workspace-remap", b,
           "--no-tests=pass"]
    if imm:
        cmd += ["--max-fail=1:immediate"]
    if filt:
        cmd += ["-E", filt]
    p = subprocess.Popen(cmd, cwd=b, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, start_new_session=True)
    try:
        out, _ = p.communicate(timeout=timeout)
        return p.returncode, out
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        return None, "timeout"


def tests_of(st):
    tl = json.load(open(os.path.join(st, "tests.json")))
    out = []
    for bid, suite in sorted(tl["rust-suites"].items()):
        for t, info in sorted(suite["testcases"].items()):
            if not info.get("ignored") and info.get("filter-match", {}).get("status") != "mismatch":
                out.append((bid, t))
    return out


def trace(name):
    b, st = paths(name)
    tdir = os.path.join(st, "trace")
    shutil.rmtree(tdir, ignore_errors=True)
    os.makedirs(tdir)
    tests = tests_of(st)
    t0 = time.time()
    reach = {}
    for k, (bid, t) in enumerate(tests):
        d = os.path.join(tdir, str(k))
        os.makedirs(d)
        open(os.path.join(b, "spike-control"), "w").write(f"trace {d}\n")
        rc, out = nextest(b, st, f"binary_id({bid}) & test(={t})", 300)
        ids = set()
        for f in os.listdir(d):
            ids |= {int(x) for x in open(os.path.join(d, f)).read().split()}
        reach[f"{bid}\t{t}"] = sorted(ids)
        if rc != 0:
            log(st, f"trace: {bid} {t} rc={rc}")
    open(os.path.join(b, "spike-control"), "w").write("off\n")
    json.dump(reach, open(os.path.join(st, "reach.json"), "w"))
    log(st, f"trace done: {len(tests)} tests in {time.time() - t0:.1f}s")


def run(name, how):
    imm = how.endswith("-imm")
    mode = how.removesuffix("-imm")
    b, st = paths(name)
    ms = json.load(open(os.path.join(st, "mutants.json")))
    status = {int(k): v for k, v in json.load(open(os.path.join(st, "status.json"))).items()}
    reach = json.load(open(os.path.join(st, "reach.json"))) if mode == "selected" else {}
    by_mutant = {}
    for key, ids in reach.items():
        for i in ids:
            by_mutant.setdefault(i, []).append(key.split("\t"))
    res = {}
    t0 = time.time()
    for m in ms:
        i = m["id"]
        if status.get(i) != "placed":
            continue
        tm = time.time()
        filt = None
        if mode == "selected":
            sel = by_mutant.get(i, [])
            if not sel:
                res[i] = {"name": m["name"], "outcome": "uncovered", "secs": 0.0, "tests": 0}
                continue
            filt = " | ".join(f"(binary_id({bid}) & test(={t}))" for bid, t in sel)
        diff = os.path.join(st, "cur.diff")
        open(diff, "w").write(m["diff"])
        target = os.path.join(b, m["file"])
        sh(["patch", "-s", target, diff])
        open(os.path.join(b, "spike-control"), "w").write(f"run {i}\n")
        try:
            rc, out = nextest(b, st, filt, 120, imm)
        finally:
            sh(["patch", "-s", "-R", target, diff])
            open(os.path.join(b, "spike-control"), "w").write("off\n")
        outcome = "timeout" if rc is None else ("missed" if rc == 0 else "caught")
        res[i] = {"name": m["name"], "outcome": outcome, "secs": time.time() - tm,
                  "tests": len(by_mutant.get(i, [])) if mode == "selected" else -1}
        if outcome != "caught":
            log(st, f"{how} {i} {outcome} {m['name']}")
    json.dump(res, open(os.path.join(st, f"run-{how}.json"), "w"), indent=0)
    log(st, f"run {how} done: {len(res)} mutants in {time.time() - t0:.1f}s")


if __name__ == "__main__":
    cmd = sys.argv[1]
    if cmd == "prep":
        prep(sys.argv[2], sys.argv[3], sys.argv[4:])
    elif cmd == "trace":
        trace(sys.argv[2])
    elif cmd == "run":
        run(sys.argv[2], sys.argv[3])
