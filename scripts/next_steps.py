#!/usr/bin/env python3
"""List the plan steps to work on next, including the ones `check_plan.py --next` leaves out.

    python3 scripts/next_steps.py                # every step that is neither done nor implemented
    python3 scripts/next_steps.py --implemented  # the steps implemented but not yet verified
    python3 scripts/next_steps.py --all          # everything

One line per step, tab-separated:

    P18.S09  M  Clear the advisory backlog  docs/plans/18-release.md:91  ready

The last two fields are the kind and a note:

    ready       Every dependency is done, implemented or blocked. `check_plan.py --next` lists the
                ones whose dependencies are all done.
    blocked     Ready, but its plan section has a `**Blocked:**` line: it needs something this
                machine does not have, so nothing more can be done until that changes. The note
                is the blocker.
    implemented Its plan section has an `**Implemented:**` line: the work is written but not yet
                verified (decision D-21). Listed only with --implemented or --all. The note is
                the line's text.
    relaxed     Not ready, but every unfinished dependency is itself blocked. It can be built
                ahead of that dependency, and re-verified once the blocker is lifted. The note
                names what it runs ahead of.
    waiting     An unfinished dependency is still being worked on. Listed only with --all.
    done        Every feature of the step is done. Listed only with --all.

A step is marked blocked or implemented with one line in its plan section:

    - **Blocked:** docker: the E2E runner has never run against a real Docker daemon
    - **Implemented:** 2026-12-02. Verification is deferred to the final pass (D-21).

The blocker's category comes first (`docker`, `push`, `stashes`, `hardware`) so a tool can tell
which blockers a change lifts. check_plan.py ignores both lines.
"""

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_plan  # noqa: E402

# check_plan.py keeps only the fields it validates. `Blocked` and `Implemented` belong to this
# script, so widen its pattern before parsing.
check_plan.FIELD = re.compile(
    r"^- \*\*(Features|Depends on|Files|Do|Acceptance|Verify|Refs|Size|Blocked|Implemented):\*\*\s*(.*)$"
)
STEP_REF = re.compile(r"P\d{2}\.S\d{2}")


def main() -> int:
    report = check_plan.Report()
    features, steps, _plans = check_plan.parse_plans(report)
    for error in report.errors:
        print(f"error: {error}", file=sys.stderr)
    if report.errors:
        return 1
    show = set(sys.argv[1:])

    def done(sid: str) -> bool:
        return check_plan.step_done(sid, steps, features)

    def blocker(sid: str) -> str:
        return steps[sid]["fields"].get("Blocked", "")

    def implemented(sid: str) -> str:
        return steps[sid]["fields"].get("Implemented", "")

    # A blocked or implemented step counts as settled for dependency purposes: work that only
    # waits on it can be built ahead of the blocker, or on top of unverified work.
    settled = {sid for sid in steps if done(sid) or blocker(sid) or implemented(sid)}

    for sid in sorted(steps):
        step = steps[sid]
        note = ""
        if done(sid):
            kind = "done"
        elif implemented(sid):
            kind = "implemented"
            note = implemented(sid)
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
        hidden = kind in ("done", "waiting") or (kind == "implemented" and not show & {"--implemented"})
        if hidden and "--all" not in show:
            continue
        size = step["fields"].get("Size", "?")
        print("\t".join([sid, size, step["title"], f"{step['file']}:{step['line']}", kind, note]))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
