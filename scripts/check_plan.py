#!/usr/bin/env python3
"""Validate the Oxploy plan docs. Standard library only; reads ref/ as text, runs nothing from it.

The plan is only useful if nothing can silently fall through it, so this script
enforces one unbroken chain:

    reference unit (Dokploy procedure, Coolify route/action/job/model,
                    Komodo API request, Pier route/module, Temps crate/route group,
                    Ployer route/service)
        -> feature row (docs/plans/*.md)
        -> step (docs/plans/*.md)
        -> acceptance + verify lines on that step

Usage:
    python3 scripts/check_plan.py            # validate, exit 1 on any error
    python3 scripts/check_plan.py --write    # also regenerate the scoreboard in docs/README.md
    python3 scripts/check_plan.py --gaps     # list upstream units with no feature mapping
    python3 scripts/check_plan.py --next     # list the steps that are ready to start

The upstream checks are skipped with a warning when ref/ has not been cloned
(run scripts/sync_refs.sh). CI clones ref/ so they always run there.
"""
from __future__ import annotations

import argparse
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
PLANS = DOCS / "plans"
INDEX = DOCS / "README.md"
COVERAGE = DOCS / "status" / "upstream-coverage.md"
REF = ROOT / "ref"

STATUS = {"✅": "done", "🟡": "partial", "❌": "todo"}
# Src is "O" (Oxploy engineering) or any combination of these reference projects.
PROJECTS = {"D": "dokploy", "C": "coolify", "K": "komodo", "P": "pier", "T": "temps", "Y": "ployer"}
SOURCE_RE = re.compile(r"^(O|[DCKPTY]+)$")
# These plans come after the 1.0 release, so they stay out of the 1.0 effort number.
AFTER_1_0 = {"P19", "P20", "P21", "P22", "P23", "P24", "P25", "P26"}
FEATURE_ROW = re.compile(r"^\|\s*([A-Z]{2,4}-\d{3})\s*\|(.*)\|\s*$")
STEP_HEAD = re.compile(r"^### (P\d{2}\.S\d{2}) — (.+)$")
PLAN_HEAD = re.compile(r"^# (P\d{2}) — (.+)$")
PLAN_DEPS = re.compile(r"^\*\*Depends on:\*\*\s*(.+)$")
FIELD = re.compile(r"^- \*\*(Features|Depends on|Files|Do|Acceptance|Verify|Refs|Size):\*\*\s*(.*)$")
BEGIN = "<!-- scoreboard:begin -->"
END = "<!-- scoreboard:end -->"


class Report:
    def __init__(self) -> None:
        self.errors: list[str] = []
        self.warnings: list[str] = []

    def error(self, msg: str) -> None:
        self.errors.append(msg)

    def warn(self, msg: str) -> None:
        self.warnings.append(msg)


def parse_plans(report: Report):
    features: dict[str, dict] = {}
    steps: dict[str, dict] = {}
    plans: dict[str, dict] = {}
    for path in sorted(PLANS.glob("*.md")):
        rel = path.relative_to(ROOT)
        plan_id = None
        current = None
        for lineno, line in enumerate(path.read_text().splitlines(), 1):
            if m := PLAN_HEAD.match(line):
                plan_id = m.group(1)
                plans[plan_id] = {"title": m.group(2), "file": path.name, "deps": set(), "features": [], "steps": []}
                continue
            if plan_id and (m := PLAN_DEPS.match(line)) and not plans[plan_id]["deps"]:
                raw = m.group(1).strip()
                plans[plan_id]["deps"] = set(re.findall(r"P\d{2}", raw))
                continue
            if m := STEP_HEAD.match(line):
                sid = m.group(1)
                if sid in steps:
                    report.error(f"{rel}:{lineno}: duplicate step {sid}")
                if plan_id is None or not sid.startswith(plan_id):
                    report.error(f"{rel}:{lineno}: step {sid} is not under its plan heading ({plan_id})")
                current = sid
                steps[sid] = {"title": m.group(2), "file": str(rel), "line": lineno, "fields": {}, "plan": plan_id}
                if plan_id:
                    plans[plan_id]["steps"].append(sid)
                continue
            if line.startswith("## "):
                current = None
            if current and (m := FIELD.match(line)):
                steps[current]["fields"][m.group(1)] = m.group(2).strip()
                continue
            if m := FEATURE_ROW.match(line):
                fid = m.group(1)
                cells = [c.strip() for c in m.group(2).split("|")]
                if len(cells) != 5:
                    report.error(f"{rel}:{lineno}: {fid} needs 6 columns (ID|Feature|Src|Status|Evidence|Step), got {len(cells) + 1}")
                    continue
                name, src, status, evidence, step = cells
                if fid in features:
                    report.error(f"{rel}:{lineno}: duplicate feature {fid}")
                if not SOURCE_RE.match(src):
                    report.error(f"{rel}:{lineno}: {fid} has bad source '{src}' (use O, or letters from DCKPTY)")
                if status not in STATUS:
                    report.error(f"{rel}:{lineno}: {fid} has bad status '{status}' (use ✅ 🟡 ❌)")
                if not evidence:
                    report.error(f"{rel}:{lineno}: {fid} has no evidence or gap note")
                features[fid] = {
                    "name": name, "src": src, "status": STATUS.get(status, "?"), "evidence": evidence,
                    "step": step, "file": str(rel), "line": lineno, "plan": plan_id,
                }
                if plan_id:
                    plans[plan_id]["features"].append(fid)
        if plan_id is None:
            report.error(f"{rel}: missing '# Pnn — title' heading")
    return features, steps, plans


