#!/usr/bin/env python3
"""Fail when a workspace crate lists a dependency that no target of it loads (P00.S20, REP-033)."""
from __future__ import annotations

import argparse
import contextlib
import json
import os
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RECORDS = "OXPLOY_UNUSED_DEPENDENCIES_RECORDS"
NORMAL, DEV = "normal", "dev"
KIND_OF_TABLE = {"dependencies": NORMAL, "dev-dependencies": DEV}
TABLES = {
    NORMAL: ("[dependencies]", "libraries and binaries", "no library or binary"),
    DEV: ("[dev-dependencies]", "test targets", "no test target"),
}
LIBRARY_OR_BINARY = {"lib", "bin", "proc-macro"}


class CouldNotRun(Exception):
    """The check could not run; the message says what stopped it."""


@dataclass(frozen=True)
class Entry:
    key: str
    extern: str
    kind: str


@dataclass
class Unit:
    kind: str
    source: str
    offered: set[str]
    unused: set[str] | None


@dataclass
class Crate:
    name: str
    manifest: Path
    root: Path
    entries: list[Entry] = field(default_factory=list)
    target_kinds: dict[Path, set[str]] = field(default_factory=dict)
    units: dict[str, list[Unit]] = field(default_factory=lambda: {NORMAL: [], DEV: []})


def show(path: Path) -> str:
    with contextlib.suppress(ValueError):
        return str(path.relative_to(Path.cwd()))
    return str(path)


def crates_of(metadata: dict) -> list[Crate]:
    crates = []
    for package in metadata["packages"]:
        manifest = Path(package["manifest_path"]).resolve()
        crate = Crate(name=package["name"], manifest=manifest, root=manifest.parent)
        for dependency in package["dependencies"]:
            if dependency["kind"] == "build":
                continue
            key = dependency["rename"] or dependency["name"]
            entry = Entry(key=key, extern=key.replace("-", "_"), kind=dependency["kind"] or NORMAL)
            if entry not in crate.entries:
                crate.entries.append(entry)
        for target in package["targets"]:
            crate.target_kinds.setdefault(Path(target["src_path"]).resolve(), set()).update(target["kind"])
        crates.append(crate)
    return crates


def value_after(args: list[str], flag: str) -> str:
    position = args.index(flag) + 1 if flag in args else len(args)
    return args[position] if position < len(args) else ""


def offered_by(args: list[str]) -> set[str]:
    offered = set()
    for position, arg in enumerate(args):
        if arg.startswith("--extern="):
            value = arg[len("--extern="):]
        elif arg == "--extern" and position + 1 < len(args):
            value = args[position + 1]
        else:
            continue
        offered.add(value.rsplit("=", 1)[0].removeprefix("private="))
    return offered


def unused_externs(stderr: bytes) -> set[str] | None:
    for line in stderr.decode(errors="replace").splitlines():
        if not line.startswith("{"):
            continue
        try:
            message = json.loads(line)
        except ValueError:
            continue
        if message.get("$message_type") in ("unused_extern", "unused_externs"):
            return set(message["unused_extern_names"])
    return None


def unit_of(invocation: dict, crates: list[Crate]) -> tuple[Crate, Unit] | None:
    args = invocation["args"]
    source_arg = next((arg for arg in args if arg.endswith(".rs")), None)
    if source_arg is None or value_after(args, "--crate-name").startswith("build_script_"):
        return None
    source = (Path(invocation["cwd"]) / source_arg).resolve()
    crate = next((c for c in crates if source.is_relative_to(c.root)), None)
    if crate is None:
        return None
    kinds = crate.target_kinds.get(source, set())
    kind = DEV if "--test" in args or (kinds and not kinds & LIBRARY_OR_BINARY) else NORMAL
    unit = Unit(
        kind=kind,
        source=str(source.relative_to(crate.root)),
        offered=offered_by(args),
        unused=unused_externs(invocation["stderr"]),
    )
    return crate, unit


def header_parts(header: str) -> list[str]:
    parts, current, quote = [], "", ""
    for char in header:
        if quote:
            if char == quote:
                quote = ""
        elif char in "'\"":
            quote = char
        elif char == ".":
            parts.append(current.strip().strip("'\""))
            current = ""
            continue
        current += char
    parts.append(current.strip().strip("'\""))
    return parts


