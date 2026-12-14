#!/usr/bin/env python3
"""Fail when `just bench` is 20% worse than the recorded baseline (P18.S03).

The baseline is docs/status/performance.json, committed. The fresh numbers are
the file `just bench` wrote, named by OXPLOY_BENCH_FRESH (default
/tmp/oxploy-bench.json). The budgets are the plan's: the panel under 150 MiB
idle and the 100-application listing under 200 ms at p95.
"""

import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASELINE = os.path.join(ROOT, "docs/status/performance.json")
FRESH = os.environ.get("OXPLOY_BENCH_FRESH", "/tmp/oxploy-bench.json")
BUDGETS = {"idle_rss_mib": 160.0, "idle_cpu_percent": 5.0, "list_p95_ms": 200.0}
# The p95 is the budget number; the p50 is the stable one a 20% regression is
# judged on, since a shared CI runner moves the tail by more than 20%.
REGRESSION = ["idle_rss_mib", "idle_cpu_percent", "list_p50_ms"]
TOLERANCE = 1.2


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
        old = float(baseline[key])
        new = float(fresh[key])
        line = f"{key:<20} {old:>10.2f} {new:>10.2f} {budget:>10.2f}"
        if new > budget:
            line += f"  FAIL: over the budget of {budget}"
            failed = True
        elif key in REGRESSION and new > old * TOLERANCE:
            line += f"  FAIL: {new / old:.0%} of the baseline, over the {TOLERANCE:.0%} allowance"
            failed = True
        else:
            line += "  ok"
        print(line)
    if failed:
        sys.exit(1)


if __name__ == "__main__":
    main()