def check_chain(features, steps, plans, report: Report) -> None:
    claimed = defaultdict(set)
    for sid, step in steps.items():
        where = f"{step['file']}:{step['line']}"
        for required in ("Features", "Depends on", "Do", "Acceptance", "Verify", "Size"):
            if not step["fields"].get(required):
                report.error(f"{where}: {sid} is missing '{required}'")
        if (size := step["fields"].get("Size")) and size not in {"S", "M", "L", "XL"}:
            report.error(f"{where}: {sid} has bad size '{size}'")
        listed = re.findall(r"[A-Z]{2,4}-\d{3}", step["fields"].get("Features", ""))
        unfinished = any(features.get(f, {}).get("status") != "done" for f in listed)
        for fid in listed:
            claimed[fid].add(sid)
            if fid not in features:
                report.error(f"{where}: {sid} references unknown feature {fid}")
            elif unfinished and features[fid]["status"] == "done":
                report.warn(f"{where}: {sid} works on {fid}, already marked done")

    for fid, feat in features.items():
        where = f"{feat['file']}:{feat['line']}"
        if feat["status"] == "done":
            if feat["step"] not in {"—", "-"}:
                report.error(f"{where}: {fid} is done, so its Step must be '—'")
            continue
        sids = re.findall(r"P\d{2}\.S\d{2}", feat["step"])
        if not sids:
            report.error(f"{where}: {fid} is {feat['status']} but has no step")
        for sid in sids:
            if sid not in steps:
                report.error(f"{where}: {fid} points at unknown step {sid}")
            elif sid not in claimed.get(fid, set()):
                report.error(f"{where}: {fid} points at {sid}, but {sid} does not list {fid}")

    # Step dependencies: must exist, must be acyclic, must respect plan-level dependencies.
    closure = plan_closure(plans, report)
    graph = {}
    for sid, step in steps.items():
        where = f"{step['file']}:{step['line']}"
        deps = re.findall(r"P\d{2}\.S\d{2}", step["fields"].get("Depends on", ""))
        graph[sid] = deps
        for dep in deps:
            if dep not in steps:
                report.error(f"{where}: {sid} depends on unknown step {dep}")
                continue
            dep_plan, plan = steps[dep]["plan"], step["plan"]
            if dep_plan != plan and dep_plan not in closure.get(plan, set()):
                report.error(f"{where}: {sid} depends on {dep}, but {plan} does not declare {dep_plan}")
    find_cycle(graph, report, "step")


def plan_closure(plans, report: Report):
    for pid, plan in plans.items():
        for dep in plan["deps"]:
            if dep not in plans:
                report.error(f"docs/plans/{plan['file']}: {pid} depends on unknown plan {dep}")
    graph = {pid: sorted(p["deps"]) for pid, p in plans.items()}
    find_cycle(graph, report, "plan")
    closure: dict[str, set] = {}

    def walk(pid, seen):
        for dep in graph.get(pid, []):
            if dep not in seen:
                seen.add(dep)
                walk(dep, seen)
        return seen

    for pid in plans:
        closure[pid] = walk(pid, set())
    return closure