def opened_table(header: str) -> tuple[str | None, str | None]:
    parts = header_parts(header)
    if parts[-1] in KIND_OF_TABLE:
        return KIND_OF_TABLE[parts[-1]], None
    if len(parts) == 2 and parts[0] in KIND_OF_TABLE:
        return KIND_OF_TABLE[parts[0]], parts[1]
    return None, None


def key_of(line: str) -> str:
    name, separator, _ = line.partition("=")
    return name.strip().strip("\"'") if separator else ""


def manifest_lines(crate: Crate, entry: Entry) -> list[tuple[int, str]]:
    lines = []
    kind, dotted = None, None
    for number, line in enumerate(crate.manifest.read_text().splitlines(), 1):
        text = line.strip()
        if text.startswith("[["):
            kind, dotted = None, None
        elif text.startswith("[") and text.endswith("]"):
            kind, dotted = opened_table(text[1:-1])
            if (kind, dotted) == (entry.kind, entry.key):
                lines.append((number, line.rstrip()))
        elif (kind, dotted) == (entry.kind, None) and key_of(text) == entry.key:
            lines.append((number, line.rstrip()))
    return lines


def findings_in(crate: Crate) -> list[tuple[bool, str]]:
    found = []
    where = show(crate.manifest)
    for kind in (NORMAL, DEV):
        entries = [entry for entry in crate.entries if entry.kind == kind]
        units = crate.units[kind]
        table, targets, nobody = TABLES[kind]
        if entries and not units:
            entry = "entry" if len(entries) == 1 else "entries"
            found.append((False, f"{where}: {crate.name} lists {len(entries)} {entry} in {table}, and cargo compiled none of its {targets}"))
        for unit in units:
            if unit.unused is None:
                found.append((False, f"{where}: rustc printed no unused_extern message for {unit.source} of {crate.name}"))
        for entry in entries:
            offered_to = [unit for unit in units if entry.extern in unit.offered]
            if units and not offered_to:
                found.append(
                    (
                        False,
                        f"{where}: `{entry.key}` is listed in {table} of `{crate.name}`, "
                        f"and cargo offered it to none of its {targets}",
                    )
                )
            if offered_to and all(entry.extern in (unit.unused or set()) for unit in offered_to):
                head = f"`{entry.key}` is listed in {table}, and {nobody} of `{crate.name}` loads it"
                lines = manifest_lines(crate, entry)
                if not lines:
                    found.append((True, f"{where}: {head}"))
                found.extend(
                    (True, f"{where}:{number}: {head}\n{number:>5} | {text}") for number, text in lines
                )
    return found


def read_units(records: Path, crates: list[Crate]) -> None:
    for args_file in sorted(records.glob("*.json")):
        invocation = json.loads(args_file.read_text())
        invocation["stderr"] = args_file.with_suffix(".stderr").read_bytes()
        placed = unit_of(invocation, crates)
        if placed:
            crate, unit = placed
            crate.units[unit.kind].append(unit)


def touch_sources(crates: list[Crate]) -> list[tuple[Path, int, int]]:
    times = []
    for crate in crates:
        for path in crate.root.rglob("*"):
            if path.is_symlink() or not path.is_file() or "target" in path.relative_to(crate.root).parts[:-1]:
                continue
            before = path.stat()
            times.append((path, before.st_atime_ns, before.st_mtime_ns))
            os.utime(path)
    return times


def restore(times: list[tuple[Path, int, int]]) -> None:
    for path, atime, mtime in times:
        with contextlib.suppress(OSError):
            os.utime(path, ns=(atime, mtime))


def record_rustc(records: str, rustc: str, args: list[str]) -> int:
    compiled = subprocess.run([rustc, *args], capture_output=True, close_fds=False)
    descriptor, name = tempfile.mkstemp(dir=records, suffix=".json")
    with os.fdopen(descriptor, "w") as handle:
        json.dump({"args": args, "cwd": os.getcwd()}, handle)
    Path(name).with_suffix(".stderr").write_bytes(compiled.stderr)
    with contextlib.suppress(BrokenPipeError):
        sys.stdout.buffer.write(compiled.stdout)
        sys.stderr.buffer.write(compiled.stderr)
        sys.stdout.buffer.flush()
        sys.stderr.buffer.flush()
    return compiled.returncode if compiled.returncode >= 0 else 128 - compiled.returncode


