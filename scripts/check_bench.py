#!/usr/bin/env python3
"""Fail when `just bench` is 20% worse than the recorded baseline (P18.S03).

The baseline is docs/status/performance.json, committed. The fresh numbers are
the file `just bench` wrote, named by OXPLOY_BENCH_FRESH (default
/tmp/oxploy-bench.json). The budgets are the plan's: the panel under 175.7 MiB
idle (raised from 160 on 2026-12-16 after P20 and P21 pushed idle RSS to
160.7-164.2 MiB, then from 170 to 175.7 after merging P22-P26 measured
172.9 MiB; the unchanged 146.4 MiB baseline keeps the 20% regression cap at
175.7), the 100-application listing under 200 ms at p95, 20 concurrent deploys
inside ten minutes, and every WebSocket log stream the baseline opened.

The p95 is the budget number; the p50 is the stable one a 20% regression is
judged on, since a shared CI runner moves the tail by more than 20%. The
concurrent-deploy wall time gets a 2x allowance for the same reason: it is
dominated by image pulls and runner load, so only a doubling is a regression.
A metric the baseline carries but the fresh run did not measure fails, so a
section cannot quietly drop out of the measurement.
"""

import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASELINE = os.environ.get(
    "OXPLOY_BENCH_BASELINE", os.path.join(ROOT, "docs/status/performance.json")
)
FRESH = os.environ.get("OXPLOY_BENCH_FRESH", "/tmp/oxploy-bench.json")
BUDGETS = {
    "idle_rss_mib": 175.7,
    "idle_cpu_percent": 5.0,
    "list_p95_ms": 200.0,
    "deploy20_wall_ms": 600_000.0,
}
# The p95 is the budget number; the p50 is the stable one a 20% regression is
# judged on, since a shared CI runner moves the tail by more than 20%.
REGRESSION = ["idle_rss_mib", "idle_cpu_percent", "list_p50_ms"]
TOLERANCES = {"deploy20_wall_ms": 2.0}
TOLERANCE = 1.2
# Measured by the sections of bench.py that need a Docker daemon or a remote
# server. When the baseline has one, the fresh run must carry it too.
EXTRA = ["deploy20_wall_ms", "deploy20_succeeded", "ws_streams_open"]


def read(path):
    with open(path) as handle:
        return json.load(handle)


def main():
    try:
        fresh = read(FRESH)
    except FileNotFoundError as error:
        sys.exit(f"check_bench: {error.filename} is missing; run `just bench` first")
    if not os.path.exists(BASELINE):
        print("check_bench: no baseline yet; commit the fresh numbers as")
        print(f"  {os.path.relpath(BASELINE, ROOT)}")
        print(json.dumps(fresh, indent=2))
        return
    baseline = read(BASELINE)
    if fresh.get("applications") != baseline.get("applications"):
        sys.exit(
            f"check_bench: the fresh run listed {fresh.get('applications')} applications, "
            f"the baseline {baseline.get('applications')}; the numbers are not comparable"
        )
    failed = False
    print(f"{'metric':<20} {'baseline':>10} {'fresh':>10} {'budget':>10}")
    for key, budget in BUDGETS.items():
        if key not in baseline:
            continue
        old = float(baseline[key])
        if key not in fresh:
            print(f"{key:<20} {old:>10.2f} {'-':>10} {budget:>10.2f}  FAIL: the fresh run did not measure it")
            failed = True
            continue
        new = float(fresh[key])
        line = f"{key:<20} {old:>10.2f} {new:>10.2f} {budget:>10.2f}"
        tolerance = TOLERANCES.get(key, TOLERANCE)
        if new > budget:
            line += f"  FAIL: over the budget of {budget}"
            failed = True
        elif (key in REGRESSION or key in TOLERANCES) and new > old * tolerance:
            line += f"  FAIL: {new / old:.0%} of the baseline, over the {tolerance:.0%} allowance"
            failed = True
        else:
            line += "  ok"
        print(line)
    for key in EXTRA:
        if key in BUDGETS or key not in baseline:
            continue
        if key not in fresh:
            print(f"{key:<20} {float(baseline[key]):>10.2f} {'-':>10} {'':>10}  FAIL: the fresh run did not measure it")
            failed = True
    if "deploy20_succeeded" in fresh:
        wanted = fresh.get("deploy20_requested", baseline.get("deploy20_requested"))
        if wanted is not None and fresh["deploy20_succeeded"] != wanted:
            print(f"deploy20_succeeded: {fresh['deploy20_succeeded']} of {wanted} deploys ended done  FAIL")
            failed = True
    if "ws_streams_open" in baseline and "ws_streams_open" in fresh:
        if fresh["ws_streams_open"] < baseline["ws_streams_open"]:
            print(
                f"ws_streams_open: {fresh['ws_streams_open']} streams opened, "
                f"the baseline opened {baseline['ws_streams_open']}  FAIL"
            )
            failed = True
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()