def find_cycle(graph, report: Report, label: str) -> None:
    state: dict[str, int] = {}

    def visit(node, path):
        state[node] = 1
        for dep in graph.get(node, []):
            if dep not in graph:
                continue
            if state.get(dep) == 1:
                report.error(f"{label} dependency cycle: {' -> '.join(path + [node, dep])}")
            elif state.get(dep) is None:
                visit(dep, path + [node])
        state[node] = 2

    sys.setrecursionlimit(10000)
    for node in graph:
        if state.get(node) is None:
            visit(node, [])


LINK = re.compile(r"(?<!!)\[[^\]]*\]\(([^)\s]+)\)")
CODE_REF = re.compile(r"`((?:core|admin|scripts|\.github|ref)/[A-Za-z0-9_./\-\[\]{}]+?)(?::(\d+))?`")
BARE_ROOT_REF = re.compile(r"`((?:install\.sh|justfile|docker-compose\.dev\.yml))(?::(\d+))?`")


def check_links_and_refs(report: Report) -> None:
    files = [ROOT / "README.md", ROOT / "CLAUDE.md", *sorted(DOCS.rglob("*.md"))]
    for path in files:
        if not path.exists():
            report.error(f"missing doc: {path.relative_to(ROOT)}")
            continue
        rel = path.relative_to(ROOT)
        text = path.read_text()
        in_fence = False
        for lineno, line in enumerate(text.splitlines(), 1):
            if line.lstrip().startswith("```"):
                in_fence = not in_fence
            if in_fence:
                continue
            for target in LINK.findall(line):
                if target.startswith(("http://", "https://", "mailto:", "#")):
                    continue
                file_part = target.split("#")[0]
                if file_part and not (path.parent / file_part).exists():
                    report.error(f"{rel}:{lineno}: broken link {target}")
            for pattern in (CODE_REF, BARE_ROOT_REF):
                for ref, num in pattern.findall(line):
                    # CI may clone only some reference projects. Skip citations into the others.
                    if ref.startswith("ref/") and not (REF / ref.split("/")[1]).is_dir():
                        continue
                    if any(c in ref for c in "{}[]") or ref.endswith("/"):
                        continue
                    target = ROOT / ref
                    if not target.exists():
                        report.error(f"{rel}:{lineno}: `{ref}` does not exist")
                    elif num and target.is_file():
                        total = sum(1 for _ in target.open(errors="ignore"))
                        if int(num) > total:
                            report.error(f"{rel}:{lineno}: `{ref}:{num}` is past end of file ({total} lines)")


# ---- upstream units -------------------------------------------------------

def dokploy_units() -> set[str]:
    root = REF / "dokploy" / "apps" / "dokploy" / "server" / "api" / "routers"
    units = set()
    proc = re.compile(r"^\s{1,8}([a-zA-Z]\w*)\s*:\s*(?:[a-zA-Z]*Procedure|withPermission\()", re.M)
    for path in sorted(root.rglob("*.ts")):
        src = path.read_text(errors="ignore")
        if "createTRPCRouter" not in src:
            continue
        name = path.relative_to(root).with_suffix("").as_posix().replace("proprietary/", "")
        for proc_name in proc.findall(src):
            units.add(f"dokploy:{name}.{proc_name}")
    return units


def coolify_units() -> set[str]:
    root = REF / "coolify"
    units = set()
    for sub, label in (("app/Actions", "action"), ("app/Jobs", "job"), ("app/Models", "model")):
        for path in sorted((root / sub).rglob("*.php")):
            rel = path.relative_to(root / sub).with_suffix("").as_posix()
            units.add(f"coolify:{label}:{rel}")
    route = re.compile(r"Route::(?:get|post|put|patch|delete)\(\s*'([^']*)'")
    for path in (root / "routes" / "api.php",):
        for uri in route.findall(path.read_text(errors="ignore")):
            segment = uri.strip("/").split("/")[0] or "root"
            units.add(f"coolify:api:{segment}")
    return units


def komodo_units() -> set[str]:
    """Each API request type, as komodo:<execute|write|read>:<module>.<Request>."""
    root = REF / "komodo" / "client" / "core" / "rs" / "src" / "api"
    units = set()
    marker = re.compile(r"Komodo(?:Execute|Write|Read)Request\)\]\s*(?:#\[[^\n]*\]\s*|///[^\n]*\s*)*pub struct ([A-Z]\w+)")
    for kind in ("execute", "write", "read"):
        for path in sorted((root / kind).glob("*.rs")):
            if path.stem in {"mod", "openapi"}:
                continue
            for name in marker.findall(path.read_text(errors="ignore")):
                units.add(f"komodo:{kind}:{path.stem}.{name}")
    return units