def check(workspace: Path) -> int:
    cargo = os.environ.get("CARGO") or "cargo"
    metadata = subprocess.run(
        [cargo, "metadata", "--no-deps", "--format-version", "1"],
        cwd=workspace,
        capture_output=True,
        text=True,
    )
    if metadata.returncode != 0:
        raise CouldNotRun(
            f"`cargo metadata --no-deps` exited with {metadata.returncode} in {workspace}:\n{metadata.stderr.strip()}"
        )
    crates = sorted(crates_of(json.loads(metadata.stdout)), key=lambda crate: len(crate.root.parts), reverse=True)
    with tempfile.TemporaryDirectory(prefix="oxploy-unused-dependencies-") as temporary:
        records = Path(temporary, "records")
        records.mkdir()
        environment = dict(
            os.environ,
            RUSTC_WRAPPER=str(Path(__file__).resolve()),
            **{RECORDS: str(records)},
        )
        environment.pop("RUSTC_WORKSPACE_WRAPPER", None)
        times = touch_sources(crates)
        try:
            compiled = subprocess.run([cargo, "check", "--workspace", "--all-targets"], cwd=workspace, env=environment)
        finally:
            restore(times)
        if compiled.returncode != 0:
            raise CouldNotRun(
                f"`cargo check --workspace --all-targets` exited with {compiled.returncode}; no list was read"
            )
        read_units(records, crates)
    found = [finding for crate in crates for finding in findings_in(crate)]
    for _, text in found:
        print(text)
    unused = sum(1 for is_dependency, _ in found if is_dependency)
    if unused:
        print(f"unused dependencies: {unused} found")
        return 1
    if found:
        print(f"unused dependencies: not established; {len(found)} lists could not be read")
        return 1
    entries = sum(len(crate.entries) for crate in crates)
    listing = sum(1 for crate in crates if crate.entries)
    libraries_and_binaries = sum(len(crate.units[NORMAL]) for crate in crates)
    test_targets = sum(len(crate.units[DEV]) for crate in crates)
    print(
        f"unused dependencies: none; {entries} entries in {listing} crates, each loaded by a target of its kind "
        f"({libraries_and_binaries} libraries and binaries and {test_targets} test targets read)"
    )
    return 0


def main() -> int:
    records = os.environ.get(RECORDS)
    if records and len(sys.argv) > 1:
        return record_rustc(records, sys.argv[1], sys.argv[2:])
    parser = argparse.ArgumentParser(
        prog="scripts/unused_dependencies.py",
        description="Fail when a workspace crate lists a dependency that no target of it loads.",
        epilog=(
            "cargo's `unused_dependencies` lint cannot see a dependency that another dependency of the\n"
            "same unit pulls in, and reads no [dev-dependencies]. rustc's own list names both, and prints\n"
            "only for a unit as it compiles. So this runs `cargo check --workspace --all-targets` once,\n"
            "with the sources touched first, with this file as RUSTC_WRAPPER: cargo hands it every rustc\n"
            "invocation, it runs rustc and keeps the arguments and stderr, and each unused_extern\n"
            "message is read. The timestamps go back afterwards. A dependency is reported when no\n"
            "library or binary of its crate loads it, a dev-dependency when no test target does, each\n"
            "with its manifest line. An entry that cargo offers to no unit it compiles, an optional\n"
            "dependency that no enabled feature turns on or one listed for a target the host is not,\n"
            "is in no list, and fails the run. The cargo is `CARGO` from the environment, else `cargo`\n"
            "on PATH.\n"
            "\n"
            "Exit status: 0 nothing found, 1 something found or a list could not be read, 2 the check\n"
            "could not run."
        ),
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("workspace", nargs="?", default=str(ROOT / "core"), help="the cargo workspace to read (default: core/)")
    options = parser.parse_args()
    workspace = Path(options.workspace).resolve()
    if not (workspace / "Cargo.toml").is_file():
        parser.error(f"{workspace} holds no Cargo.toml")
    try:
        return check(workspace)
    except (CouldNotRun, OSError) as stopped:
        print(f"unused dependencies: not read: {stopped}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
