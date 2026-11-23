#!/usr/bin/env python3
"""List the plan steps to work on next, including the ones `check_plan.py --next` leaves out.

    python3 scripts/next_steps.py          # every step that is not done
    python3 scripts/next_steps.py --all    # the done steps too

One line per step, tab-separated:

    P18.S09  M  Clear the advisory backlog  docs/plans/18-release.md:91  ready

The last two fields are the kind and a note:

    ready     Every dependency is done. `check_plan.py --next` lists these.
    blocked   Ready, but its plan section has a `**Blocked:**` line: it needs something this
              machine does not have, so nothing more can be done until that changes. The note
              is the blocker.
    relaxed   Not ready, but every unfinished dependency is itself blocked. It can be built
              ahead of that dependency, and re-verified once the blocker is lifted. The note
              names what it runs ahead of.
    waiting   An unfinished dependency is still being worked on. Listed only with --all.
    done      Every feature of the step is done. Listed only with --all.

A step is marked blocked with one line in its plan section:

    - **Blocked:** docker: the E2E runner has never run against a real Docker daemon

The category comes first (`docker`, `push`, `stashes`, `hardware`) so a tool can tell which
blockers a change lifts. check_plan.py ignores the line.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_plan  # noqa: E402

# check_plan.py keeps only the fields it validates. `Blocked` belongs to this script,
# so widen its pattern before parsing.
check_plan.FIELD = re.compile(
    r"^- \*\*(Features|Depends on|Files|Do|Acceptance|Verify|Refs|Size|Blocked):\*\*\s*(.*)$"
)
STEP_REF = re.compile(r"P\d{2}\.S\d{2}")


def main() -> int:
    report = check_plan.Report()
    features, steps, _plans = check_plan.parse_plans(report)
    for error in report.errors:
        print(f"error: {error}", file=sys.stderr)
    if report.errors:
        return 1

    def done(sid: str) -> bool:
        return check_plan.step_done(sid, steps, features)

    def blocker(sid: str) -> str:
        return steps[sid]["fields"].get("Blocked", "")

    # A blocked step counts as settled for dependency purposes, so work that only waits on
    # it can be built ahead and re-verified when the blocker is lifted.
    settled = {sid for sid in steps if done(sid) or blocker(sid)}

    for sid in sorted(steps):
        step = steps[sid]
        note = ""
        if done(sid):
            kind = "done"
        else:
            waiting = [d for d in STEP_REF.findall(step["fields"].get("Depends on", "")) if d not in settled]
            if not waiting:
                kind = "blocked" if blocker(sid) else "ready"
                note = blocker(sid)
            elif all(d in steps and blocker(d) for d in waiting):
                kind = "relaxed"
                note = f"ahead of blocked {', '.join(waiting)}"
            else:
                kind = "waiting"
        if kind in ("done", "waiting") and "--all" not in sys.argv[1:]:
            continue
        size = step["fields"].get("Size", "?")
        print("\t".join([sid, size, step["title"], f"{step['file']}:{step['line']}", kind, note]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