def pier_units() -> set[str]:
    """Each HTTP route, as pier:api:<path>, and each subsystem folder, as pier:mod:<name>."""
    root = REF / "pier" / "crates" / "pier-core" / "src"
    units = set()
    route = re.compile(r"\.route\(\s*\"([^\"]+)\"")
    for name, prefix in (("mod.rs", ""), ("npm.rs", "/registry/npm"), ("npm_web_login.rs", "/registry/npm")):
        for uri in route.findall((root / "api" / name).read_text(errors="ignore")):
            units.add("pier:api:" + prefix + re.sub(r"^/api(/v1)?", "", uri))
    for child in sorted(root.iterdir()):
        if child.is_dir() and child.name not in {"api", "db", "ui"}:
            units.add(f"pier:mod:{child.name}")
    for name in ("pier-agent", "pier-net-helper"):
        units.add(f"pier:mod:{name}")
    return units


def temps_units() -> set[str]:
    """Each crate, as temps:crate:<name>, and each API path group, as temps:api:<crate>:<group>."""
    root = REF / "temps" / "crates"
    units = set()
    path_attr = re.compile(r"#\[utoipa::path\(.*?path\s*=\s*\"([^\"]+)\"", re.S)
    for crate in sorted(root.iterdir()):
        if not (crate / "src").is_dir():
            continue
        units.add(f"temps:crate:{crate.name}")
        for path in (crate / "src").rglob("*.rs"):
            for uri in path_attr.findall(path.read_text(errors="ignore")):
                parts = [p for p in uri.split("/") if p and not p.startswith("{") and p not in {"api", "v1"}]
                units.add(f"temps:api:{crate.name}:{parts[0] if parts else 'root'}")
    return units


def ployer_units() -> set[str]:
    """Each HTTP route, as ployer:api:<path>, and each background service, as ployer:service:<name>."""
    root = REF / "ployer" / "crates" / "ployer-api" / "src"
    units = set()
    route = re.compile(r"\.route\(\s*\"([^\"]+)\"")
    nest = re.compile(r"\.nest\(\s*\"([^\"]+)\"\s*,\s*(\w+)::(\w+)\(\)")
    mod_src = (root / "routes" / "mod.rs").read_text(errors="ignore")
    for uri in route.findall(mod_src):
        units.add(f"ployer:api:{uri}")
    for prefix, module, func in nest.findall(mod_src):
        src = (root / "routes" / f"{module}.rs").read_text(errors="ignore")
        # A module may define several routers. Read only the function that was nested.
        match = re.search(rf"pub fn {func}\(.*?\n}}", src, re.S)
        for uri in route.findall(match.group(0) if match else src):
            units.add(f"ployer:api:{prefix}{'' if uri == '/' else uri}")
    merge = re.compile(r"\.merge\(\s*(\w+)::(\w+)\(\)")
    for module, func in merge.findall(mod_src):
        src = (root / "routes" / f"{module}.rs").read_text(errors="ignore")
        match = re.search(rf"pub fn {func}\(.*?\n}}", src, re.S)
        for uri in route.findall(match.group(0) if match else src):
            units.add(f"ployer:api:{uri}")
    for path in sorted((root / "services").glob("*.rs")):
        if path.stem != "mod":
            units.add(f"ployer:service:{path.stem}")
    return units


def parse_coverage(report: Report):
    """Coverage rows: | units (space separated, `*` allowed as a suffix) | features or N/A: reason |"""
    mapping: list[tuple[list[str], str]] = []
    if not COVERAGE.exists():
        report.error(f"missing {COVERAGE.relative_to(ROOT)}")
        return mapping
    for lineno, line in enumerate(COVERAGE.read_text().splitlines(), 1):
        if not line.startswith("| `"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) != 2:
            report.error(f"{COVERAGE.name}:{lineno}: expected 2 columns")
            continue
        units = re.findall(r"`([^`]+)`", cells[0])
        mapping.append((units, cells[1]))
    return mapping


def expand(pattern: str, universe: set[str]) -> set[str]:
    if pattern.endswith("*"):
        return {u for u in universe if u.startswith(pattern[:-1])}
    return {pattern} & universe


def check_coverage(features, report: Report, show_gaps: bool):
    missing = [name for name in PROJECTS.values() if not (REF / name).is_dir()]
    if missing:
        report.warn(f"ref/ is missing {', '.join(missing)}: skipped reference coverage (run scripts/sync_refs.sh)")
        return None
    universe = (dokploy_units() | coolify_units() | komodo_units() | pier_units()
                | temps_units() | ployer_units())
    mapping = parse_coverage(report)
    covered: set[str] = set()
    mapped_features: dict[str, set[str]] = defaultdict(set)
    na = 0
    for units, target in mapping:
        fids = re.findall(r"[A-Z]{2,4}-\d{3}", target)
        is_na = target.upper().startswith("N/A")
        if not fids and not is_na:
            report.error(f"{COVERAGE.name}: row {units[:2]}... needs feature ids or 'N/A: reason'")
        if is_na and len(target) < 8:
            report.error(f"{COVERAGE.name}: row {units[:2]}... N/A needs a reason")
        for fid in fids:
            if fid not in features:
                report.error(f"{COVERAGE.name}: unknown feature {fid}")
        for pattern in units:
            hit = expand(pattern, universe)
            if not hit:
                report.warn(f"{COVERAGE.name}: `{pattern}` matches nothing upstream (renamed or removed?)")
            covered |= hit
            if is_na:
                na += len(hit)
            for unit in hit:
                mapped_features[unit.split(":", 1)[0]].update(fids)
    gaps = sorted(universe - covered)
    for gap in gaps[:40] if not show_gaps else []:
        report.error(f"upstream unit not mapped: {gap}")
    if len(gaps) > 40 and not show_gaps:
        report.error(f"... and {len(gaps) - 40} more unmapped upstream units (use --gaps)")
    if show_gaps:
        print("\n".join(gaps))
    counts = {name: sum(u.startswith(f"{name}:") for u in universe) for name in PROJECTS.values()}
    return {"total": len(universe), "covered": len(universe) - len(gaps), "na": na,
            "counts": counts, "mapped": mapped_features}


# ---- scoreboard -----------------------------------------------------------

def pct(part: int, whole: int) -> str:
    return f"{round(100 * part / whole)}%" if whole else "—"


SIZE_DAYS = {"S": 1, "M": 3, "L": 8, "XL": 15}


def step_done(sid, steps, features) -> bool:
    fids = re.findall(r"[A-Z]{2,4}-\d{3}", steps[sid]["fields"].get("Features", ""))
    return bool(fids) and all(features.get(f, {}).get("status") == "done" for f in fids)


def check_order(plans, report: Report) -> None:
    """The 'Order of work' section must list every plan, after everything it depends on."""
    text = INDEX.read_text() if INDEX.exists() else ""
    if "## Order of work" not in text:
        report.error("docs/README.md has no 'Order of work' section")
        return
    section = text.split("## Order of work", 1)[1].split("\n## ", 1)[0]
    by_file = {plan["file"]: pid for pid, plan in plans.items()}
    order: list[str] = []
    for name in re.findall(r"\(plans/([\w-]+\.md)\)", section):
        pid = by_file.get(name)
        if pid and pid not in order:
            order.append(pid)
    for pid in plans:
        if pid not in order:
            report.error(f"docs/README.md: 'Order of work' does not list {pid}")
    for position, pid in enumerate(order):
        for dep in plans[pid]["deps"]:
            if dep in order and order.index(dep) > position:
                report.error(f"docs/README.md: 'Order of work' puts {pid} before its dependency {dep}")


def ready_steps(features, steps) -> list[str]:
    ready = []
    for sid, step in steps.items():
        if step_done(sid, steps, features):
            continue
        deps = re.findall(r"P\d{2}\.S\d{2}", step["fields"].get("Depends on", ""))
        if all(d in steps and step_done(d, steps, features) for d in deps):
            ready.append(sid)
    return sorted(ready)


def scoreboard(features, steps, plans, coverage) -> str:
    def row(label, rows):
        c = Counter(f["status"] for f in rows)
        total = len(rows)
        return f"| {label} | {total} | {c['done']} | {c['partial']} | {c['todo']} | {pct(c['done'], total)} |"

    lines = [BEGIN, "<!-- Generated by scripts/check_plan.py --write. Do not edit by hand. -->", ""]
    lines += ["### By source", "", "| Scope | Features | ✅ Done | 🟡 Partial | ❌ To do | Done |", "|---|---:|---:|---:|---:|---:|"]
    all_rows = list(features.values())
    mapped = coverage["mapped"] if coverage else {}

    def in_project(fid, letter):
        return letter in features[fid]["src"] or fid in mapped.get(PROJECTS[letter], set())

    reference = [f for fid, f in features.items() if f["src"] != "O" or any(in_project(fid, l) for l in PROJECTS)]
    lines.append(row("**All reference features**", reference))
    for letter, label in (("D", "Dokploy"), ("C", "Coolify"), ("K", "Komodo"), ("P", "Pier"), ("T", "Temps"), ("Y", "Ployer")):
        lines.append(row(label, [f for fid, f in features.items() if in_project(fid, letter)]))
    lines.append(row("Oxploy engineering (O)", [f for f in all_rows if f["src"] == "O"]))
    lines += ["", "A feature counts for a project if its `Src` names that project, or if a unit from that project maps to it in [reference coverage](status/upstream-coverage.md). A feature can count for several projects."]
    lines += ["", "### By sub-plan", "", "| Plan | Title | Steps | Features | ✅ | 🟡 | ❌ | Done | Est. days left | Depends on |", "|---|---|---:|---:|---:|---:|---:|---:|---:|---|"]
    total_days = 0
    later_days = 0
    for pid in sorted(plans):
        plan = plans[pid]
        c = Counter(features[f]["status"] for f in plan["features"])
        total = len(plan["features"])
        deps = ", ".join(sorted(plan["deps"])) or "—"
        days = sum(SIZE_DAYS.get(steps[sid]["fields"].get("Size"), 0) for sid in plan["steps"] if not step_done(sid, steps, features))
        if pid in AFTER_1_0:
            later_days += days
        else:
            total_days += days
        lines.append(f"| {pid} | [{plan['title']}](plans/{plan['file']}) | {len(plan['steps'])} | {total} | {c['done']} | {c['partial']} | {c['todo']} | {pct(c['done'], total)} | {days} | {deps} |")
    if coverage:
        n = coverage["counts"]
        lines += ["", f"Reference units mapped: **{coverage['covered']} of {coverage['total']}** ({n['dokploy']} Dokploy procedures; {n['coolify']} Coolify route groups, actions, jobs and models; {n['komodo']} Komodo API requests; {n['pier']} Pier routes and modules; {n['temps']} Temps crates and route groups; {n['ployer']} Ployer routes and services). {coverage['na']} are marked N/A with a written reason."]
    lines += ["", f"**Rough effort to 1.0: {total_days} engineer-days. After 1.0 (P19 to P26): {later_days} engineer-days** (S=1, M=3, L=8, XL=15). Treat these as scale, not a schedule."]
    lines += ["", END]
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true", help="regenerate the scoreboard in docs/README.md")
    parser.add_argument("--gaps", action="store_true", help="print unmapped reference units")
    parser.add_argument("--next", action="store_true", help="print the steps that are ready to start")
    args = parser.parse_args()

    report = Report()
    features, steps, plans = parse_plans(report)
    check_chain(features, steps, plans, report)
    if args.next:
        for sid in ready_steps(features, steps):
            print(f"{sid}  [{steps[sid]['fields'].get('Size', '?')}]  {steps[sid]['title']}  ({steps[sid]['file']}:{steps[sid]['line']})")
        return 0
    check_order(plans, report)
    check_links_and_refs(report)
    coverage = check_coverage(features, report, args.gaps)

    board = scoreboard(features, steps, plans, coverage)
    text = INDEX.read_text() if INDEX.exists() else ""
    pattern = re.compile(re.escape(BEGIN) + r".*?" + re.escape(END), re.S)
    if BEGIN not in text:
        report.error("docs/README.md has no scoreboard markers")
    elif args.write:
        INDEX.write_text(pattern.sub(lambda _: board, text))
    elif coverage is not None and pattern.search(text).group(0) != board:
        report.error("docs/README.md scoreboard is stale: run scripts/check_plan.py --write")

    for warning in report.warnings:
        print(f"warning: {warning}")
    for error in report.errors:
        print(f"error: {error}")
    print(f"{len(plans)} plans, {len(steps)} steps, {len(features)} features, "
          f"{len(report.errors)} errors, {len(report.warnings)} warnings")
    return 1 if report.errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
